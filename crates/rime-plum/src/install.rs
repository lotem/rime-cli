use std::collections::BTreeMap;
use std::fs;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::download::檢出倉庫分支;
use crate::manifest::安裝規則;
use crate::package::配方包;
use crate::recipe::配方名片;

/// 記錄由 `rime install` 寫入的文件指紋 (SHA-256), 用於防止覆寫用家手工修改或既有的配置文件
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct 安裝指紋表 {
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

impl 安裝指紋表 {
    pub fn 默認路徑(工作區: &Path) -> PathBuf {
        工作區.join("installed.toml")
    }

    /// 嘗試從指定路徑載入指紋表; 若文件不存在則返回空表
    pub fn 從文件載入(路徑: &Path) -> anyhow::Result<Self> {
        if !路徑.is_file() {
            return Ok(Self::default());
        }
        let 原文 = fs::read_to_string(路徑)
            .with_context(|| format!("無法讀取安裝指紋表: {}", 路徑.display()))?;
        toml::from_str(&原文).with_context(|| format!("解析安裝指紋表失敗: {}", 路徑.display()))
    }

    /// 將指紋表寫回指定路徑
    pub fn 保存至文件(&self, 路徑: &Path) -> anyhow::Result<()> {
        if let Some(父目錄) = 路徑.parent() {
            fs::create_dir_all(父目錄)?;
        }
        let 文本 = toml::to_string_pretty(self).context("序列化安裝指紋表失敗")?;
        fs::write(路徑, 文本).with_context(|| format!("無法寫入安裝指紋表: {}", 路徑.display()))?;
        Ok(())
    }

    fn 路徑鍵(目標路徑: &Path) -> String {
        let 規範 = fs::canonicalize(目標路徑).unwrap_or_else(|_| 目標路徑.to_path_buf());
        規範.to_string_lossy().replace('\\', "/")
    }

    pub fn 查詢(&self, 目標路徑: &Path) -> Option<&str> {
        self.files.get(&Self::路徑鍵(目標路徑)).map(String::as_str)
    }

    pub fn 記錄(&mut self, 目標路徑: &Path, 指紋: String) {
        self.files.insert(Self::路徑鍵(目標路徑), 指紋);
    }
}

fn 計算文件指紋(路徑: &Path) -> anyhow::Result<String> {
    let mut 讀取器 = BufReader::new(
        File::open(路徑).with_context(|| format!("無法打開文件以計算指紋: {}", 路徑.display()))?,
    );
    let mut hasher = Sha256::new();
    let mut 緩衝 = [0u8; 8192];
    loop {
        let n = 讀取器.read(&mut 緩衝)?;
        if n == 0 {
            break;
        }
        hasher.update(&緩衝[..n]);
    }
    let 摘要 = hasher.finalize();
    let mut 十六進制 = String::with_capacity(摘要.len() * 2);
    for 字節 in 摘要 {
        use std::fmt::Write as _;
        let _ = write!(&mut 十六進制, "{字節:02x}");
    }
    Ok(十六進制)
}

/// 複製文件時的防呆保護選項
pub struct 寫入保護<'a> {
    pub 指紋表: &'a mut 安裝指紋表,
    pub 強制覆寫: bool,
}

#[derive(Debug, Clone, Default)]
pub struct 安裝統計 {
    pub 更新文件數: usize,
}

impl std::ops::AddAssign for 安裝統計 {
    fn add_assign(&mut self, rhs: Self) {
        self.更新文件數 += rhs.更新文件數;
    }
}

/// 安裝單個目標配方 (將編譯期源碼複製至 SOURCE_DIR, 將運行時資源複製至 STAGING_DIR)
pub fn 安裝配方(
    配方: &配方名片,
    下載場地: &Path,
    源碼場地: &Path,
    整備場地: &Path,
) -> anyhow::Result<安裝統計> {
    按規則安裝配方(配方, 下載場地, 源碼場地, 整備場地, None)
}

/// 按可選自定義安裝規則 (`recipe.toml` `[install]`) 安裝單個目標配方
pub fn 按規則安裝配方(
    配方: &配方名片,
    下載場地: &Path,
    源碼場地: &Path,
    整備場地: &Path,
    規則: Option<&安裝規則>,
) -> anyhow::Result<安裝統計> {
    按規則安全安裝配方(配方, 下載場地, 源碼場地, 整備場地, 規則, None)
}

/// 附帶指紋防呆保護的規則安裝入口 (防止覆蓋未受管或已被用家手工修改的文件)
pub fn 按規則安全安裝配方(
    配方: &配方名片,
    下載場地: &Path,
    源碼場地: &Path,
    整備場地: &Path,
    規則: Option<&安裝規則>,
    保護: Option<&mut 寫入保護<'_>>,
) -> anyhow::Result<安裝統計> {
    log::debug!(
        "安裝配方: {配方}, 下載場地: {}, 源碼場地: {}, 整備場地: {}",
        下載場地.display(),
        源碼場地.display(),
        整備場地.display()
    );

    let 包 = 配方包 {
        配方: 配方.clone(),
        倉庫域名: None,
    };
    let 本地倉庫 = 包.本地路徑(下載場地);
    if !本地倉庫.exists() {
        bail!(
            "找不到配方包本地倉庫: {} (請先執行 rime download 或移除 --no-download)",
            本地倉庫.display()
        );
    }

    // 若本地倉庫爲 Git 倉庫, 確保檢出配方所指定的分支
    檢出倉庫分支(&本地倉庫, 包.倉庫分支())?;

    從目錄安全安裝配方(&本地倉庫, 源碼場地, 整備場地, 規則, 保護)
}

/// 直接從指定本地目錄按默認或自定義規則安裝配方文件 (不改動該目錄的 Git 狀態)
pub fn 從目錄安裝配方(
    倉庫目錄: &Path,
    源碼場地: &Path,
    整備場地: &Path,
    規則: Option<&安裝規則>,
) -> anyhow::Result<安裝統計> {
    從目錄安全安裝配方(倉庫目錄, 源碼場地, 整備場地, 規則, None)
}

/// 附帶指紋防呆保護的本地目錄安裝入口
pub fn 從目錄安全安裝配方(
    倉庫目錄: &Path,
    源碼場地: &Path,
    整備場地: &Path,
    規則: Option<&安裝規則>,
    mut 保護: Option<&mut 寫入保護<'_>>,
) -> anyhow::Result<安裝統計> {
    if !倉庫目錄.is_dir() {
        bail!("找不到本地配方目錄: {}", 倉庫目錄.display());
    }

    log::debug!(
        "從本地目錄安裝配方: {}, 源碼場地: {}, 整備場地: {}",
        倉庫目錄.display(),
        源碼場地.display(),
        整備場地.display()
    );

    if let Some(自定義規則) = 規則 {
        return 按自定義規則複製倉庫(倉庫目錄, 源碼場地, 整備場地, 自定義規則, 保護);
    }

    let mut 統計 = 安裝統計::default();

    for 條目結果 in fs::read_dir(倉庫目錄)
        .with_context(|| format!("無法讀取配方包目錄: {}", 倉庫目錄.display()))?
    {
        let 條目 = 條目結果?;
        let 源路徑 = 條目.path();
        let 文件名 = match 條目.file_name().into_string() {
            Ok(name) => name,
            Err(_) => continue,
        };

        // 忽略隱藏文件與版本控制目錄 (如 .git, .github, .gitignore)
        if 文件名.starts_with('.') {
            continue;
        }

        let 文件類型 = 條目.file_type()?;
        if 文件類型.is_dir() {
            if 是運行時資源目錄(&文件名) {
                let 目標子目錄 = 整備場地.join(&文件名);
                統計 += 遞歸安全複製目錄(&源路徑, &目標子目錄, 保護.as_deref_mut())?;
            }
        } else if 文件類型.is_file() {
            if 是編譯期源文件(&文件名) {
                fs::create_dir_all(源碼場地)?;
                let 目標路徑 = 源碼場地.join(&文件名);
                統計 += 按需安全複製文件(&源路徑, &目標路徑, 保護.as_deref_mut())?;
            } else if 是運行時資源文件(&文件名) {
                fs::create_dir_all(整備場地)?;
                let 目標路徑 = 整備場地.join(&文件名);
                統計 += 按需安全複製文件(&源路徑, &目標路徑, 保護.as_deref_mut())?;
            }
        }
    }

    Ok(統計)
}

fn 按自定義規則複製倉庫(
    本地倉庫: &Path,
    源碼場地: &Path,
    整備場地: &Path,
    規則: &安裝規則,
    mut 保護: Option<&mut 寫入保護<'_>>,
) -> anyhow::Result<安裝統計> {
    let 源碼匹配 = 編譯通配符列表(&規則.source)?;
    let 資源匹配 = 編譯通配符列表(&規則.assets)?;
    let 排除匹配 = 編譯通配符列表(&規則.exclude)?;

    let mut 統計 = 安裝統計::default();
    遍歷並按規則複製(
        本地倉庫,
        本地倉庫,
        源碼場地,
        整備場地,
        &源碼匹配,
        &資源匹配,
        &排除匹配,
        &mut 統計,
        &mut 保護,
    )?;
    Ok(統計)
}

#[allow(clippy::too_many_arguments)]
fn 遍歷並按規則複製(
    根目錄: &Path,
    當前目錄: &Path,
    源碼場地: &Path,
    整備場地: &Path,
    源碼匹配: &[Regex],
    資源匹配: &[Regex],
    排除匹配: &[Regex],
    統計: &mut 安裝統計,
    保護: &mut Option<&mut 寫入保護<'_>>,
) -> anyhow::Result<()> {
    for 條目結果 in
        fs::read_dir(當前目錄).with_context(|| format!("無法讀取目錄: {}", 當前目錄.display()))?
    {
        let 條目 = 條目結果?;
        let 路徑 = 條目.path();
        let 名稱 = match 條目.file_name().into_string() {
            Ok(name) => name,
            Err(_) => continue,
        };
        if 名稱.starts_with('.') {
            continue;
        }
        let 文件類型 = 條目.file_type()?;
        if 文件類型.is_dir() {
            遍歷並按規則複製(
                根目錄,
                &路徑,
                源碼場地,
                整備場地,
                源碼匹配,
                資源匹配,
                排除匹配,
                統計,
                保護,
            )?;
            continue;
        }
        if !文件類型.is_file() {
            continue;
        }
        let 相對路徑 = 路徑.strip_prefix(根目錄)?;
        let 相對文本 = 相對路徑
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/");

        if 相對文本 == "recipe.toml"
            || 相對文本 == "catalog.toml"
            || 相對文本.ends_with(".recipe.toml")
            || 排除匹配.iter().any(|re| re.is_match(&相對文本))
        {
            continue;
        }

        let 屬源碼 = if 源碼匹配.is_empty() {
            !相對文本.contains('/') && 是編譯期源文件(&相對文本)
        } else {
            源碼匹配.iter().any(|re| re.is_match(&相對文本))
        };
        if 屬源碼 {
            let 目標路徑 = 源碼場地.join(相對路徑);
            *統計 += 按需安全複製文件(&路徑, &目標路徑, 保護.as_deref_mut())?;
            continue;
        }

        let 屬資源 = if 資源匹配.is_empty() {
            match 相對文本.split_once('/') {
                Some((頂層目錄, _)) => 是運行時資源目錄(頂層目錄),
                None => 是運行時資源文件(&相對文本),
            }
        } else {
            資源匹配.iter().any(|re| re.is_match(&相對文本))
        };
        if 屬資源 {
            let 目標路徑 = 整備場地.join(相對路徑);
            *統計 += 按需安全複製文件(&路徑, &目標路徑, 保護.as_deref_mut())?;
        }
    }
    Ok(())
}

fn 編譯通配符列表(模式列表: &[String]) -> anyhow::Result<Vec<Regex>> {
    模式列表.iter().map(|p| 通配符轉正則(p)).collect()
}

fn 通配符轉正則(模式: &str) -> anyhow::Result<Regex> {
    let mut 正則文本 = String::from("^");
    let 字符列: Vec<char> = 模式.chars().collect();
    let mut i = 0;
    while i < 字符列.len() {
        if 字符列[i] == '*' {
            if i + 1 < 字符列.len() && 字符列[i + 1] == '*' {
                if i + 2 < 字符列.len() && 字符列[i + 2] == '/' {
                    正則文本.push_str("(?:.*/)?");
                    i += 3;
                } else {
                    正則文本.push_str(".*");
                    i += 2;
                }
            } else {
                正則文本.push_str("[^/]*");
                i += 1;
            }
        } else if 字符列[i] == '?' {
            正則文本.push_str("[^/]");
            i += 1;
        } else {
            正則文本.push_str(&regex::escape(&字符列[i].to_string()));
            i += 1;
        }
    }
    正則文本.push('$');
    Regex::new(&正則文本).with_context(|| format!("無效的文件匹配模式: {}", 模式))
}

fn 構造同目錄臨時路徑(目標路徑: &Path) -> PathBuf {
    let 文件名 = 目標路徑
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_else(|| "file".into());
    let 臨時名 = format!(".rime-tmp-{}-{}", std::process::id(), 文件名);
    match 目標路徑.parent() {
        Some(父目錄) if !父目錄.as_os_str().is_empty() => 父目錄.join(臨時名),
        _ => PathBuf::from(臨時名),
    }
}

/// 優先以寫時複製 (reflink / CoW) 複製文件以節省磁盤空間,
/// 在不支持 reflink 的文件系統或跨分區場景下自動回退爲標準複製.
/// 覆寫既有文件時先寫入同目錄臨時文件再替換, 兼容 macOS APFS `clonefile` 並避免半寫損壞.
fn 寫時複製文件(源路徑: &Path, 目標路徑: &Path) -> anyhow::Result<()> {
    if 目標路徑.exists() {
        let 臨時路徑 = 構造同目錄臨時路徑(目標路徑);
        let _ = fs::remove_file(&臨時路徑);
        let 結果 = reflink_copy::reflink_or_copy(源路徑, &臨時路徑)
            .and_then(|_| fs::rename(&臨時路徑, 目標路徑));
        if let Err(e) = 結果 {
            let _ = fs::remove_file(&臨時路徑);
            return Err(e).with_context(|| {
                format!(
                    "複製文件失敗: {} -> {}",
                    源路徑.display(),
                    目標路徑.display()
                )
            });
        }
        return Ok(());
    }

    reflink_copy::reflink_or_copy(源路徑, 目標路徑).with_context(|| {
        format!(
            "複製文件失敗: {} -> {}",
            源路徑.display(),
            目標路徑.display()
        )
    })?;
    Ok(())
}

pub(crate) fn 按需複製文件(
    源路徑: &Path, 目標路徑: &Path
) -> anyhow::Result<安裝統計> {
    按需安全複製文件(源路徑, 目標路徑, None)
}

fn 按需安全複製文件(
    源路徑: &Path,
    目標路徑: &Path,
    保護: Option<&mut 寫入保護<'_>>,
) -> anyhow::Result<安裝統計> {
    if !目標路徑.exists() {
        if let Some(父目錄) = 目標路徑.parent() {
            fs::create_dir_all(父目錄)?;
        }
        log::info!("新增文件: {} -> {}", 源路徑.display(), 目標路徑.display());
        寫時複製文件(源路徑, 目標路徑)?;
        if let Some(護) = 保護 {
            護.指紋表.記錄(目標路徑, 計算文件指紋(目標路徑)?);
        }
        Ok(安裝統計 { 更新文件數: 1 })
    } else if !文件內容相同(源路徑, 目標路徑)? {
        if let Some(護) = 保護 {
            if !護.強制覆寫 {
                let 現有指紋 = 計算文件指紋(目標路徑)?;
                let 記錄指紋 = 護.指紋表.查詢(目標路徑);
                if 記錄指紋 != Some(現有指紋.as_str()) {
                    let 原因 = if 記錄指紋.is_some() {
                        "該文件在安裝後被手工修改過"
                    } else {
                        "該文件已存在且並非由 rime 安裝"
                    };
                    bail!(
                        "拒絕覆寫既有文件: {} ({}; 若確認要覆寫, 請附帶 --force 參數)",
                        目標路徑.display(),
                        原因
                    );
                }
            }
            log::info!(
                "覆寫既存文件: {} -> {}",
                源路徑.display(),
                目標路徑.display()
            );
            寫時複製文件(源路徑, 目標路徑)?;
            護.指紋表.記錄(目標路徑, 計算文件指紋(目標路徑)?);
            return Ok(安裝統計 { 更新文件數: 1 });
        }
        log::info!(
            "覆寫既存文件: {} -> {}",
            源路徑.display(),
            目標路徑.display()
        );
        寫時複製文件(源路徑, 目標路徑)?;
        Ok(安裝統計 { 更新文件數: 1 })
    } else {
        log::debug!("跳過未變動文件: {}", 目標路徑.display());
        if let Some(護) = 保護 {
            if 護.指紋表.查詢(目標路徑).is_none() {
                護.指紋表.記錄(目標路徑, 計算文件指紋(目標路徑)?);
            }
        }
        Ok(安裝統計::default())
    }
}

// 對比 `源路徑` 與 `目標路徑` 指向的文件是否大小一致且逐字節比對一致.
fn 文件內容相同(源路徑: &Path, 目標路徑: &Path) -> anyhow::Result<bool> {
    let 源文件元數據 = fs::metadata(源路徑)?;
    let 目標文件元數據 = match fs::metadata(目標路徑) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };

    // 快速比對: 文件大小不同可知文件內容不同
    if 源文件元數據.len() != 目標文件元數據.len() {
        return Ok(false);
    }

    // 已驗證文件長度相同, 每 8K 字節逐截比對內容
    let mut 讀源文件 = BufReader::new(File::open(源路徑)?);
    let mut 讀目標文件 = BufReader::new(File::open(目標路徑)?);
    let mut 源緩衝 = [0u8; 8192];
    let mut 目標緩衝 = [0u8; 8192];
    loop {
        let 讀出字節數 = 讀源文件.read(&mut 源緩衝)?;
        if 讀出字節數 == 0 {
            return Ok(true);
        }
        讀目標文件.read_exact(&mut 目標緩衝[..讀出字節數])?;
        if 源緩衝[..讀出字節數] != 目標緩衝[..讀出字節數] {
            return Ok(false);
        }
    }
}

fn 是編譯期源文件(文件名: &str) -> bool {
    if 文件名.ends_with(".yaml") {
        // 仿照 rime/plum: 排除 *.custom.yaml 與 *.recipe.yaml
        return !文件名.ends_with(".custom.yaml") && !文件名.ends_with(".recipe.yaml");
    }
    if 文件名.ends_with(".txt") {
        let 大寫名 = 文件名.to_ascii_uppercase();
        let 是說明文檔 = 大寫名.starts_with("README")
            || 大寫名.starts_with("LICENSE")
            || 大寫名.starts_with("COPYING")
            || 大寫名.starts_with("AUTHORS")
            || 大寫名.starts_with("CHANGELOG")
            || 文件名.eq_ignore_ascii_case("CMakeLists.txt");
        return !是說明文檔;
    }
    false
}

fn 是運行時資源文件(文件名: &str) -> bool {
    文件名.ends_with(".gram") || 文件名 == "rime.lua"
}

fn 是運行時資源目錄(目錄名: &str) -> bool {
    目錄名 == "opencc" || 目錄名 == "lua"
}

fn 遞歸安全複製目錄(
    源目錄: &Path,
    目標目錄: &Path,
    mut 保護: Option<&mut 寫入保護<'_>>,
) -> anyhow::Result<安裝統計> {
    fs::create_dir_all(目標目錄)?;
    let mut 統計 = 安裝統計::default();
    for 條目結果 in fs::read_dir(源目錄)? {
        let 條目 = 條目結果?;
        let 源路徑 = 條目.path();
        let 目標路徑 = 目標目錄.join(條目.file_name());
        let 文件類型 = 條目.file_type()?;
        if 文件類型.is_dir() {
            統計 += 遞歸安全複製目錄(&源路徑, &目標路徑, 保護.as_deref_mut())?;
        } else if 文件類型.is_file() {
            統計 += 按需安全複製文件(&源路徑, &目標路徑, 保護.as_deref_mut())?;
        }
    }
    Ok(統計)
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::assert_ok;

    #[test]
    fn 測試安裝配方_源碼與運行時資源分流() {
        let 臨時場地 = tempfile::tempdir().unwrap();
        let 下載場地 = 臨時場地.path().join("pkg");
        let 源碼場地 = 臨時場地.path().join("src");
        let 整備場地 = 臨時場地.path().join("stage");

        let 倉庫目錄 = 下載場地.join("rime").join("rime-luna-pinyin");
        fs::create_dir_all(倉庫目錄.join("opencc")).unwrap();
        fs::create_dir_all(倉庫目錄.join("lua")).unwrap();
        fs::create_dir_all(倉庫目錄.join(".git")).unwrap();

        // 編譯期源文件
        fs::write(
            倉庫目錄.join("luna_pinyin.schema.yaml"),
            "schema:\n  schema_id: luna_pinyin\n",
        )
        .unwrap();
        fs::write(
            倉庫目錄.join("luna_pinyin.dict.yaml"),
            "---\nname: luna_pinyin\n...\n",
        )
        .unwrap();
        fs::write(倉庫目錄.join("essay.txt"), "測試\tce shi\t100\n").unwrap();

        // 應被忽略的文件
        fs::write(倉庫目錄.join("luna_pinyin.custom.yaml"), "patch: {}\n").unwrap();
        fs::write(倉庫目錄.join("luna_pinyin.recipe.yaml"), "recipe: {}\n").unwrap();
        fs::write(倉庫目錄.join("README.md"), "# readme\n").unwrap();
        fs::write(倉庫目錄.join("LICENSE.txt"), "MIT\n").unwrap();
        fs::write(倉庫目錄.join(".git/config"), "").unwrap();

        // 運行時資源文件
        fs::write(倉庫目錄.join("zh-hant-t-essay-bgw.gram"), b"GRAM").unwrap();
        fs::write(倉庫目錄.join("rime.lua"), "-- lua entry\n").unwrap();
        fs::write(倉庫目錄.join("opencc/t2s.json"), "{}").unwrap();
        fs::write(倉庫目錄.join("lua/filter.lua"), "return {}").unwrap();

        let 配方: 配方名片 = assert_ok!("rime/rime-luna-pinyin".parse());
        assert_ok!(安裝配方(&配方, &下載場地, &源碼場地, &整備場地));

        // 驗證 SOURCE_DIR (src/)
        assert!(源碼場地.join("luna_pinyin.schema.yaml").exists());
        assert!(源碼場地.join("luna_pinyin.dict.yaml").exists());
        assert!(源碼場地.join("essay.txt").exists());
        assert!(!源碼場地.join("luna_pinyin.custom.yaml").exists());
        assert!(!源碼場地.join("luna_pinyin.recipe.yaml").exists());
        assert!(!源碼場地.join("README.md").exists());
        assert!(!源碼場地.join("LICENSE.txt").exists());
        assert!(!源碼場地.join("zh-hant-t-essay-bgw.gram").exists());

        // 驗證 STAGING_DIR (stage/)
        assert!(整備場地.join("zh-hant-t-essay-bgw.gram").exists());
        assert!(整備場地.join("rime.lua").exists());
        assert!(整備場地.join("opencc/t2s.json").exists());
        assert!(整備場地.join("lua/filter.lua").exists());
        assert!(!整備場地.join("luna_pinyin.schema.yaml").exists());
    }

    #[test]
    fn 測試安裝配方_多分支切換() {
        let 臨時場地 = tempfile::tempdir().unwrap();
        let 下載場地 = 臨時場地.path().join("pkg");
        let 源碼場地 = 臨時場地.path().join("src");
        let 整備場地 = 臨時場地.path().join("stage");

        let 倉庫目錄 = 下載場地.join("lotem").join("rime-octagram-data");
        fs::create_dir_all(&倉庫目錄).unwrap();
        let repo = git2::Repository::init(&倉庫目錄).unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();

        // 在 master 分支提交 grammar.yaml
        fs::write(
            倉庫目錄.join("grammar.yaml"),
            "grammar:\n  language: zh-hant-t-essay-bgw\n",
        )
        .unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("grammar.yaml")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let master_commit_id = repo
            .commit(
                Some("refs/heads/master"),
                &sig,
                &sig,
                "init master",
                &tree,
                &[],
            )
            .unwrap();
        let master_commit = repo.find_commit(master_commit_id).unwrap();

        // 在 hant 分支提交 zh-hant-t-essay-bgw.gram
        repo.branch("hant", &master_commit, false).unwrap();
        repo.set_head("refs/heads/hant").unwrap();
        fs::remove_file(倉庫目錄.join("grammar.yaml")).unwrap();
        fs::write(倉庫目錄.join("zh-hant-t-essay-bgw.gram"), b"GRAM_DATA").unwrap();
        let mut index = repo.index().unwrap();
        index.remove_path(Path::new("grammar.yaml")).unwrap();
        index
            .add_path(Path::new("zh-hant-t-essay-bgw.gram"))
            .unwrap();
        index.write().unwrap();
        let hant_tree_id = index.write_tree().unwrap();
        let hant_tree = repo.find_tree(hant_tree_id).unwrap();
        repo.commit(
            Some("refs/heads/hant"),
            &sig,
            &sig,
            "add gram on hant",
            &hant_tree,
            &[&master_commit],
        )
        .unwrap();

        // 1. 安裝默認分支 (master) 配置配方
        let 配置配方: 配方名片 = assert_ok!("lotem/rime-octagram-data".parse());
        assert_ok!(安裝配方(&配置配方, &下載場地, &源碼場地, &整備場地));
        assert!(源碼場地.join("grammar.yaml").exists());

        // 2. 安裝 @hant 分支模型數據配方
        let 模型配方: 配方名片 = assert_ok!("lotem/rime-octagram-data@hant".parse());
        assert_ok!(安裝配方(&模型配方, &下載場地, &源碼場地, &整備場地));
        assert!(整備場地.join("zh-hant-t-essay-bgw.gram").exists());
    }

    #[test]
    fn 測試安裝指紋防呆_保護手改與未受管文件並允許強制覆寫() {
        use claims::assert_err;

        let tmp = tempfile::tempdir().unwrap();
        let 倉庫 = tmp.path().join("pkg");
        let 目標 = tmp.path().join("frontend");
        let 指紋路徑 = 安裝指紋表::默認路徑(tmp.path());
        fs::create_dir_all(&倉庫).unwrap();
        fs::create_dir_all(&目標).unwrap();

        // 1. 預置一個並非由 rime 安裝的既有文件, 默認拒絕靜默覆蓋
        fs::write(倉庫.join("luna_pinyin.schema.yaml"), "version: v1\n").unwrap();
        fs::write(目標.join("luna_pinyin.schema.yaml"), "user_handwritten\n").unwrap();

        let mut 指紋表 = assert_ok!(安裝指紋表::從文件載入(&指紋路徑));
        {
            let mut 保護 = 寫入保護 {
                指紋表: &mut 指紋表,
                強制覆寫: false,
            };
            let err = assert_err!(從目錄安全安裝配方(
                &倉庫,
                &目標,
                &目標,
                None,
                Some(&mut 保護),
            ));
            assert!(err.to_string().contains("--force"));
        }
        assert_eq!(
            fs::read_to_string(目標.join("luna_pinyin.schema.yaml")).unwrap(),
            "user_handwritten\n"
        );

        // 2. 帶 --force 強制覆寫後, 納入指紋管理並持久化
        {
            let mut 保護 = 寫入保護 {
                指紋表: &mut 指紋表,
                強制覆寫: true,
            };
            assert_ok!(從目錄安全安裝配方(
                &倉庫,
                &目標,
                &目標,
                None,
                Some(&mut 保護)
            ));
        }
        assert_ok!(指紋表.保存至文件(&指紋路徑));
        assert_eq!(
            fs::read_to_string(目標.join("luna_pinyin.schema.yaml")).unwrap(),
            "version: v1\n"
        );

        // 3. 上游更新爲 v2, 因目標文件未經手工改動, 無需 --force 即可平滑升級
        fs::write(倉庫.join("luna_pinyin.schema.yaml"), "version: v2\n").unwrap();
        let mut 指紋表 = assert_ok!(安裝指紋表::從文件載入(&指紋路徑));
        {
            let mut 保護 = 寫入保護 {
                指紋表: &mut 指紋表,
                強制覆寫: false,
            };
            assert_ok!(從目錄安全安裝配方(
                &倉庫,
                &目標,
                &目標,
                None,
                Some(&mut 保護)
            ));
        }
        assert_eq!(
            fs::read_to_string(目標.join("luna_pinyin.schema.yaml")).unwrap(),
            "version: v2\n"
        );

        // 4. 用家手工修改該文件後, 上游再更新爲 v3 時觸發防呆拒絕覆寫
        fs::write(目標.join("luna_pinyin.schema.yaml"), "user_edited_v2\n").unwrap();
        fs::write(倉庫.join("luna_pinyin.schema.yaml"), "version: v3\n").unwrap();
        {
            let mut 保護 = 寫入保護 {
                指紋表: &mut 指紋表,
                強制覆寫: false,
            };
            let err = assert_err!(從目錄安全安裝配方(
                &倉庫,
                &目標,
                &目標,
                None,
                Some(&mut 保護),
            ));
            assert!(err.to_string().contains("被手工修改過"));
        }
        assert_eq!(
            fs::read_to_string(目標.join("luna_pinyin.schema.yaml")).unwrap(),
            "user_edited_v2\n"
        );
    }

    #[test]
    fn 測試寫時複製文件_新建與寫入隔離與覆寫() {
        let tmp = tempfile::tempdir().unwrap();
        let 源 = tmp.path().join("src.gram");
        let 目標 = tmp.path().join("dst.gram");
        fs::write(&源, b"initial-gram-payload").unwrap();

        // 1. 首次複製 (支持 CoW 的文件系統上走 reflink, 否則回退標準複製)
        let 統計1 = assert_ok!(按需複製文件(&源, &目標));
        assert_eq!(統計1.更新文件數, 1);
        assert_eq!(fs::read(&目標).unwrap(), b"initial-gram-payload");

        // 2. 修改目標文件不得污染源文件 (驗證寫時複製隔離)
        fs::write(&目標, b"edited-target-payload").unwrap();
        assert_eq!(fs::read(&源).unwrap(), b"initial-gram-payload");

        // 3. 覆寫既有不同內容的目標文件應成功
        let 統計2 = assert_ok!(按需複製文件(&源, &目標));
        assert_eq!(統計2.更新文件數, 1);
        assert_eq!(fs::read(&目標).unwrap(), b"initial-gram-payload");
    }
}
