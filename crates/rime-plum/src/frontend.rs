use anyhow::{anyhow, bail};
use std::fmt;
use std::path::PathBuf;
use std::process::Command;
use std::str::FromStr;

/// 已知的本地 Rime 輸入法前端類型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum 前端類型 {
    鼠須管,
    小狼毫,
    IbusRime,
    FcitxRime,
    Fcitx5Rime,
    EmacsRime,
}

impl 前端類型 {
    pub fn 規範名稱(self) -> &'static str {
        match self {
            Self::鼠須管 => "squirrel",
            Self::小狼毫 => "weasel",
            Self::IbusRime => "ibus-rime",
            Self::FcitxRime => "fcitx-rime",
            Self::Fcitx5Rime => "fcitx5-rime",
            Self::EmacsRime => "emacs-rime",
        }
    }
}

impl fmt::Display for 前端類型 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.規範名稱())
    }
}

impl FromStr for 前端類型 {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "squirrel" | "rime/squirrel" => Ok(Self::鼠須管),
            "weasel" | "rime/weasel" => Ok(Self::小狼毫),
            "ibus-rime" | "rime/ibus-rime" => Ok(Self::IbusRime),
            "fcitx-rime" | "fcitx/fcitx-rime" => Ok(Self::FcitxRime),
            "fcitx5-rime" | "fcitx5/fcitx5-rime" => Ok(Self::Fcitx5Rime),
            "emacs-rime" => Ok(Self::EmacsRime),
            other => bail!(
                "未知的前端名稱: {} (可選: squirrel, weasel, ibus-rime, fcitx-rime, fcitx5-rime, emacs-rime)",
                other
            ),
        }
    }
}

/// 命令行與環境變量傳入的前端選擇
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum 前端選擇 {
    自動,
    指定(前端類型),
}

impl fmt::Display for 前端選擇 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::自動 => f.write_str("auto"),
            Self::指定(類型) => write!(f, "{類型}"),
        }
    }
}

impl FromStr for 前端選擇 {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let 正規化 = s.trim();
        if 正規化.eq_ignore_ascii_case("auto") {
            return Ok(Self::自動);
        }
        正規化.parse::<前端類型>().map(Self::指定).map_err(|_| {
            anyhow!(
                "未知的前端名稱: {} (可選: auto, squirrel, weasel, ibus-rime, fcitx-rime, fcitx5-rime, emacs-rime)",
                正規化
            )
        })
    }
}

/// 探測或解析得到的前端及其用戶目錄與共享數據目錄
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 前端信息 {
    pub 類型: 前端類型,
    pub 用戶目錄: PathBuf,
    /// 前端軟件自帶的預設共享數據目錄 (`shared_data_dir`, 作為後備源碼目錄)
    pub 共享目錄: Option<PathBuf>,
}

impl fmt::Display for 前端信息 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.類型, self.用戶目錄.display())
    }
}

/// 根據用家指定或自動探測策略, 解析目標前端與其用戶數據目錄
pub fn 解析前端(選擇: 前端選擇) -> anyhow::Result<前端信息> {
    let 環境 = 系統環境::從當前系統();
    按環境解析前端(選擇, 目標平台::當前(), &環境)
}

/// 探測本機已安裝或已存在用戶目錄的全部前端 (依當前平台優先級排序)
pub fn 探測全部前端() -> Vec<前端信息> {
    let 環境 = 系統環境::從當前系統();
    按平台探測全部前端(目標平台::當前(), &環境)
}

/// 查詢本機小狼毫 (Weasel) 的安裝程序目錄 (`WeaselRoot`, 僅 Windows 有效)
pub fn 查詢小狼毫程序目錄() -> Option<PathBuf> {
    讀取小狼毫註冊表().1
}

/// 爲指定輸入法前端構造原生重新部署命令 (若該前端無通用外部 CLI 則返回 `None`)
fn 構造前端部署命令(
    類型: 前端類型,
    env: &系統環境,
) -> Option<(PathBuf, Vec<&'static str>)> {
    match 類型 {
        前端類型::鼠須管 => {
            if env.squirrel_app_exists {
                Some((
                    PathBuf::from("/Library/Input Methods/Squirrel.app/Contents/MacOS/Squirrel"),
                    vec!["--reload"],
                ))
            } else {
                None
            }
        }
        前端類型::小狼毫 => env
            .weasel_root
            .as_ref()
            .map(|root| (root.join("WeaselDeployer.exe"), vec!["/deploy"])),
        前端類型::Fcitx5Rime => Some((PathBuf::from("fcitx5-remote"), vec!["-r"])),
        前端類型::FcitxRime => Some((PathBuf::from("fcitx-remote"), vec!["-r"])),
        前端類型::IbusRime | 前端類型::EmacsRime => None,
    }
}

/// 在就地部署模式下喚起輸入法前端自身的重新部署/重載程序.
/// 返回 `Ok(true)` 表示已成功觸發前端命令; 返回 `Ok(false)` 表示該前端需手動觸發 (並已輸出友好指引).
pub fn 觸發前端重新部署(類型: 前端類型) -> anyhow::Result<bool> {
    let 環境 = 系統環境::從當前系統();
    let Some((程序, 參數)) = 構造前端部署命令(類型, &環境) else {
        match 類型 {
            前端類型::EmacsRime => {
                log::info!("請在 Emacs 中執行 `M-x rime-deploy` 以使新配置生效");
            }
            _ => {
                log::info!(
                    "請在輸入法前端 [{}] 菜單中點擊 [重新部署] 以使新配置生效",
                    類型
                );
            }
        }
        return Ok(false);
    };

    log::info!(
        "正在觸發前端 [{}] 重新部署: {} {}",
        類型,
        程序.display(),
        參數.join(" ")
    );
    match Command::new(&程序).args(&參數).status() {
        Ok(status) if status.success() => {
            log::info!("已觸發前端 [{}] 重新部署", 類型);
            Ok(true)
        }
        Ok(status) => {
            bail!(
                "觸發前端 [{}] 重新部署失敗 (退出碼: {:?}): {} {}",
                類型,
                status.code(),
                程序.display(),
                參數.join(" ")
            );
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            log::warn!(
                "找不到前端部署命令 ({}), 請在 [{}] 菜單中手動點擊 [重新部署]",
                程序.display(),
                類型
            );
            Ok(false)
        }
        Err(e) => Err(anyhow!(
            "無法啓動前端 [{}] 部署命令 ({}): {}",
            類型,
            程序.display(),
            e
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum 目標平台 {
    MacOS,
    Windows,
    Linux,
    其他,
}

impl 目標平台 {
    fn 當前() -> Self {
        match std::env::consts::OS {
            "macos" => Self::MacOS,
            "windows" => Self::Windows,
            "linux" => Self::Linux,
            _ => Self::其他,
        }
    }
}

#[derive(Debug, Default)]
struct 系統環境 {
    home: Option<PathBuf>,
    xdg_config_home: Option<PathBuf>,
    xdg_data_home: Option<PathBuf>,
    appdata: Option<PathBuf>,
    weasel_user_dir: Option<PathBuf>,
    weasel_root: Option<PathBuf>,
    weasel_installed: bool,
    squirrel_app_exists: bool,
    linux_shared_data_dir: Option<PathBuf>,
    emacs_rime_dir: Option<PathBuf>,
    允許調用_emacs: bool,
}

impl 系統環境 {
    fn 從當前系統() -> Self {
        let (weasel_user_dir, weasel_root) = 讀取小狼毫註冊表();
        let weasel_installed = weasel_root.is_some();
        let squirrel_app_exists = cfg!(target_os = "macos")
            && std::path::Path::new("/Library/Input Methods/Squirrel.app").exists();
        let linux_shared_data_dir = if cfg!(target_os = "linux") {
            ["/usr/share/rime-data", "/usr/local/share/rime-data"]
                .iter()
                .map(PathBuf::from)
                .find(|p| p.is_dir())
        } else {
            None
        };
        Self {
            home: 讀取非空環境路徑("HOME").or_else(|| 讀取非空環境路徑("USERPROFILE")),
            xdg_config_home: 讀取非空環境路徑("XDG_CONFIG_HOME"),
            xdg_data_home: 讀取非空環境路徑("XDG_DATA_HOME"),
            appdata: 讀取非空環境路徑("APPDATA"),
            weasel_user_dir,
            weasel_root,
            weasel_installed,
            squirrel_app_exists,
            linux_shared_data_dir,
            emacs_rime_dir: None,
            允許調用_emacs: true,
        }
    }

    fn xdg_config_目錄(&self) -> Option<PathBuf> {
        self.xdg_config_home
            .clone()
            .or_else(|| self.home.as_ref().map(|h| h.join(".config")))
    }

    fn xdg_data_目錄(&self) -> Option<PathBuf> {
        self.xdg_data_home
            .clone()
            .or_else(|| self.home.as_ref().map(|h| h.join(".local").join("share")))
    }
}

fn 讀取非空環境路徑(變量名: &str) -> Option<PathBuf> {
    std::env::var_os(變量名)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[cfg(windows)]
fn 讀取小狼毫註冊表() -> (Option<PathBuf>, Option<PathBuf>) {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    let user_dir = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Rime\Weasel")
        .and_then(|key| key.get_value::<String, _>("RimeUserDir"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    let weasel_root = [r"SOFTWARE\WOW6432Node\Rime\Weasel", r"SOFTWARE\Rime\Weasel"]
        .iter()
        .find_map(|path| {
            RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey(path)
                .and_then(|key| key.get_value::<String, _>("WeaselRoot"))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        });

    (user_dir, weasel_root)
}

#[cfg(not(windows))]
fn 讀取小狼毫註冊表() -> (Option<PathBuf>, Option<PathBuf>) {
    (None, None)
}

fn 查詢本機_emacs_用戶目錄() -> Option<PathBuf> {
    let output = Command::new("emacs")
        .args([
            "--quick",
            "--batch",
            "--eval",
            r#"(princ (expand-file-name "rime" user-emacs-directory))"#,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let 路徑文本 = String::from_utf8(output.stdout).ok()?;
    let 路徑文本 = 路徑文本.trim();
    if 路徑文本.is_empty() {
        None
    } else {
        Some(PathBuf::from(路徑文本))
    }
}

fn 按環境解析用戶目錄(
    類型: 前端類型, env: &系統環境
) -> anyhow::Result<PathBuf> {
    match 類型 {
        前端類型::鼠須管 => env
            .home
            .as_ref()
            .map(|h| h.join("Library").join("Rime"))
            .ok_or_else(|| anyhow!("無法確定鼠須管用戶目錄: 未設置環境變量 HOME")),
        前端類型::小狼毫 => {
            if let Some(dir) = &env.weasel_user_dir {
                return Ok(dir.clone());
            }
            env.appdata.as_ref().map(|a| a.join("Rime")).ok_or_else(|| {
                anyhow!("無法確定小狼毫用戶目錄: 未找到註冊表 RimeUserDir 且未設置環境變量 APPDATA")
            })
        }
        前端類型::IbusRime => env
            .xdg_config_目錄()
            .map(|c| c.join("ibus").join("rime"))
            .ok_or_else(|| anyhow!("無法確定 ibus-rime 用戶目錄: 未設置 XDG_CONFIG_HOME 或 HOME")),
        前端類型::FcitxRime => env
            .xdg_config_目錄()
            .map(|c| c.join("fcitx").join("rime"))
            .ok_or_else(|| anyhow!("無法確定 fcitx-rime 用戶目錄: 未設置 XDG_CONFIG_HOME 或 HOME")),
        前端類型::Fcitx5Rime => env
            .xdg_data_目錄()
            .map(|d| d.join("fcitx5").join("rime"))
            .ok_or_else(|| anyhow!("無法確定 fcitx5-rime 用戶目錄: 未設置 XDG_DATA_HOME 或 HOME")),
        前端類型::EmacsRime => {
            if let Some(dir) = &env.emacs_rime_dir {
                return Ok(dir.clone());
            }
            if env.允許調用_emacs {
                if let Some(dir) = 查詢本機_emacs_用戶目錄() {
                    return Ok(dir);
                }
            }
            let xdg_emacs = env.xdg_config_目錄().map(|c| c.join("emacs").join("rime"));
            let dot_emacs = env.home.as_ref().map(|h| h.join(".emacs.d").join("rime"));

            if let Some(ref dir) = xdg_emacs {
                if dir.exists() {
                    return Ok(dir.clone());
                }
            }
            if let Some(ref dir) = dot_emacs {
                if dir.exists() {
                    return Ok(dir.clone());
                }
            }
            if let Some(ref dir) = xdg_emacs {
                if env.xdg_config_home.is_some()
                    || dir.parent().map(|p| p.exists()).unwrap_or(false)
                {
                    return Ok(dir.clone());
                }
            }
            dot_emacs
                .or_else(|| {
                    env.appdata
                        .as_ref()
                        .map(|a| a.join(".emacs.d").join("rime"))
                })
                .ok_or_else(|| {
                    anyhow!("無法確定 emacs-rime 用戶目錄: 未找到 emacs 命令且未設置 HOME")
                })
        }
    }
}

fn 按環境解析共享目錄(
    類型: 前端類型, 平台: 目標平台, env: &系統環境
) -> Option<PathBuf> {
    let 鼠須管共享 = || {
        if env.squirrel_app_exists {
            Some(PathBuf::from(
                "/Library/Input Methods/Squirrel.app/Contents/SharedSupport",
            ))
        } else {
            None
        }
    };
    let 小狼毫共享 = || env.weasel_root.as_ref().map(|r| r.join("data"));

    match 類型 {
        前端類型::鼠須管 => 鼠須管共享(),
        前端類型::小狼毫 => 小狼毫共享(),
        前端類型::IbusRime | 前端類型::FcitxRime | 前端類型::Fcitx5Rime => {
            env.linux_shared_data_dir.clone()
        }
        前端類型::EmacsRime => match 平台 {
            目標平台::MacOS => 鼠須管共享(),
            目標平台::Windows => 小狼毫共享(),
            目標平台::Linux => env.linux_shared_data_dir.clone(),
            目標平台::其他 => None,
        },
    }
}

fn 按平台探測全部前端(平台: 目標平台, env: &系統環境) -> Vec<前端信息> {
    let mut 結果 = Vec::new();
    match 平台 {
        目標平台::MacOS => {
            if let Ok(目錄) = 按環境解析用戶目錄(前端類型::鼠須管, env) {
                if env.squirrel_app_exists || 目錄.exists() {
                    結果.push(前端信息 {
                        類型: 前端類型::鼠須管,
                        用戶目錄: 目錄,
                        共享目錄: 按環境解析共享目錄(前端類型::鼠須管, 平台, env),
                    });
                }
            }
            if let Ok(目錄) = 按環境解析用戶目錄(前端類型::EmacsRime, env) {
                if 目錄.exists() {
                    結果.push(前端信息 {
                        類型: 前端類型::EmacsRime,
                        用戶目錄: 目錄,
                        共享目錄: 按環境解析共享目錄(前端類型::EmacsRime, 平台, env),
                    });
                }
            }
        }
        目標平台::Windows => {
            if let Ok(目錄) = 按環境解析用戶目錄(前端類型::小狼毫, env) {
                if env.weasel_installed
                    || env.weasel_root.is_some()
                    || env.weasel_user_dir.is_some()
                    || 目錄.exists()
                {
                    結果.push(前端信息 {
                        類型: 前端類型::小狼毫,
                        用戶目錄: 目錄,
                        共享目錄: 按環境解析共享目錄(前端類型::小狼毫, 平台, env),
                    });
                }
            }
            if let Ok(目錄) = 按環境解析用戶目錄(前端類型::EmacsRime, env) {
                if 目錄.exists() {
                    結果.push(前端信息 {
                        類型: 前端類型::EmacsRime,
                        用戶目錄: 目錄,
                        共享目錄: 按環境解析共享目錄(前端類型::EmacsRime, 平台, env),
                    });
                }
            }
        }
        目標平台::Linux => {
            for 類型 in [
                前端類型::IbusRime,
                前端類型::FcitxRime,
                前端類型::Fcitx5Rime,
                前端類型::EmacsRime,
            ] {
                if let Ok(目錄) = 按環境解析用戶目錄(類型, env) {
                    if 目錄.exists() {
                        結果.push(前端信息 {
                            類型,
                            用戶目錄: 目錄,
                            共享目錄: 按環境解析共享目錄(類型, 平台, env),
                        });
                    }
                }
            }
        }
        目標平台::其他 => {
            if let Ok(目錄) = 按環境解析用戶目錄(前端類型::EmacsRime, env) {
                if 目錄.exists() {
                    結果.push(前端信息 {
                        類型: 前端類型::EmacsRime,
                        用戶目錄: 目錄,
                        共享目錄: None,
                    });
                }
            }
        }
    }
    結果
}

fn 按環境解析前端(
    選擇: 前端選擇,
    平台: 目標平台,
    env: &系統環境,
) -> anyhow::Result<前端信息> {
    match 選擇 {
        前端選擇::指定(類型) => {
            let 用戶目錄 = 按環境解析用戶目錄(類型, env)?;
            Ok(前端信息 {
                類型,
                用戶目錄,
                共享目錄: 按環境解析共享目錄(類型, 平台, env),
            })
        }
        前端選擇::自動 => {
            let 候選列表 = 按平台探測全部前端(平台, env);
            if let Some(首選) = 候選列表.first() {
                if 候選列表.len() > 1 {
                    let 全部名稱: Vec<String> =
                        候選列表.iter().map(|info| info.to_string()).collect();
                    log::warn!(
                        "檢測到多個本地前端 [{}], 默認選用 {}; 可通過 --frontend 指定其他前端",
                        全部名稱.join(", "),
                        首選
                    );
                }
                return Ok(首選.clone());
            }

            // macOS 與 Windows 原生前端唯一, 首次安裝目錄尚未建立時仍可回退至默認前端
            match 平台 {
                目標平台::MacOS => {
                    let 用戶目錄 = 按環境解析用戶目錄(前端類型::鼠須管, env)?;
                    log::debug!(
                        "未檢測到既存前端目錄, macOS 默認回退至 squirrel ({})",
                        用戶目錄.display()
                    );
                    Ok(前端信息 {
                        類型: 前端類型::鼠須管,
                        用戶目錄,
                        共享目錄: 按環境解析共享目錄(前端類型::鼠須管, 平台, env),
                    })
                }
                目標平台::Windows => {
                    let 用戶目錄 = 按環境解析用戶目錄(前端類型::小狼毫, env)?;
                    log::debug!(
                        "未檢測到既存前端目錄, Windows 默認回退至 weasel ({})",
                        用戶目錄.display()
                    );
                    Ok(前端信息 {
                        類型: 前端類型::小狼毫,
                        用戶目錄,
                        共享目錄: 按環境解析共享目錄(前端類型::小狼毫, 平台, env),
                    })
                }
                目標平台::Linux | 目標平台::其他 => bail!(
                    "未能自動檢測到本地 Rime 前端, 請通過 --frontend (如 ibus-rime, fcitx-rime, fcitx5-rime, emacs-rime) 或 --target-dir 顯式指定部署目標"
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};
    use std::fs;

    #[test]
    fn 測試前端名稱解析與格式化() {
        assert_eq!(assert_ok!("squirrel".parse::<前端類型>()), 前端類型::鼠須管);
        assert_eq!(
            assert_ok!("rime/squirrel".parse::<前端類型>()),
            前端類型::鼠須管
        );
        assert_eq!(assert_ok!("WEASEL".parse::<前端類型>()), 前端類型::小狼毫);
        assert_eq!(
            assert_ok!("rime/weasel".parse::<前端類型>()),
            前端類型::小狼毫
        );
        assert_eq!(
            assert_ok!("rime/ibus-rime".parse::<前端類型>()),
            前端類型::IbusRime
        );
        assert_eq!(
            assert_ok!("fcitx/fcitx-rime".parse::<前端類型>()),
            前端類型::FcitxRime
        );
        assert_eq!(
            assert_ok!("fcitx5/fcitx5-rime".parse::<前端類型>()),
            前端類型::Fcitx5Rime
        );
        assert_eq!(
            assert_ok!("emacs-rime".parse::<前端類型>()),
            前端類型::EmacsRime
        );
        assert_err!("unknown-ime".parse::<前端類型>());

        assert_eq!(assert_ok!("AUTO".parse::<前端選擇>()), 前端選擇::自動);
        assert_eq!(
            assert_ok!("rime/squirrel".parse::<前端選擇>()),
            前端選擇::指定(前端類型::鼠須管)
        );
        assert_eq!(前端類型::IbusRime.to_string(), "ibus-rime");
        assert_eq!(前端選擇::自動.to_string(), "auto");
    }

    #[test]
    fn 測試各平台用戶目錄解析規則() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let xdg_cfg = tmp.path().join("xdg_cfg");
        let xdg_data = tmp.path().join("xdg_data");
        let appdata = tmp.path().join("appdata");
        let custom_weasel = tmp.path().join("D_WeaselUserDir");

        let env = 系統環境 {
            home: Some(home.clone()),
            xdg_config_home: Some(xdg_cfg.clone()),
            xdg_data_home: Some(xdg_data.clone()),
            appdata: Some(appdata.clone()),
            weasel_user_dir: Some(custom_weasel.clone()),
            ..Default::default()
        };

        assert_eq!(
            assert_ok!(按環境解析用戶目錄(前端類型::鼠須管, &env)),
            home.join("Library/Rime")
        );
        // 註冊表 RimeUserDir 應優先於 APPDATA
        assert_eq!(
            assert_ok!(按環境解析用戶目錄(前端類型::小狼毫, &env)),
            custom_weasel
        );
        // XDG 環境變量優先
        assert_eq!(
            assert_ok!(按環境解析用戶目錄(前端類型::IbusRime, &env)),
            xdg_cfg.join("ibus/rime")
        );
        assert_eq!(
            assert_ok!(按環境解析用戶目錄(前端類型::FcitxRime, &env)),
            xdg_cfg.join("fcitx/rime")
        );
        assert_eq!(
            assert_ok!(按環境解析用戶目錄(前端類型::Fcitx5Rime, &env)),
            xdg_data.join("fcitx5/rime")
        );

        // 未設註冊表與 XDG 時應回退至標準默認目錄
        let fallback_env = 系統環境 {
            home: Some(home.clone()),
            appdata: Some(appdata.clone()),
            ..Default::default()
        };
        assert_eq!(
            assert_ok!(按環境解析用戶目錄(前端類型::小狼毫, &fallback_env)),
            appdata.join("Rime")
        );
        assert_eq!(
            assert_ok!(按環境解析用戶目錄(
                前端類型::IbusRime,
                &fallback_env
            )),
            home.join(".config/ibus/rime")
        );
        assert_eq!(
            assert_ok!(按環境解析用戶目錄(
                前端類型::EmacsRime,
                &fallback_env
            )),
            home.join(".emacs.d/rime")
        );
    }

    #[test]
    fn 測試自動探測前端_linux單選與多選及無命中防呆() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let env = 系統環境 {
            home: Some(home.clone()),
            ..Default::default()
        };

        // 1. 無任何前端目錄時, Linux 應拒絕盲猜並報錯
        assert!(按平台探測全部前端(目標平台::Linux, &env).is_empty());
        assert_err!(按環境解析前端(前端選擇::自動, 目標平台::Linux, &env));

        // 2. 僅存在 ibus-rime 時準確命中
        fs::create_dir_all(home.join(".config/ibus/rime")).unwrap();
        let 命中 = assert_ok!(按環境解析前端(前端選擇::自動, 目標平台::Linux, &env));
        assert_eq!(命中.類型, 前端類型::IbusRime);

        // 3. 同時存在 ibus-rime 與 fcitx5-rime 時, 優先選中 ibus-rime 且全部列舉
        fs::create_dir_all(home.join(".local/share/fcitx5/rime")).unwrap();
        let 全部 = 按平台探測全部前端(目標平台::Linux, &env);
        assert_eq!(全部.len(), 2);
        assert_eq!(全部[0].類型, 前端類型::IbusRime);
        assert_eq!(全部[1].類型, 前端類型::Fcitx5Rime);
        let 首選 = assert_ok!(按環境解析前端(前端選擇::自動, 目標平台::Linux, &env));
        assert_eq!(首選.類型, 前端類型::IbusRime);
    }

    #[test]
    fn 測試自動探測前端_macos與windows回退與優先順序() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let appdata = tmp.path().join("appdata");

        // macOS 無既存目錄時回退至 squirrel
        let mac_env = 系統環境 {
            home: Some(home.clone()),
            ..Default::default()
        };
        let mac_hit = assert_ok!(按環境解析前端(
            前端選擇::自動,
            目標平台::MacOS,
            &mac_env
        ));
        assert_eq!(mac_hit.類型, 前端類型::鼠須管);
        assert_eq!(mac_hit.用戶目錄, home.join("Library/Rime"));

        // Windows 註冊表自定義 RimeUserDir 時自動命中並採用該目錄
        let custom_dir = tmp.path().join("CustomRime");
        let win_env = 系統環境 {
            appdata: Some(appdata),
            weasel_user_dir: Some(custom_dir.clone()),
            weasel_installed: true,
            ..Default::default()
        };
        let win_hit = assert_ok!(按環境解析前端(
            前端選擇::自動,
            目標平台::Windows,
            &win_env
        ));
        assert_eq!(win_hit.類型, 前端類型::小狼毫);
        assert_eq!(win_hit.用戶目錄, custom_dir);
    }

    #[test]
    fn 測試各平台前端共享數據目錄解析() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");

        // macOS 鼠須管存在時探測 SharedSupport
        let mac_env = 系統環境 {
            home: Some(home.clone()),
            squirrel_app_exists: true,
            ..Default::default()
        };
        let sq = assert_ok!(按環境解析前端(
            前端選擇::指定(前端類型::鼠須管),
            目標平台::MacOS,
            &mac_env
        ));
        assert_eq!(
            sq.共享目錄,
            Some(PathBuf::from(
                "/Library/Input Methods/Squirrel.app/Contents/SharedSupport"
            ))
        );

        // Windows 小狼毫拼接 WeaselRoot\data
        let weasel_root = tmp.path().join("Weasel");
        let win_env = 系統環境 {
            appdata: Some(tmp.path().join("AppData")),
            weasel_root: Some(weasel_root.clone()),
            weasel_installed: true,
            ..Default::default()
        };
        let ws = assert_ok!(按環境解析前端(
            前端選擇::指定(前端類型::小狼毫),
            目標平台::Windows,
            &win_env
        ));
        assert_eq!(ws.共享目錄, Some(weasel_root.join("data")));

        // Linux 前端解析共享數據目錄
        let linux_shared = tmp.path().join("rime-data");
        let linux_env = 系統環境 {
            home: Some(home),
            linux_shared_data_dir: Some(linux_shared.clone()),
            ..Default::default()
        };
        let f5 = assert_ok!(按環境解析前端(
            前端選擇::指定(前端類型::Fcitx5Rime),
            目標平台::Linux,
            &linux_env
        ));
        assert_eq!(f5.共享目錄, Some(linux_shared));
    }

    #[test]
    fn 測試各前端原生重新部署命令構造() {
        let tmp = tempfile::tempdir().unwrap();
        let weasel_root = tmp.path().join("Weasel");
        let env = 系統環境 {
            squirrel_app_exists: true,
            weasel_root: Some(weasel_root.clone()),
            ..Default::default()
        };

        assert_eq!(
            構造前端部署命令(前端類型::鼠須管, &env),
            Some((
                PathBuf::from("/Library/Input Methods/Squirrel.app/Contents/MacOS/Squirrel"),
                vec!["--reload"],
            ))
        );
        assert_eq!(
            構造前端部署命令(前端類型::小狼毫, &env),
            Some((weasel_root.join("WeaselDeployer.exe"), vec!["/deploy"]))
        );
        assert_eq!(
            構造前端部署命令(前端類型::Fcitx5Rime, &env),
            Some((PathBuf::from("fcitx5-remote"), vec!["-r"]))
        );
        assert_eq!(
            構造前端部署命令(前端類型::FcitxRime, &env),
            Some((PathBuf::from("fcitx-remote"), vec!["-r"]))
        );
        assert_eq!(構造前端部署命令(前端類型::IbusRime, &env), None);
        assert_eq!(構造前端部署命令(前端類型::EmacsRime, &env), None);
    }
}
