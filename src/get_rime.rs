use curl::easy::{Easy, List};
use indicatif::{ProgressBar, ProgressStyle};
use rime_plum::{
    frontend::{self, 前端選擇, 前端類型},
    下載參數,
};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Debug, Clone, serde::Deserialize)]
struct 附件信息 {
    #[serde(rename = "browser_download_url")]
    下載鏈接: String,
    #[serde(default, rename = "digest")]
    檢驗碼: Option<String>,
    #[serde(default, rename = "name")]
    文件名: String,
}

#[derive(Debug, serde::Deserialize)]
struct 版本信息 {
    #[serde(default, rename = "tag_name")]
    標籤名: String,
    #[serde(default, rename = "assets")]
    附件清單: Vec<附件信息>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum 運行平台 {
    Windows,
    MacOS,
    Linux,
    其他,
}

impl 運行平台 {
    fn 當前() -> Self {
        match std::env::consts::OS {
            "windows" => Self::Windows,
            "macos" => Self::MacOS,
            "linux" => Self::Linux,
            _ => Self::其他,
        }
    }

    fn 名稱(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::MacOS => "macos",
            Self::Linux => "linux",
            Self::其他 => std::env::consts::OS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum 引擎更新目標 {
    /// 更新 rime 程序自身所在目錄 (如 ~/.rime/bin/)
    自身目錄(PathBuf),
    /// 更新 Windows 小狼毫 (Weasel) 安裝目錄下的 rime.dll (含停服與重啓)
    小狼毫(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum 目標架構 {
    WindowsX64,
    WindowsX86,
    WindowsArm64,
    MacOSUniversal,
}

impl 目標架構 {
    fn 描述(self) -> &'static str {
        match self {
            Self::WindowsX64 => "Windows-msvc-x64",
            Self::WindowsX86 => "Windows-msvc-x86",
            Self::WindowsArm64 => "Windows-msvc-arm64",
            Self::MacOSUniversal => "macOS-universal",
        }
    }
}

// Windows 的 curl 會把 `FormatMessageA` 返回的本地代碼頁 (如 GBK) 系統錯誤文本
// 原樣寫入錯誤緩衝; Rust 的 curl crate 以 UTF-8 解析時只能得到 U+FFFD 亂碼.
// 這裏保留 ` (0xXXXXXXXX)` 錯誤碼並截掉後續本地化文本, 其餘非法字符一併移除.
#[cfg(any(windows, test))]
fn 清理額外信息(額外信息: &str) -> String {
    let mut 結束位置 = 額外信息.len();
    if let Some(位置) = 額外信息.find(") - ") {
        let 前綴 = &額外信息[..=位置];
        if let Some(左括號) = 前綴.rfind('(') {
            let 錯誤碼 = &前綴[左括號 + 1..位置];
            if let Some(十六進制) = 錯誤碼.strip_prefix("0x") {
                if !十六進制.is_empty() && 十六進制.chars().all(|c| c.is_ascii_hexdigit()) {
                    結束位置 = 位置 + 1;
                }
            }
        }
    }
    額外信息[..結束位置]
        .chars()
        .filter(|c| *c != '\u{FFFD}')
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn 格式化網絡錯誤(錯誤: &curl::Error) -> String {
    #[cfg(windows)]
    {
        let 基本描述 = format!("[{}] {}", 錯誤.code(), 錯誤.description());
        match 錯誤.extra_description() {
            Some(額外信息) => format!("{} ({})", 基本描述, 清理額外信息(額外信息)),
            None => 基本描述,
        }
    }
    #[cfg(not(windows))]
    {
        錯誤.to_string()
    }
}

fn 網絡錯誤(錯誤: curl::Error) -> anyhow::Error {
    anyhow::anyhow!(格式化網絡錯誤(&錯誤))
}

fn 構造請求客戶端(
    鏈接: &str,
    代理: Option<&str>,
    令牌: Option<&str>,
) -> anyhow::Result<Easy> {
    let mut 客戶端 = Easy::new();
    let mut 配置 = || -> Result<(), curl::Error> {
        客戶端.url(鏈接)?;
        客戶端.follow_location(true)?;
        客戶端.useragent(concat!("rime-cli/", env!("CARGO_PKG_VERSION")))?;
        // Windows 的 schannel 默認強制進行憑證撤銷檢查; 若 CRL/OCSP 服務器不可達,
        // 連接會以 CRYPT_E_REVOCATION_OFFLINE 失敗. 改爲 best-effort: 離線時放行,
        // 明確已撤銷的憑證仍會被拒絕.
        #[cfg(windows)]
        {
            let mut 安全選項 = curl::easy::SslOpt::new();
            安全選項.revoke_best_effort(true);
            客戶端.ssl_options(&安全選項)?;
        }
        if let Some(代理地址) = 代理.filter(|s| !s.trim().is_empty()) {
            客戶端.proxy(代理地址)?;
        }
        if let Some(token) = 令牌.filter(|s| !s.trim().is_empty()) {
            let mut 請求頭 = List::new();
            請求頭.append(&format!("Authorization: Bearer {}", token))?;
            客戶端.http_headers(請求頭)?;
        }
        Ok(())
    };
    配置().map_err(網絡錯誤)?;
    Ok(客戶端)
}

fn 按條件決定更新目標(
    平台: 運行平台,
    目標前端: Option<前端類型>,
    程序目錄: Option<&Path>,
    小狼毫目錄: Option<&Path>,
) -> anyhow::Result<引擎更新目標> {
    match 目標前端 {
        Some(前端類型::小狼毫) => {
            if 平台 != 運行平台::Windows {
                anyhow::bail!(
                    "當前平台 ({}) 不支持更新前端 [weasel] 的引擎庫",
                    平台.名稱()
                );
            }
            let Some(小狼毫根目錄) = 小狼毫目錄 else {
                anyhow::bail!("未檢測到小狼毫程序目錄 (註冊表 WeaselRoot 未設置)");
            };
            let 服務程序 = 小狼毫根目錄.join("WeaselServer.exe");
            if !服務程序.is_file() {
                anyhow::bail!("未找到小狼毫算法服務: {}", 服務程序.display());
            }
            Ok(引擎更新目標::小狼毫(小狼毫根目錄.to_path_buf()))
        }
        Some(前端類型::鼠須管) => {
            anyhow::bail!(
                "前端 [squirrel] 的引擎庫位於受系統簽名保護的應用包內, 不支持自動替換; 請通過鼠須管安裝包更新 (或省略 --frontend 以更新 rime 自身所在目錄的引擎庫)"
            )
        }
        Some(其他前端) => {
            anyhow::bail!(
                "前端 [{}] 暫不支持通過 rime get 自動更新引擎庫, 請通過系統包管理器或對應前端安裝包更新",
                其他前端
            )
        }
        None => match 平台 {
            運行平台::Windows => {
                let Some(目錄) = 程序目錄 else {
                    anyhow::bail!("無法確定 rime.exe 所在目錄");
                };
                if 目錄.join("WeaselServer.exe").is_file() {
                    anyhow::bail!(
                        "檢測到 rime.exe 位於小狼毫程序目錄 ({}), 直接覆寫會與運行中的小狼毫服務衝突; 請使用 `rime get --frontend weasel` 以安全停止並重啓小狼毫服務",
                        目錄.display()
                    );
                }
                Ok(引擎更新目標::自身目錄(目錄.to_path_buf()))
            }
            運行平台::MacOS => {
                let Some(目錄) = 程序目錄 else {
                    anyhow::bail!("無法確定 rime 所在目錄");
                };
                Ok(引擎更新目標::自身目錄(目錄.to_path_buf()))
            }
            運行平台::Linux | 運行平台::其他 => {
                anyhow::bail!(
                    "當前平台 ({}) 的 rime 動態鏈接系統 librime, 請通過系統包管理器更新引擎庫",
                    平台.名稱()
                )
            }
        },
    }
}

fn 解析更新目標(顯式前端: Option<&str>) -> anyhow::Result<引擎更新目標> {
    let 目標前端 = match 顯式前端.map(str::trim).filter(|s| !s.is_empty()) {
        Some(參數) => match 參數.parse::<前端選擇>()? {
            前端選擇::指定(類型) => Some(類型),
            前端選擇::自動 => Some(frontend::解析前端(前端選擇::自動)?.類型),
        },
        None => None,
    };
    let 程序目錄 = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let 小狼毫目錄 = frontend::查詢小狼毫程序目錄();
    按條件決定更新目標(
        運行平台::當前(),
        目標前端,
        程序目錄.as_deref(),
        小狼毫目錄.as_deref(),
    )
}

/// 讀取 Windows PE 可執行文件的 Machine 字段, 精確判斷已安裝程序架構 (x64 / x86 / arm64)
fn 讀取_pe_架構(程序路徑: &Path) -> anyhow::Result<目標架構> {
    let mut 文件 = File::open(程序路徑)
        .map_err(|e| anyhow::anyhow!("無法打開 '{}' 以檢測程序架構: {}", 程序路徑.display(), e))?;
    let mut dos頭 = [0u8; 64];
    文件
        .read_exact(&mut dos頭)
        .map_err(|e| anyhow::anyhow!("讀取 '{}' DOS 頭失敗: {}", 程序路徑.display(), e))?;
    if &dos頭[0..2] != b"MZ" {
        anyhow::bail!(
            "'{}' 不是有效的 Windows PE 文件 (缺少 MZ 簽名)",
            程序路徑.display()
        );
    }
    let pe偏移 = u32::from_le_bytes([dos頭[0x3c], dos頭[0x3d], dos頭[0x3e], dos頭[0x3f]]) as u64;
    文件
        .seek(SeekFrom::Start(pe偏移))
        .map_err(|e| anyhow::anyhow!("定位 '{}' PE 頭失敗: {}", 程序路徑.display(), e))?;
    let mut pe頭 = [0u8; 6];
    文件
        .read_exact(&mut pe頭)
        .map_err(|e| anyhow::anyhow!("讀取 '{}' PE 頭失敗: {}", 程序路徑.display(), e))?;
    if &pe頭[0..4] != b"PE\0\0" {
        anyhow::bail!(
            "'{}' 不是有效的 Windows PE 文件 (缺少 PE 簽名)",
            程序路徑.display()
        );
    }
    let machine = u16::from_le_bytes([pe頭[4], pe頭[5]]);
    match machine {
        0x8664 => Ok(目標架構::WindowsX64),
        0x014c => Ok(目標架構::WindowsX86),
        0xAA64 => Ok(目標架構::WindowsArm64),
        其他 => anyhow::bail!(
            "不支持的 Windows PE 架構標識 0x{:04x}: {}",
            其他,
            程序路徑.display()
        ),
    }
}

fn 當前程序架構(平台: 運行平台, 編譯架構: &str) -> anyhow::Result<目標架構> {
    match (平台, 編譯架構) {
        (運行平台::Windows, "x86_64") => Ok(目標架構::WindowsX64),
        (運行平台::Windows, "x86") => Ok(目標架構::WindowsX86),
        (運行平台::Windows, "aarch64") => Ok(目標架構::WindowsArm64),
        (運行平台::MacOS, _) => Ok(目標架構::MacOSUniversal),
        _ => anyhow::bail!(
            "當前平台與架構 ({} / {}) 暫不支持下載預編譯 librime 引擎庫",
            平台.名稱(),
            編譯架構
        ),
    }
}

fn 確定目標架構(目標: &引擎更新目標) -> anyhow::Result<目標架構> {
    match 目標 {
        引擎更新目標::自身目錄(_) => {
            當前程序架構(運行平台::當前(), std::env::consts::ARCH)
        }
        引擎更新目標::小狼毫(根目錄) => {
            讀取_pe_架構(&根目錄.join("WeaselServer.exe"))
        }
    }
}

fn 查詢發佈版本(
    版本: &str,
    代理: Option<&str>,
    令牌: Option<&str>,
) -> anyhow::Result<版本信息> {
    let 接口鏈接 = if 版本.trim().is_empty() {
        "https://api.github.com/repos/rime/librime/releases/latest".to_string()
    } else {
        format!(
            "https://api.github.com/repos/rime/librime/releases/tags/{}",
            版本.trim()
        )
    };
    let mut 客戶端 = 構造請求客戶端(&接口鏈接, 代理, 令牌)?;

    let mut 響應體 = Vec::new();
    {
        let mut 傳輸 = 客戶端.transfer();
        傳輸
            .write_function(|數據| {
                響應體.extend_from_slice(數據);
                Ok(數據.len())
            })
            .map_err(網絡錯誤)?;
        傳輸.perform().map_err(網絡錯誤)?;
    }

    let 狀態碼 = 客戶端.response_code().unwrap_or(0);
    if !(200..300).contains(&狀態碼) {
        anyhow::bail!("查詢 librime 發佈版本失敗 ({}): HTTP {}", 接口鏈接, 狀態碼);
    }
    serde_json::from_slice::<版本信息>(&響應體)
        .map_err(|e| anyhow::anyhow!("解析 GitHub Releases JSON 失敗: {}", e))
}

fn 篩選發佈附件(清單: &[附件信息], 架構: 目標架構) -> Option<&附件信息> {
    清單.iter().find(|附件| {
        let 候選名 = if !附件.文件名.is_empty() {
            附件.文件名.as_str()
        } else {
            附件.下載鏈接.as_str()
        };
        let 小寫 = 候選名.to_ascii_lowercase();
        if 小寫.contains("deps") {
            return false;
        }
        match 架構 {
            目標架構::WindowsX64 => {
                候選名.contains("Windows")
                    && 候選名.contains("msvc")
                    && 小寫.contains("x64")
                    && 小寫.ends_with(".7z")
            }
            目標架構::WindowsX86 => {
                候選名.contains("Windows")
                    && 候選名.contains("msvc")
                    && (小寫.contains("x86") || 小寫.contains("win32"))
                    && 小寫.ends_with(".7z")
            }
            目標架構::WindowsArm64 => {
                候選名.contains("Windows")
                    && 候選名.contains("msvc")
                    && 小寫.contains("arm64")
                    && 小寫.ends_with(".7z")
            }
            目標架構::MacOSUniversal => {
                候選名.contains("macOS") && 小寫.contains("universal") && 小寫.ends_with(".tar.bz2")
            }
        }
    })
}

fn 提取安全文件名(附件: &附件信息) -> anyhow::Result<String> {
    let 原始名 = if !附件.文件名.is_empty() {
        附件.文件名.as_str()
    } else {
        附件.下載鏈接.as_str()
    };
    Path::new(原始名)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow::anyhow!("無法從發佈附件中提取有效文件名: {}", 原始名))
}

fn 下載引擎壓縮包(
    附件: &附件信息,
    緩存目錄: &Path,
    域名: &str,
    代理: Option<&str>,
    靜默: bool,
) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(緩存目錄)?;
    let 文件名 = 提取安全文件名(附件)?;
    let 本地文件路徑 = 緩存目錄.join(&文件名);
    let 檢驗碼 = 附件
        .檢驗碼
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // 若緩存已存在且 sha256 匹配, 直接複用
    if 本地文件路徑.is_file() {
        if let Some(摘要) = 檢驗碼 {
            match 驗證文件哈希(&本地文件路徑, 摘要) {
                Ok(true) => {
                    log::info!(
                        "緩存壓縮包已存在且校驗碼匹配, 跳過下載: {}",
                        本地文件路徑.display()
                    );
                    return Ok(本地文件路徑);
                }
                Ok(false) => {
                    log::info!("緩存壓縮包校驗碼不符, 重新下載: {}", 文件名);
                }
                Err(e) => {
                    log::warn!("無法校驗緩存壓縮包, 將重新下載: {}", e);
                }
            }
        }
    }

    let mut 下載鏈接 = 附件.下載鏈接.clone();
    if 域名 != "github.com" {
        下載鏈接 = 下載鏈接.replace("github.com", 域名);
    }

    let mut 客戶端 = 構造請求客戶端(&下載鏈接, 代理, None)?;
    客戶端.fail_on_error(true).map_err(網絡錯誤)?;
    客戶端.progress(!靜默).map_err(網絡錯誤)?;

    let 進度條 = if 靜默 {
        ProgressBar::hidden()
    } else {
        let bar = ProgressBar::new(0);
        bar.set_style(
            ProgressStyle::default_bar()
                .template(
                    "{spinner}[{bar:40}] {percent}% ({bytes} / {total_bytes}) (eta: {eta}) {msg}",
                )
                .unwrap()
                .progress_chars("█>-"),
        );
        bar
    };

    let 臨時下載路徑 = 緩存目錄.join(format!("{}.part", 文件名));
    let mut 目標文件 = File::create(&臨時下載路徑).map_err(|e| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            anyhow::anyhow!("訪問權限被拒, 無法寫入 {}", 臨時下載路徑.display())
        } else {
            anyhow::anyhow!("創建臨時下載文件 {} 失敗: {}", 臨時下載路徑.display(), e)
        }
    })?;

    let 開始時間 = Instant::now();
    let mut 寫入錯誤: Option<std::io::Error> = None;
    let 下載結果 = {
        let mut 傳輸 = 客戶端.transfer();
        if !靜默 {
            傳輸
                .progress_function(|總字節, 已下載, _, _| {
                    if 總字節 > 0.0 {
                        進度條.set_length(總字節 as u64);
                    }
                    進度條.set_position(已下載 as u64);
                    let 歷時 = 開始時間.elapsed().as_secs_f64();
                    if 歷時 > 0.0 {
                        let 網速 = 已下載 / 歷時;
                        let 網速字符串 = if 網速 >= 1_048_576.0 {
                            format!("{:.2} MB/s", 網速 / 1_048_576.0)
                        } else if 網速 >= 1_024.0 {
                            format!("{:.2} KB/s", 網速 / 1_024.0)
                        } else {
                            format!("{:.2} B/s", 網速)
                        };
                        進度條.set_message(format!("[{}] {}", 網速字符串, 文件名));
                    }
                    true
                })
                .map_err(網絡錯誤)?;
        }
        傳輸
            .write_function(|數據| match 目標文件.write_all(數據) {
                Ok(()) => Ok(數據.len()),
                Err(e) => {
                    寫入錯誤 = Some(e);
                    Ok(0)
                }
            })
            .map_err(網絡錯誤)?;
        傳輸.perform()
    };

    if let Some(e) = 寫入錯誤 {
        進度條.abandon();
        drop(目標文件);
        let _ = std::fs::remove_file(&臨時下載路徑);
        return Err(e.into());
    }
    if let Err(e) = 下載結果 {
        進度條.abandon();
        drop(目標文件);
        let _ = std::fs::remove_file(&臨時下載路徑);
        let 狀態碼 = 客戶端.response_code().unwrap_or(0);
        if 狀態碼 >= 400 {
            anyhow::bail!("下載文件失敗: HTTP {} ({})", 狀態碼, 格式化網絡錯誤(&e));
        }
        return Err(網絡錯誤(e));
    }

    目標文件.flush()?;
    drop(目標文件);
    進度條.finish_and_clear();

    if let Some(摘要) = 檢驗碼 {
        if !驗證文件哈希(&臨時下載路徑, 摘要)? {
            let _ = std::fs::remove_file(&臨時下載路徑);
            anyhow::bail!("'{}' 下載後校驗碼不匹配, 請重試", 文件名);
        }
    } else {
        log::warn!(
            "該發佈版本未提供 SHA256 校驗摘要, 已跳過哈希校驗: {}",
            文件名
        );
    }

    std::fs::rename(&臨時下載路徑, &本地文件路徑).map_err(|e| {
        let _ = std::fs::remove_file(&臨時下載路徑);
        anyhow::anyhow!("保存緩存壓縮包 '{}' 失敗: {}", 本地文件路徑.display(), e)
    })?;
    log::info!("引擎壓縮包已下載: {}", 本地文件路徑.display());
    Ok(本地文件路徑)
}

/// 寫入同目錄臨時文件後再原子替換目標文件, 避免半寫入或就地覆寫已映射的動態庫
#[cfg(any(windows, target_os = "macos", test))]
fn 原子替換文件(源文件: &Path, 目標文件: &Path) -> std::io::Result<()> {
    let 父目錄 = 目標文件.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(父目錄)?;
    let 目標名 = 目標文件
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("rime.lib");
    let 臨時路徑 = 父目錄.join(format!(".{}.new.{}", 目標名, std::process::id()));
    std::fs::copy(源文件, &臨時路徑)?;
    if let Err(e) = std::fs::rename(&臨時路徑, 目標文件) {
        let _ = std::fs::remove_file(&臨時路徑);
        return Err(e);
    }
    Ok(())
}

#[cfg(windows)]
fn 帶重試原子替換文件(源文件: &Path, 目標文件: &Path) -> std::io::Result<()> {
    const 最大嘗試次數: usize = 10;
    for 次數 in 0..最大嘗試次數 {
        match 原子替換文件(源文件, 目標文件) {
            Ok(()) => return Ok(()),
            Err(e)
                if 次數 + 1 < 最大嘗試次數
                    && (e.kind() == std::io::ErrorKind::PermissionDenied
                        || e.raw_os_error() == Some(32)) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

#[cfg(windows)]
fn 解壓並更新引擎(
    壓縮包路徑: &Path, 目標: &引擎更新目標
) -> anyhow::Result<()> {
    use std::process::{Command, Stdio};

    let 臨時解壓目錄 = tempfile::Builder::new().prefix("rime-get-").tempdir()?;
    sevenz_rust2::decompress_file(壓縮包路徑, 臨時解壓目錄.path())
        .map_err(|e| anyhow::anyhow!("解壓 '{}' 失敗: {}", 壓縮包路徑.display(), e))?;
    let 源庫文件 = 臨時解壓目錄
        .path()
        .join("dist")
        .join("lib")
        .join("rime.dll");
    if !源庫文件.is_file() {
        anyhow::bail!("壓縮包中缺少預期文件 dist/lib/rime.dll");
    }

    match 目標 {
        引擎更新目標::自身目錄(目標目錄) => {
            let 目標庫文件 = 目標目錄.join("rime.dll");
            原子替換文件(&源庫文件, &目標庫文件).map_err(|e| {
                if e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32)
                {
                    anyhow::anyhow!(
                        "無法更新 '{}': {} (請確認目錄可寫, 且無其他 rime 進程正在佔用)",
                        目標庫文件.display(),
                        e
                    )
                } else {
                    anyhow::anyhow!("無法更新 '{}': {}", 目標庫文件.display(), e)
                }
            })?;
            log::info!("已更新中州韻引擎庫: {}", 目標庫文件.display());
            Ok(())
        }
        引擎更新目標::小狼毫(小狼毫根目錄) => {
            let 小狼毫算法服務 = 小狼毫根目錄.join("WeaselServer.exe");
            let 目標庫文件 = 小狼毫根目錄.join("rime.dll");

            // 退出小狼毫算法服務以釋放 rime.dll 文件鎖
            let _ = Command::new(&小狼毫算法服務).arg("/q").status();
            std::thread::sleep(std::time::Duration::from_millis(500));
            log::info!("已退出小狼毫服務: {}", 小狼毫算法服務.display());

            let 替換結果 = 帶重試原子替換文件(&源庫文件, &目標庫文件);

            // 無論替換成功與否均恢復啓動小狼毫服務, 避免用家輸入法中斷
            match Command::new(&小狼毫算法服務)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(_) => log::info!("已重啓小狼毫服務: {}", 小狼毫算法服務.display()),
                Err(e) => log::warn!("重啓小狼毫服務失敗 ({}): {}", 小狼毫算法服務.display(), e),
            }

            替換結果.map_err(|e| {
                if e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32)
                {
                    anyhow::anyhow!(
                        "無法更新小狼毫引擎庫 '{}': {} (請嘗試以管理員權限運行, 或確認無其他進程佔用)",
                        目標庫文件.display(),
                        e
                    )
                } else {
                    anyhow::anyhow!("無法更新小狼毫引擎庫 '{}': {}", 目標庫文件.display(), e)
                }
            })?;
            log::info!("已更新小狼毫引擎庫: {}", 目標庫文件.display());
            Ok(())
        }
    }
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn 原子更新符號鏈接(鏈接目標: &str, 鏈接路徑: &Path) -> std::io::Result<()> {
    let 父目錄 = 鏈接路徑.parent().unwrap_or_else(|| Path::new("."));
    let 名稱 = 鏈接路徑
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("librime.dylib");
    let 臨時鏈接 = 父目錄.join(format!(".{}.symlink.{}", 名稱, std::process::id()));
    let _ = std::fs::remove_file(&臨時鏈接);
    std::os::unix::fs::symlink(鏈接目標, &臨時鏈接)?;
    if let Err(e) = std::fs::rename(&臨時鏈接, 鏈接路徑) {
        let _ = std::fs::remove_file(&臨時鏈接);
        return Err(e);
    }
    Ok(())
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn 遞歸複製目錄(源目錄: &Path, 目標目錄: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(目標目錄)?;
    for 條目 in std::fs::read_dir(源目錄)? {
        let 條目 = 條目?;
        let 源路徑 = 條目.path();
        let 目標路徑 = 目標目錄.join(條目.file_name());
        let 文件類型 = 條目.file_type()?;
        if 文件類型.is_dir() {
            遞歸複製目錄(&源路徑, &目標路徑)?;
        } else if 文件類型.is_symlink() {
            let 指向 = std::fs::read_link(&源路徑)?;
            std::os::unix::fs::symlink(指向, &目標路徑)?;
        } else {
            std::fs::copy(&源路徑, &目標路徑)?;
        }
    }
    Ok(())
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn 是版本化_macos_主庫名(名稱: &str) -> bool {
    名稱.starts_with("librime.")
        && 名稱.ends_with(".dylib")
        && 名稱 != "librime.1.dylib"
        && 名稱 != "librime.dylib"
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn 安裝_macos_引擎庫(來源_lib目錄: &Path, 目標目錄: &Path) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(目標目錄)?;
    let mut 候選主庫: Vec<(String, PathBuf)> = Vec::new();
    for 條目 in std::fs::read_dir(來源_lib目錄)
        .map_err(|e| anyhow::anyhow!("讀取解壓庫目錄 '{}' 失敗: {}", 來源_lib目錄.display(), e))?
    {
        let 條目 = 條目?;
        let 路徑 = 條目.path();
        let 元數據 = std::fs::symlink_metadata(&路徑)?;
        if !元數據.file_type().is_file() {
            continue;
        }
        let Some(名稱) = 條目.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        if 是版本化_macos_主庫名(&名稱) {
            候選主庫.push((名稱, 路徑));
        }
    }
    候選主庫.sort_by(|a, b| a.0.cmp(&b.0));
    let Some((主庫名, 源主庫路徑)) = 候選主庫.pop() else {
        anyhow::bail!(
            "壓縮包 '{}' 中未找到版本化的 librime.*.dylib 文件",
            來源_lib目錄.display()
        );
    };

    // 1. 以新 inode 原子替換版本化主庫 (對已映射舊 inode 與 Apple Silicon 簽名校驗均安全)
    let 目標主庫路徑 = 目標目錄.join(&主庫名);
    原子替換文件(&源主庫路徑, &目標主庫路徑)
        .map_err(|e| anyhow::anyhow!("寫入 '{}' 失敗: {}", 目標主庫路徑.display(), e))?;

    // 2. 原子刷新 librime.1.dylib 與 librime.dylib 符號鏈接
    原子更新符號鏈接(&主庫名, &目標目錄.join("librime.1.dylib"))?;
    原子更新符號鏈接("librime.1.dylib", &目標目錄.join("librime.dylib"))?;

    // 3. 清理同目錄下殘留的舊版本 librime.*.dylib
    if let Ok(目錄項) = std::fs::read_dir(目標目錄) {
        for 條目 in 目錄項.flatten() {
            let 路徑 = 條目.path();
            let Ok(元數據) = std::fs::symlink_metadata(&路徑) else {
                continue;
            };
            if !元數據.file_type().is_file() {
                continue;
            }
            if let Some(名稱) = 條目.file_name().to_str() {
                if 是版本化_macos_主庫名(名稱) && 名稱 != 主庫名 {
                    if let Err(e) = std::fs::remove_file(&路徑) {
                        log::warn!("清理舊版引擎庫 '{}' 失敗: {}", 路徑.display(), e);
                    }
                }
            }
        }
    }

    // 4. 同步更新 rime-plugins 插件目錄 (先完整複製到臨時目錄再切換, 失敗可回滾)
    let 源插件目錄 = 來源_lib目錄.join("rime-plugins");
    if 源插件目錄.is_dir() {
        let 目標插件目錄 = 目標目錄.join("rime-plugins");
        let 新插件目錄 = 目標目錄.join(format!(".rime-plugins.new.{}", std::process::id()));
        let 舊插件備份 = 目標目錄.join(format!(".rime-plugins.old.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&新插件目錄);
        let _ = std::fs::remove_dir_all(&舊插件備份);
        遞歸複製目錄(&源插件目錄, &新插件目錄).map_err(|e| {
            let _ = std::fs::remove_dir_all(&新插件目錄);
            anyhow::anyhow!("複製 rime-plugins 失敗: {}", e)
        })?;
        let 原有插件目錄 = 目標插件目錄.exists();
        if 原有插件目錄 {
            std::fs::rename(&目標插件目錄, &舊插件備份).map_err(|e| {
                let _ = std::fs::remove_dir_all(&新插件目錄);
                anyhow::anyhow!("備份舊版 rime-plugins 失敗: {}", e)
            })?;
        }
        if let Err(e) = std::fs::rename(&新插件目錄, &目標插件目錄) {
            if 原有插件目錄 {
                let _ = std::fs::rename(&舊插件備份, &目標插件目錄);
            }
            let _ = std::fs::remove_dir_all(&新插件目錄);
            anyhow::bail!("切換新版 rime-plugins 失敗: {}", e);
        }
        if 原有插件目錄 {
            let _ = std::fs::remove_dir_all(&舊插件備份);
        }
    }

    Ok(目標主庫路徑)
}

#[cfg(target_os = "macos")]
fn 解壓並更新引擎(
    壓縮包路徑: &Path, 目標: &引擎更新目標
) -> anyhow::Result<()> {
    use std::process::Command;

    match 目標 {
        引擎更新目標::自身目錄(目標目錄) => {
            let 臨時解壓目錄 = tempfile::Builder::new().prefix("rime-get-").tempdir()?;
            let 狀態 = Command::new("tar")
                .arg("-xjf")
                .arg(壓縮包路徑)
                .arg("-C")
                .arg(臨時解壓目錄.path())
                .status()
                .map_err(|e| {
                    anyhow::anyhow!("調用 tar 解壓 '{}' 失敗: {}", 壓縮包路徑.display(), e)
                })?;
            if !狀態.success() {
                anyhow::bail!(
                    "解壓 '{}' 失敗 (tar 退出碼: {:?})",
                    壓縮包路徑.display(),
                    狀態.code()
                );
            }
            let 來源_lib目錄 = 臨時解壓目錄.path().join("dist").join("lib");
            let 已安裝主庫 = 安裝_macos_引擎庫(&來源_lib目錄, 目標目錄)?;
            log::info!("已更新中州韻引擎庫: {}", 已安裝主庫.display());
            Ok(())
        }
        引擎更新目標::小狼毫(_) => {
            unreachable!("非 Windows 平台不會解析出小狼毫更新目標")
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn 解壓並更新引擎(
    _壓縮包路徑: &Path, _目標: &引擎更新目標
) -> anyhow::Result<()> {
    anyhow::bail!(
        "當前平台 ({}) 暫不支持自動解壓更新引擎庫",
        std::env::consts::OS
    )
}

pub fn 更新引擎庫(
    版本: &str,
    顯式前端: Option<&str>,
    緩存目錄: &Path,
    靜默: bool,
    參數: &下載參數,
) -> anyhow::Result<()> {
    // 1. 先確定更新目標與架構, 若當前平台/前端不支持則無須發起網絡請求
    let 目標 = 解析更新目標(顯式前端)?;
    let 架構 = 確定目標架構(&目標)?;
    log::debug!("引擎更新目標: {:?}, 目標架構: {:?}", 目標, 架構);

    // 2. 查詢 GitHub Releases 並匹配對應架構壓縮包
    let 代理 = 參數.代理地址();
    let token_owned = match 參數.令牌() {
        Some(t) => Some(t.to_string()),
        None => std::env::var("GITHUB_TOKEN")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("GH_TOKEN").ok().filter(|s| !s.is_empty())),
    };
    let 令牌 = token_owned.as_deref();
    let 發佈 = 查詢發佈版本(版本, 代理, 令牌)?;
    let 附件 = 篩選發佈附件(&發佈.附件清單, 架構).ok_or_else(|| {
        anyhow::anyhow!(
            "在 librime 發佈版本 {} 中未找到匹配 {} 的預編譯壓縮包",
            if 發佈.標籤名.is_empty() {
                版本
            } else {
                發佈.標籤名.as_str()
            },
            架構.描述()
        )
    })?;
    if !發佈.標籤名.is_empty() {
        log::info!("準備更新 librime {} ({})", 發佈.標籤名, 架構.描述());
    }

    // 3. 下載並校驗壓縮包至緩存目錄
    let 倉庫域名 = 參數.倉庫域名().unwrap_or("github.com");
    let 壓縮包路徑 = 下載引擎壓縮包(附件, 緩存目錄, 倉庫域名, 代理, 靜默)?;

    // 4. 解壓並安全替換目標引擎庫
    解壓並更新引擎(&壓縮包路徑, &目標)
}

fn 文件_sha256(path: &Path) -> anyhow::Result<String> {
    let mut 文件 = File::open(path)?;
    let mut 雜湊器 = Sha256::new();
    let mut 緩衝 = [0u8; 16 * 1024];
    loop {
        let 已讀 = 文件.read(&mut 緩衝)?;
        if 已讀 == 0 {
            break;
        }
        雜湊器.update(&緩衝[..已讀]);
    }
    Ok(format!("{:x}", 雜湊器.finalize()))
}

fn 驗證文件哈希(path: &Path, 摘要: &str) -> anyhow::Result<bool> {
    let 預期 = 摘要.strip_prefix("sha256:").unwrap_or(摘要).to_lowercase();
    let 實際 = 文件_sha256(path)?.to_lowercase();
    Ok(實際 == 預期)
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};

    fn 構造合成_pe(machine: u16) -> Vec<u8> {
        let mut 緩衝 = vec![0u8; 0x88];
        緩衝[0] = b'M';
        緩衝[1] = b'Z';
        let pe偏移: u32 = 0x80;
        緩衝[0x3c..0x40].copy_from_slice(&pe偏移.to_le_bytes());
        緩衝[0x80..0x84].copy_from_slice(b"PE\0\0");
        緩衝[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        緩衝
    }

    #[test]
    fn 測試清理schannel亂碼並保留錯誤碼() {
        let 原始 = "schannel: failed to read data from server: SEC_E_DECRYPT_FAILURE (0x80090330) - \u{FFFD}\u{FFFD}ָ\u{FFFD}";
        assert_eq!(
            清理額外信息(原始),
            "schannel: failed to read data from server: SEC_E_DECRYPT_FAILURE (0x80090330)"
        );
        assert_eq!(
            清理額外信息("schannel: failed to receive handshake, SSL/TLS connection failed"),
            "schannel: failed to receive handshake, SSL/TLS connection failed"
        );
        assert_eq!(清理額外信息("error\u{FFFD} message  "), "error message");
    }

    #[test]
    fn 測試更新目標解析策略與防呆() {
        let 臨時 = tempfile::tempdir().unwrap();
        let 獨立目錄 = 臨時.path().join("bin");
        let 小狼毫目錄 = 臨時.path().join("weasel");
        std::fs::create_dir_all(&獨立目錄).unwrap();
        std::fs::create_dir_all(&小狼毫目錄).unwrap();
        std::fs::write(小狼毫目錄.join("WeaselServer.exe"), b"").unwrap();

        // 1. Windows 不給 --frontend 時默認更新 rime.exe 所在目錄
        let 目標 = assert_ok!(按條件決定更新目標(
            運行平台::Windows,
            None,
            Some(&獨立目錄),
            Some(&小狼毫目錄),
        ));
        assert_eq!(目標, 引擎更新目標::自身目錄(獨立目錄.clone()));

        // 2. Windows 若 rime.exe 恰好放在小狼毫目錄內, 不給 --frontend 須提示安全停服更新
        assert_err!(按條件決定更新目標(
            運行平台::Windows,
            None,
            Some(&小狼毫目錄),
            Some(&小狼毫目錄),
        ));

        // 3. Windows 指定 --frontend weasel 時更新小狼毫目錄
        let 前端目標 = assert_ok!(按條件決定更新目標(
            運行平台::Windows,
            Some(前端類型::小狼毫),
            Some(&獨立目錄),
            Some(&小狼毫目錄),
        ));
        assert_eq!(前端目標, 引擎更新目標::小狼毫(小狼毫目錄.clone()));

        // 4. macOS 不給 --frontend 時更新 rime 所在目錄; 指定 squirrel 時拒絕自動替換
        let mac目標 = assert_ok!(按條件決定更新目標(
            運行平台::MacOS,
            None,
            Some(&獨立目錄),
            None,
        ));
        assert_eq!(mac目標, 引擎更新目標::自身目錄(獨立目錄.clone()));
        assert_err!(按條件決定更新目標(
            運行平台::MacOS,
            Some(前端類型::鼠須管),
            Some(&獨立目錄),
            None,
        ));

        // 5. Linux 不支持自動替換, 無論是否給前端均應直接拒絕
        assert_err!(按條件決定更新目標(
            運行平台::Linux,
            None,
            Some(&獨立目錄),
            None,
        ));
        assert_err!(按條件決定更新目標(
            運行平台::Linux,
            Some(前端類型::Fcitx5Rime),
            Some(&獨立目錄),
            None,
        ));
    }

    #[test]
    fn 測試讀取_pe_架構() {
        let 臨時 = tempfile::tempdir().unwrap();
        let x64路徑 = 臨時.path().join("weasel_x64.exe");
        let x86路徑 = 臨時.path().join("weasel_x86.exe");
        let arm64路徑 = 臨時.path().join("weasel_arm64.exe");
        let 無效路徑 = 臨時.path().join("bad.exe");

        std::fs::write(&x64路徑, 構造合成_pe(0x8664)).unwrap();
        std::fs::write(&x86路徑, 構造合成_pe(0x014c)).unwrap();
        std::fs::write(&arm64路徑, 構造合成_pe(0xAA64)).unwrap();
        std::fs::write(&無效路徑, b"not a pe binary").unwrap();

        assert_eq!(assert_ok!(讀取_pe_架構(&x64路徑)), 目標架構::WindowsX64);
        assert_eq!(assert_ok!(讀取_pe_架構(&x86路徑)), 目標架構::WindowsX86);
        assert_eq!(assert_ok!(讀取_pe_架構(&arm64路徑)), 目標架構::WindowsArm64);
        assert_err!(讀取_pe_架構(&無效路徑));
    }

    #[test]
    fn 測試篩選發佈附件排除依賴包並精準匹配架構() {
        let 附件列表 = vec![
            附件信息 {
                文件名: "rime-deps-1.18.0-Windows-msvc-x64.7z".to_string(),
                下載鏈接: "https://example/rime-deps-1.18.0-Windows-msvc-x64.7z".to_string(),
                檢驗碼: None,
            },
            附件信息 {
                文件名: "rime-1.18.0-Windows-mingw-x64.7z".to_string(),
                下載鏈接: "https://example/rime-1.18.0-Windows-mingw-x64.7z".to_string(),
                檢驗碼: None,
            },
            附件信息 {
                文件名: "rime-1.18.0-Windows-msvc-x64.7z".to_string(),
                下載鏈接: "https://example/rime-1.18.0-Windows-msvc-x64.7z".to_string(),
                檢驗碼: Some("sha256:abc".to_string()),
            },
            附件信息 {
                文件名: "rime-1.18.0-Windows-msvc-x86.7z".to_string(),
                下載鏈接: "https://example/rime-1.18.0-Windows-msvc-x86.7z".to_string(),
                檢驗碼: None,
            },
            附件信息 {
                文件名: "rime-1.18.0-Windows-msvc-arm64.7z".to_string(),
                下載鏈接: "https://example/rime-1.18.0-Windows-msvc-arm64.7z".to_string(),
                檢驗碼: None,
            },
            附件信息 {
                文件名: "rime-deps-1.18.0-macOS-universal.tar.bz2".to_string(),
                下載鏈接: "https://example/rime-deps-1.18.0-macOS-universal.tar.bz2"
                    .to_string(),
                檢驗碼: None,
            },
            附件信息 {
                文件名: "rime-1.18.0-macOS-universal.tar.bz2".to_string(),
                下載鏈接: "https://example/rime-1.18.0-macOS-universal.tar.bz2".to_string(),
                檢驗碼: None,
            },
        ];

        assert_eq!(
            篩選發佈附件(&附件列表, 目標架構::WindowsX64)
                .unwrap()
                .文件名,
            "rime-1.18.0-Windows-msvc-x64.7z"
        );
        assert_eq!(
            篩選發佈附件(&附件列表, 目標架構::WindowsX86)
                .unwrap()
                .文件名,
            "rime-1.18.0-Windows-msvc-x86.7z"
        );
        assert_eq!(
            篩選發佈附件(&附件列表, 目標架構::WindowsArm64)
                .unwrap()
                .文件名,
            "rime-1.18.0-Windows-msvc-arm64.7z"
        );
        assert_eq!(
            篩選發佈附件(&附件列表, 目標架構::MacOSUniversal)
                .unwrap()
                .文件名,
            "rime-1.18.0-macOS-universal.tar.bz2"
        );
    }

    #[test]
    fn 測試原子替換文件() {
        let 臨時 = tempfile::tempdir().unwrap();
        let 源 = 臨時.path().join("new.dll");
        let 目標 = 臨時.path().join("bin").join("rime.dll");
        std::fs::create_dir_all(目標.parent().unwrap()).unwrap();
        std::fs::write(&目標, b"old-dll").unwrap();
        std::fs::write(&源, b"new-dll").unwrap();

        assert_ok!(原子替換文件(&源, &目標));
        assert_eq!(std::fs::read(&目標).unwrap(), b"new-dll");
    }

    #[cfg(unix)]
    #[test]
    fn 測試安裝_macos_引擎庫刷新符號鏈接清理舊版與更新插件() {
        let 臨時 = tempfile::tempdir().unwrap();
        let 來源_lib = 臨時.path().join("src_lib");
        let 目標_bin = 臨時.path().join("bin");
        std::fs::create_dir_all(來源_lib.join("rime-plugins")).unwrap();
        std::fs::create_dir_all(目標_bin.join("rime-plugins")).unwrap();

        // 預置舊版 1.17.0 主庫, 符號鏈接與舊插件
        std::fs::write(目標_bin.join("librime.1.17.0.dylib"), b"old-1.17.0").unwrap();
        std::os::unix::fs::symlink("librime.1.17.0.dylib", 目標_bin.join("librime.1.dylib"))
            .unwrap();
        std::os::unix::fs::symlink("librime.1.dylib", 目標_bin.join("librime.dylib")).unwrap();
        std::fs::write(目標_bin.join("rime-plugins/old-plugin.dylib"), b"old-plug").unwrap();

        // 準備新版 1.18.0 產物
        std::fs::write(來源_lib.join("librime.1.18.0.dylib"), b"new-1.18.0").unwrap();
        std::os::unix::fs::symlink("librime.1.18.0.dylib", 來源_lib.join("librime.1.dylib"))
            .unwrap();
        std::os::unix::fs::symlink("librime.1.dylib", 來源_lib.join("librime.dylib")).unwrap();
        std::fs::write(
            來源_lib.join("rime-plugins/librime-lua.dylib"),
            b"new-lua-plug",
        )
        .unwrap();

        let 已安裝 = assert_ok!(安裝_macos_引擎庫(&來源_lib, &目標_bin));
        assert_eq!(已安裝, 目標_bin.join("librime.1.18.0.dylib"));
        assert_eq!(
            std::fs::read(目標_bin.join("librime.1.18.0.dylib")).unwrap(),
            b"new-1.18.0"
        );
        // 舊版版本化主庫應被自動清理
        assert!(!目標_bin.join("librime.1.17.0.dylib").exists());
        // 符號鏈接已更新至新版本
        assert_eq!(
            std::fs::read_link(目標_bin.join("librime.1.dylib")).unwrap(),
            PathBuf::from("librime.1.18.0.dylib")
        );
        assert_eq!(
            std::fs::read_link(目標_bin.join("librime.dylib")).unwrap(),
            PathBuf::from("librime.1.dylib")
        );
        // 插件目錄已切換爲新版
        assert!(!目標_bin.join("rime-plugins/old-plugin.dylib").exists());
        assert_eq!(
            std::fs::read(目標_bin.join("rime-plugins/librime-lua.dylib")).unwrap(),
            b"new-lua-plug"
        );
    }
}
