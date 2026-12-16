use curl::easy::{Easy, List};
use indicatif::{ProgressBar, ProgressStyle};
use regex::Regex;
use rime_plum::下載參數;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(serde::Deserialize)]
struct 附件信息 {
    #[serde(rename = "browser_download_url")]
    下載鏈接: String,
    #[serde(rename = "digest")]
    檢驗碼: String,
    #[serde(rename = "name")]
    文件名: String,
}

#[derive(serde::Deserialize)]
struct 版本信息 {
    #[serde(rename = "assets")]
    附件清單: Vec<附件信息>,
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

// 獲取指定版本的全部附件下載鏈接
fn 全部附件下載鏈接清單(
    版本: Option<&str>,
    代理: Option<&str>,
    令牌: Option<&str>,
) -> Vec<附件信息> {
    let 版本名 = 版本.unwrap_or("");
    let 接口鏈接 = if 版本名.is_empty() {
        "https://api.github.com/repos/rime/librime/releases/latest".to_string()
    } else {
        format!(
            "https://api.github.com/repos/rime/librime/releases/tags/{}",
            版本名
        )
    };
    let mut 附件下載鏈接清單: Vec<附件信息> = Vec::new();
    let mut 客戶端 = match 構造請求客戶端(&接口鏈接, 代理, 令牌) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("初始化網絡請求失敗: {}", e);
            return 附件下載鏈接清單;
        }
    };

    let mut 響應體 = Vec::new();
    let 執行結果 = {
        let mut 傳輸 = 客戶端.transfer();
        傳輸
            .write_function(|數據| {
                響應體.extend_from_slice(數據);
                Ok(數據.len())
            })
            .and_then(|_| 傳輸.perform())
    };
    match 執行結果 {
        Ok(()) => {
            let 狀態碼 = 客戶端.response_code().unwrap_or(0);
            if (200..300).contains(&狀態碼) {
                if let Ok(版本_json) = serde_json::from_slice::<版本信息>(&響應體) {
                    附件下載鏈接清單.extend(版本_json.附件清單);
                } else {
                    eprintln!("解析 JSON 失敗");
                }
            } else {
                eprintln!("API 請求失敗: HTTP {}", 狀態碼);
            }
        }
        Err(e) => {
            eprintln!("API 請求錯誤: {}", 格式化網絡錯誤(&e));
        }
    }
    附件下載鏈接清單
}

// Windows 使用 msvc 構建的版本, macOS 用 universal
fn 獲取最終下載鏈接(
    版本: Option<&str>,
    代理: Option<&str>,
    令牌: Option<&str>,
) -> Option<附件信息> {
    let 鏈接清單 = 全部附件下載鏈接清單(版本, 代理, 令牌);
    let 系統 = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        _ => "未支持的操作系統",
    };
    if 系統 == "未支持的操作系統" {
        eprintln!(
            "您的系統 {} 不是Windows 或 macOS, 不支持該操作",
            std::env::consts::OS
        );
        return None;
    }
    // Windows 使用 msvc 構建的版本, macOS 用 universal
    let 構建 = match 系統 {
        "Windows" => "msvc",
        "macOS" => "universal",
        _ => unreachable!(),
    };
    let 系統模式 = Regex::new(系統).unwrap();
    let 構建模式 = Regex::new(構建).unwrap();
    // 小狼毫根據當前系統狀態, 保留正確的位數
    #[cfg(windows)]
    let 架構模式 = Regex::new(&視窗組件::獲取小狼毫架構模式()).unwrap();
    let 依賴組件模式 = Regex::new("deps").unwrap();
    for 附件 in 鏈接清單 {
        let 鏈接 = &附件.下載鏈接;
        // 排除deps附件
        #[cfg(windows)]
        {
            let mut 判斷條件 =
                系統模式.is_match(鏈接) && 構建模式.is_match(鏈接) && !依賴組件模式.is_match(鏈接);
            判斷條件 = 判斷條件 && 架構模式.is_match(鏈接);
            if 判斷條件 {
                return Some(附件);
            }
        }
        #[cfg(not(windows))]
        {
            let 判斷條件 =
                系統模式.is_match(鏈接) && 構建模式.is_match(鏈接) && !依賴組件模式.is_match(鏈接);
            if 判斷條件 {
                return Some(附件);
            }
        }
    }
    None
}

// 已實現 小狼毫 更新rime.dll
fn 下載並更新引擎庫(
    附件: &附件信息,
    域名: String,
    代理: Option<&str>,
) -> anyhow::Result<()> {
    let 路徑 = Path::new(&附件.下載鏈接);
    let mut 下載鏈接 = 附件.下載鏈接.clone();
    if 域名 != "github.com" {
        下載鏈接 = 下載鏈接.replace("github.com", &域名);
    }
    // 使用附件信息中的文件名, 如果無法獲取則使用默認名稱
    let mut 文件名 = 附件.文件名.clone();
    if 文件名.is_empty() {
        文件名 = 路徑
            .file_name()
            .and_then(|名字| 名字.to_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "无效文件名".to_string());
    }
    // 若本地已存在且 sha256 匹配, 直接使用
    let 本地文件路徑 = PathBuf::from(&文件名);
    if 本地文件路徑.exists() {
        match 驗證文件哈希(&本地文件路徑, &附件.檢驗碼) {
            Ok(true) => {
                println!(" '{}' 已存在且校驗碼匹配, 跳過下載.", 文件名);
                return 解壓並更新引擎(&文件名);
            }
            Ok(false) => {
                println!(" '{}' 已存在但校驗碼不符, 重新下載.", 文件名);
            }
            Err(e) => {
                eprintln!(" 無法校驗本地文件, 將重新下載: {}", e);
            }
        }
    }

    let mut 客戶端 = 構造請求客戶端(&下載鏈接, 代理, None)?;
    客戶端.fail_on_error(true).map_err(網絡錯誤)?;
    客戶端.progress(true).map_err(網絡錯誤)?;

    // 創建進度條並設置樣式
    let 進度條 = ProgressBar::new(0);
    進度條.set_style(
        ProgressStyle::default_bar()
            .template("{spinner}[{bar:40}] {percent}% ({bytes} / {total_bytes}) (eta: {eta}) {msg}")
            .unwrap()
            .progress_chars("█>-"),
    );
    // 創建文件
    let mut 目標文件 = match File::create(&文件名) {
        Ok(f) => f,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                anyhow::bail!(format!("文件 {} 已經存在.", 文件名));
            } else if e.kind() == std::io::ErrorKind::PermissionDenied {
                anyhow::bail!(format!("訪問權限被拒, {} 正在被使用或被鎖.", 文件名));
            } else {
                anyhow::bail!(format!("創建文件 {} 失敗: {}", 文件名, e));
            }
        }
    };

    let 開始的時間 = Instant::now();
    let mut 寫入錯誤: Option<std::io::Error> = None;
    let 下載結果 = {
        let mut 傳輸 = 客戶端.transfer();
        傳輸
            .progress_function(|總字節, 已下載, _, _| {
                if 總字節 > 0.0 {
                    進度條.set_length(總字節 as u64);
                }
                let 已下載數 = 已下載 as u64;
                進度條.set_position(已下載數);
                let 歷時 = 開始的時間.elapsed().as_secs_f64();
                if 歷時 > 0.0 {
                    let 網速 = 已下載 / 歷時;
                    let 網速字符串 = if 網速 >= 1_048_576.0 {
                        format!("{:.2} MB/s", 網速 / 1_048_576.0)
                    } else if 網速 >= 1_024.0 {
                        format!("{:.2} KB/s", 網速 / 1_024.0)
                    } else {
                        format!("{:.2} B/s", 網速)
                    };
                    進度條.set_message(format!("[{}]\n {} 下載中... ", 網速字符串, 文件名));
                }
                true
            })
            .map_err(網絡錯誤)?;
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
        eprintln!();
        return Err(e.into());
    }
    if let Err(e) = 下載結果 {
        進度條.abandon();
        eprintln!();
        let 狀態碼 = 客戶端.response_code().unwrap_or(0);
        if 狀態碼 >= 400 {
            anyhow::bail!("下載文件失敗: HTTP {} ({})", 狀態碼, 格式化網絡錯誤(&e));
        }
        return Err(網絡錯誤(e));
    }

    目標文件.flush()?;
    進度條.set_message(format!("\n '{}' 下載完成!", 文件名));
    進度條.finish();
    println!();
    // 下載完成後驗證sha256
    if 驗證文件哈希(&本地文件路徑, &附件.檢驗碼)? {
        解壓並更新引擎(&文件名)
    } else {
        anyhow::bail!(format!("'{}' 下載後校驗碼不匹配, 請重試.", 文件名))
    }
}

#[cfg(windows)]
mod 視窗組件 {
    use std::ffi::OsStr;
    use windows::Win32::System::SystemInformation::{
        GetNativeSystemInfo, PROCESSOR_ARCHITECTURE, PROCESSOR_ARCHITECTURE_AMD64,
        PROCESSOR_ARCHITECTURE_ARM64, SYSTEM_INFO,
    };
    use windows_version::OsVersion;
    use winreg::RegKey;

    fn 檢查架構(arch: PROCESSOR_ARCHITECTURE) -> bool {
        let mut info = SYSTEM_INFO::default();
        unsafe {
            GetNativeSystemInfo(&mut info);
            info.Anonymous.Anonymous.wProcessorArchitecture == arch
        }
    }

    fn 系統是amd64架構() -> bool {
        檢查架構(PROCESSOR_ARCHITECTURE_AMD64)
    }

    fn 系統是arm64架構() -> bool {
        檢查架構(PROCESSOR_ARCHITECTURE_ARM64)
    }

    fn 版本高於_win11() -> bool {
        let 系統版本 = OsVersion::current();
        系統版本.major > 10 && 系統版本.build >= 22000
    }

    pub fn 獲取小狼毫架構模式() -> String {
        if 版本高於_win11() {
            if 系統是arm64架構() || 系統是amd64架構() {
                "x64".to_string()
            } else {
                "x86".to_string()
            }
        } else {
            if 系統是amd64架構() {
                "x64".to_string()
            } else {
                "x86".to_string()
            }
        }
    }

    pub fn 獲取小狼毫程序目錄() -> Option<String> {
        let 註冊表路徑 = {
            if 系統是arm64架構() || 系統是amd64架構() {
                OsStr::new("SOFTWARE\\WOW6432Node\\Rime\\Weasel")
            } else {
                OsStr::new("SOFTWARE\\Rime\\Weasel")
            }
        };
        RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
            .open_subkey(註冊表路徑)
            .and_then(|注冊表鍵| 注冊表鍵.get_value("WeaselRoot"))
            .ok()
    }
}

#[cfg(windows)]
fn 解壓並更新引擎(文件名: &String) -> anyhow::Result<()> {
    match 視窗組件::獲取小狼毫程序目錄() {
        Some(小狼毫根目錄) => {
            let 小狼毫算法服務 = Path::new(&小狼毫根目錄).join("WeaselServer.exe");
            if 小狼毫算法服務.exists() {
                let 目錄名 = 文件名.replace(".7z", "");
                // 解壓壓縮包
                sevenz_rust2::decompress_file(&文件名, &目錄名).expect("完成!");
                println!(" '{}' 已解壓到 '{}'", &文件名, &目錄名);
                // 退出小狼毫算法服務
                let _ = std::process::Command::new(&小狼毫算法服務)
                    .arg("/q")
                    .spawn()?
                    .wait()?;
                // 等待500毫秒, 待小狼毫算法服務退出完成
                std::thread::sleep(std::time::Duration::from_millis(500));
                println!(" 小狼毫服務 '{}' 已退出", &小狼毫算法服務.display());
                let 目標庫文件 = Path::new(&小狼毫根目錄).join("rime.dll");
                // 複製新文件
                match std::fs::copy(
                    Path::new(&目錄名.as_str()).join("dist/lib/rime.dll"),
                    &目標庫文件,
                ) {
                    Ok(_) => {
                        println!(" 中州韻引擎 '{}' 已更新", &目標庫文件.display())
                    }
                    Err(e) => {
                        eprintln!("複製文件時發生錯誤: {}", e)
                    }
                }
                // 啓動小狼毫算法服務
                let _ = std::process::Command::new(&小狼毫算法服務)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()?;
                println!(" 小狼毫服務 '{}' 已重啓", &小狼毫算法服務.display());
                // 刪除臨時目錄
                match std::fs::remove_dir_all(&目錄名) {
                    Ok(_) => {
                        println!(" 臨時目錄 '{}' 已刪除", &目錄名);
                    }
                    Err(e) => {
                        anyhow::bail!(" 無法刪除目錄 '{}', {}", &目錄名, e);
                    }
                }
                Ok(())
            } else {
                anyhow::bail!("WeaselServer.exe 未找到.");
            }
        }
        None => {
            anyhow::bail!("WeaselRoot 未成功讀取.");
        }
    }
}

#[cfg(not(windows))]
fn 解壓並更新引擎(文件名: &str) -> anyhow::Result<()> {
    anyhow::bail!(
        "當前平台 ({}) 暫不支持自動解壓更新引擎庫 (壓縮包已保存至 {}), 請手動安裝或使用系統包管理器",
        std::env::consts::OS,
        文件名
    )
}

pub fn 更新引擎庫(版本: &str, 參數: &下載參數) -> anyhow::Result<()> {
    let 代理 = 參數.代理地址();
    // token 允許從參數傳入, 也允許回退到環境變量;
    let token_owned = match 參數.令牌() {
        Some(t) => Some(t.to_string()),
        None => std::env::var("GITHUB_TOKEN")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("GH_TOKEN").ok().filter(|s| !s.is_empty())),
    };
    let 令牌 = token_owned.as_deref();
    let 附件 = 獲取最終下載鏈接(Some(版本), 代理, 令牌);
    let 倉庫 = 參數.倉庫域名().unwrap_or("github.com").to_string();
    if let Some(附件) = 附件 {
        下載並更新引擎庫(&附件, 倉庫, 代理)
    } else {
        anyhow::bail!("未找到合適的下載鏈接.");
    }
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
    use super::清理額外信息;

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
}
