use anyhow::{anyhow, bail, Context};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::analyze::{
    依賴確認回調, 依賴確認決定, 名錄資產索引, 待確認依賴請求, 按緩存與已提供資產分析目錄依賴,
    掃描目錄資產, 格式化未決依賴摘要, 資產標識,
};
use crate::download::{下載參數, 下載配方包, 檢出倉庫分支};
use crate::install::{
    安裝指紋表, 安裝統計, 寫入保護, 從目錄安全安裝配方, 按規則安全安裝配方
};
use crate::manifest::{
    安裝規則, 展開佔位符, 工作區配置, 是本地路徑引用, 處方步驟, 補丁定義, 跳過盤符前綴偏移,
    配方名錄, 配方引用, 配方說明, 配方調用,
};
use crate::package::配方包;
use crate::recipe::配方名片;
#[cfg(feature = "librime")]
use crate::rime_levers::{
    加入輸入方案列表, 在目標目錄選擇輸入方案, 設置引擎共享與構建參數, 配置補丁,
};
use crate::{展開家目錄, 工作場地};

/// 執行用家處方時的選項
#[derive(Clone, Default)]
pub struct 處方執行選項 {
    pub 不下載: bool,
    pub 白跑: bool,
    pub 下載參數: 下載參數,
    /// 若設爲某目錄 (如 `rime install` / `download` 的當前工作目錄),
    /// 則自動疊加該目錄的 `catalog.toml`, 並在解析 `:<name>` 時優先查找 `<name>.recipe.toml`
    pub 本地配方目錄: Option<PathBuf>,
    /// 當未知配方包 (無 `recipe.toml` 且不在名錄中) 存在歧義, 猜測或未找到的依賴時調用;
    /// 爲 `None` (非交互/腳本模式) 時默認報錯中止
    pub 依賴確認回調: Option<Arc<dyn 依賴確認回調>>,
    /// 非交互模式下若遇未決依賴是否忽略並繼續 (默認 false, 即嚴格報錯防呆)
    pub 忽略未決依賴: bool,
    /// 是否允許覆寫目標目錄中未受管或已被用家手工修改的文件 (對應 `--force`)
    pub 強制覆寫: bool,
}

impl 處方執行選項 {
    pub fn 附帶依賴確認回調(mut self, 回調: Arc<dyn 依賴確認回調>) -> Self {
        self.依賴確認回調 = Some(回調);
        self
    }
}

impl fmt::Debug for 處方執行選項 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("處方執行選項")
            .field("不下載", &self.不下載)
            .field("白跑", &self.白跑)
            .field("下載參數", &self.下載參數)
            .field("本地配方目錄", &self.本地配方目錄)
            .field("依賴確認回調", &self.依賴確認回調.is_some())
            .field("忽略未決依賴", &self.忽略未決依賴)
            .field("強制覆寫", &self.強制覆寫)
            .finish()
    }
}

/// 單個待安裝配方包的來源 (工作區緩存中的遠端配方名片, 或本地文件系統目錄)
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum 安裝源 {
    配方名片(配方名片),
    本地目錄(PathBuf),
}

impl fmt::Display for 安裝源 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::配方名片(名片) => write!(f, "{名片}"),
            Self::本地目錄(路徑) => write!(f, "{}", 路徑.display()),
        }
    }
}

/// 展開依賴與佔位符後的扁平有序執行計劃動作
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum 計劃動作 {
    安裝配方 {
        來源: 安裝源,
        安裝規則: Option<安裝規則>,
    },
    加入方案(Vec<String>),
    配置補丁(補丁定義),
    選擇方案(String),
}

impl fmt::Display for 計劃動作 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::安裝配方 { 來源, .. } => write!(f, "install {來源}"),
            Self::加入方案(衆方案) => write!(f, "add {}", 衆方案.join(" ")),
            Self::配置補丁(補丁) => {
                write!(f, "patch {} {} {}", 補丁.config, 補丁.key, 補丁.value)
            }
            Self::選擇方案(方案) => write!(f, "select {方案}"),
        }
    }
}

/// 執行處方後的彙總結果
#[derive(Debug, Clone, Default)]
pub struct 處方執行結果 {
    pub 計劃: Vec<計劃動作>,
    pub 安裝統計: 安裝統計,
    pub 已安裝配方數: usize,
    pub 已執行補丁數: usize,
}

/// 加載內置默認名錄, 並依序疊加工作區配置 (`config.toml`) 與當前本地目錄 (若有) 的 `catalog.toml`
pub fn 載入工作區名錄(
    配置: &工作區配置,
    工作區路徑: Option<&Path>,
    下載場地: &Path,
    選項: &處方執行選項,
) -> anyhow::Result<配方名錄> {
    let mut 名錄 = 配方名錄::內置默認();

    let mut 已同步倉庫 = HashSet::new();
    let mut 已訪問名錄 = HashSet::new();
    for 來源 in &配置.catalogs {
        if let Some(附加名錄) = 載入單條配方名錄(
            來源,
            工作區路徑,
            &名錄,
            下載場地,
            選項,
            &mut 已同步倉庫,
            &mut 已訪問名錄,
        )? {
            名錄.合併(附加名錄);
        }
    }

    if let Some(ref 本地目錄) = 選項.本地配方目錄 {
        let 本地名錄文件 = 本地目錄.join("catalog.toml");
        if 本地名錄文件.is_file() {
            let 附加名錄 = 從文件載入並展開名錄(
                &本地名錄文件,
                &名錄,
                下載場地,
                選項,
                &mut 已同步倉庫,
                &mut 已訪問名錄,
            )?;
            log::info!("載入當前目錄配方名錄: {}", 本地名錄文件.display());
            名錄.合併(附加名錄);
        }
    }

    Ok(名錄)
}

/// 拆分名錄來源字符串: 支持 `<倉庫或目錄>:<相對路徑.toml>` (如 `rime/plum:community.toml`,
/// `rime/plum@dev:catalogs/community.toml`, `../plum:community.toml`);
/// 須顯式以 `.toml` 結尾以區別於倉庫子配方引用 (如 `rime/plum:extra`);
/// 未帶冒號時返回 `(原來源, None)` 以走默認 `catalog.toml` 或本地單文件解析.
fn 拆分名錄來源(原始: &str) -> anyhow::Result<(&str, Option<PathBuf>)> {
    let 文本 = 原始.trim();
    if 文本.is_empty() {
        bail!("配方名錄來源不能爲空");
    }
    let 起始偏移 = 跳過盤符前綴偏移(文本);
    let Some(相對位置) = 文本[起始偏移..].find(':') else {
        return Ok((文本, None));
    };
    let 冒號位置 = 起始偏移 + 相對位置;
    let 倉庫 = 文本[..冒號位置].trim();
    let 文件段 = 文本[冒號位置 + 1..].trim();
    if 倉庫.is_empty() {
        bail!(
            "無效的名錄引用 [{}]: 冒號前缺少名錄倉庫或目錄路徑 (例如 rime/plum:community.toml)",
            原始
        );
    }
    if 文件段.is_empty() {
        bail!(
            "無效的名錄引用 [{}]: 冒號後缺少名錄文件名 (例如 rime/plum:community.toml)",
            原始
        );
    }
    if !文件段.ends_with(".toml") {
        bail!(
            "無效的名錄引用 [{}]: 倉庫內命名名錄須以 `.toml` 結尾 (例如 {}:{}.toml)",
            原始,
            倉庫,
            文件段
        );
    }
    if 文件段.contains(':') || 文件段.contains('\\') {
        bail!("無效的名錄文件名 [{}]: 不得包含反斜槓或額外冒號", 原始);
    }
    if 文件段.starts_with('/') || 文件段.ends_with('/') {
        bail!(
            "無效的名錄文件名 [{}]: 必須使用倉庫內相對路徑 (不得以 `/` 開頭或結尾)",
            原始
        );
    }
    let mut 路徑 = PathBuf::new();
    for 段 in 文件段.split('/') {
        if 段.is_empty() || 段 == "." || 段 == ".." {
            bail!(
                "無效的名錄文件名 [{}]: 不得包含空路徑段, `.` 或父目錄引用 `..`",
                原始
            );
        }
        路徑.push(段);
    }
    Ok((倉庫, Some(路徑)))
}

fn 從文件載入並展開名錄(
    名錄路徑: &Path,
    當前名錄: &配方名錄,
    下載場地: &Path,
    選項: &處方執行選項,
    已同步倉庫: &mut HashSet<(String, String)>,
    已訪問名錄: &mut HashSet<PathBuf>,
) -> anyhow::Result<配方名錄> {
    let 正規路徑 = std::fs::canonicalize(名錄路徑).unwrap_or_else(|_| 名錄路徑.to_path_buf());
    if !已訪問名錄.insert(正規路徑) {
        log::debug!("跳過已載入的配方名錄 (去重/防循環): {}", 名錄路徑.display());
        return Ok(配方名錄::default());
    }

    let 自身名錄 = 配方名錄::從文件讀取(名錄路徑)?;
    if 自身名錄.includes.is_empty() {
        return Ok(自身名錄);
    }

    let mut 結果 = 配方名錄::default();
    let 基準目錄 = 名錄路徑.parent();
    for 子來源 in &自身名錄.includes {
        if let Some(子名錄) = 載入單條配方名錄(
            子來源,
            基準目錄,
            當前名錄,
            下載場地,
            選項,
            已同步倉庫,
            已訪問名錄,
        )? {
            結果.合併(子名錄);
        }
    }
    // 當前名錄自身條目覆蓋 includes 中同名條目
    結果.合併(自身名錄);
    Ok(結果)
}

fn 載入單條配方名錄(
    來源: &str,
    基準目錄: Option<&Path>,
    當前名錄: &配方名錄,
    下載場地: &Path,
    選項: &處方執行選項,
    已同步倉庫: &mut HashSet<(String, String)>,
    已訪問名錄: &mut HashSet<PathBuf>,
) -> anyhow::Result<Option<配方名錄>> {
    let (目標來源, 倉庫內名錄文件) = 拆分名錄來源(來源)?;
    let 目標名錄相對路徑 = 倉庫內名錄文件
        .as_deref()
        .unwrap_or_else(|| Path::new("catalog.toml"));

    let 展開路徑 = 展開家目錄(Path::new(目標來源));
    let 本地候選 = match 基準目錄 {
        Some(基準) if 展開路徑.is_relative() => 基準.join(&展開路徑),
        _ => 展開路徑,
    };
    if 倉庫內名錄文件.is_none() && (目標來源.ends_with(".toml") || 本地候選.is_file())
    {
        let 附加名錄 = 從文件載入並展開名錄(
            &本地候選,
            當前名錄,
            下載場地,
            選項,
            已同步倉庫,
            已訪問名錄,
        )?;
        log::debug!("載入本地配方名錄: {}", 本地候選.display());
        return Ok(Some(附加名錄));
    }
    if 是本地路徑引用(目標來源) || 本地候選.is_dir() {
        let 名錄路徑 = 本地候選.join(目標名錄相對路徑);
        let 附加名錄 = 從文件載入並展開名錄(
            &名錄路徑,
            當前名錄,
            下載場地,
            選項,
            已同步倉庫,
            已訪問名錄,
        )
        .with_context(|| {
            format!(
                "本地目錄 {} 缺少有效的 {}",
                本地候選.display(),
                目標名錄相對路徑.display()
            )
        })?;
        log::debug!("載入本地目錄中的配方名錄: {}", 名錄路徑.display());
        return Ok(Some(附加名錄));
    }

    let 名片 = match 解析倉庫來源(當前名錄, 目標來源, 基準目錄)? {
        安裝源::配方名片(名片) => 名片,
        安裝源::本地目錄(目錄路徑) => {
            let 名錄文件 = 目錄路徑.join(目標名錄相對路徑);
            let 附加名錄 = 從文件載入並展開名錄(
                &名錄文件,
                當前名錄,
                下載場地,
                選項,
                已同步倉庫,
                已訪問名錄,
            )
            .with_context(|| {
                format!(
                    "本地目錄 {} 缺少有效的 {}",
                    目錄路徑.display(),
                    目標名錄相對路徑.display()
                )
            })?;
            log::debug!("載入本地目錄中的配方名錄: {}", 名錄文件.display());
            return Ok(Some(附加名錄));
        }
    };
    let 倉庫紐 = (名片.方家.clone(), 名片.名字.clone());
    if !選項.不下載 && !選項.白跑 && !已同步倉庫.contains(&倉庫紐) {
        下載配方包(std::slice::from_ref(&名片), 下載場地, &選項.下載參數)?;
        已同步倉庫.insert(倉庫紐);
    }
    let 包 = 配方包 {
        配方: 名片.clone(),
        倉庫域名: 選項.下載參數.倉庫域名(),
    };
    let 本地倉庫 = 包.本地路徑(下載場地);
    if !本地倉庫.exists() {
        if 選項.白跑 {
            log::warn!(
                "白跑模式下名錄倉庫尚未緩存, 暫時跳過: {} ({})",
                名片,
                本地倉庫.display()
            );
            return Ok(None);
        }
        bail!(
            "找不到配方名錄倉庫: {} (請先下載或移除 --no-download)",
            本地倉庫.display()
        );
    }
    if !選項.白跑 {
        檢出倉庫分支(&本地倉庫, 包.倉庫分支())?;
    }
    let 名錄路徑 = 本地倉庫.join(目標名錄相對路徑);
    let 附加名錄 =
        從文件載入並展開名錄(&名錄路徑, 當前名錄, 下載場地, 選項, 已同步倉庫, 已訪問名錄)
            .with_context(|| {
                format!(
                    "名錄倉庫 {} 缺少有效的 {}",
                    名片,
                    目標名錄相對路徑.display()
                )
            })?;
    log::debug!("載入倉庫配方名錄: {}", 名錄路徑.display());
    Ok(Some(附加名錄))
}

/// 依據配方名錄與本地/遠端 `recipe.toml`, `<name>.recipe.toml` 或 `catalog.toml`,
/// 將有序 `steps` 展開爲扁平可執行的 `計劃動作` 列表 (依賴先於自身, 跨配方統一去重,
/// 配方內 `catalogs` 與同倉 `catalog.toml` 採用嚴格詞法作用域, 絕不外洩至調用方)
pub fn 展開處方計劃(
    步驟列表: &[處方步驟],
    名錄: &配方名錄,
    基準目錄: Option<&Path>,
    下載場地: &Path,
    選項: &處方執行選項,
) -> anyhow::Result<Vec<計劃動作>> {
    let 有效基準 = 基準目錄.or(選項.本地配方目錄.as_deref());
    let mut 初始已提供資產 = BTreeSet::new();
    for 步驟 in 步驟列表 {
        let 引用文本 = match 步驟 {
            處方步驟::簡寫配方(s) => Some(s.as_str()),
            處方步驟::調用配方(調用) => Some(調用.recipe.as_str()),
            _ => None,
        };
        let Some(原始引用) = 引用文本 else {
            continue;
        };
        if let Ok(配方引用::名稱或倉庫(目標)) = 配方引用::解析(原始引用) {
            if 是本地路徑引用(&目標) {
                let 目錄 = 規範化本地路徑(&目標, 有效基準);
                if let Ok(掃描) = 掃描目錄資產(&目錄) {
                    初始已提供資產.extend(掃描.自有資產);
                }
            } else {
                let 基名 = 目標.split_once('@').map_or(目標.as_str(), |(前, _)| 前);
                初始已提供資產.extend(名錄資產索引::配方提供資產(名錄, 基名));
            }
        } else if let Ok(配方引用::名錄配方(名稱)) = 配方引用::解析(原始引用) {
            初始已提供資產.extend(名錄資產索引::配方提供資產(名錄, &名稱));
        }
    }

    let mut 展開器 = 計劃展開器 {
        下載場地,
        選項,
        已同步倉庫: HashSet::new(),
        已計劃安裝包: HashSet::new(),
        已提供資產: 初始已提供資產,
        正在展開棧: Vec::new(),
        計劃: Vec::new(),
    };
    let 初始所屬倉庫 = 選項.本地配方目錄.as_deref().map(|p| {
        let 規範 = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        倉庫上下文 {
            來源: 安裝源::本地目錄(規範.clone()),
            路徑: 規範,
        }
    });
    for 步驟 in 步驟列表 {
        展開器.展開步驟(步驟, 名錄, 初始所屬倉庫.as_ref(), 有效基準)?;
    }
    Ok(展開器.計劃)
}

/// 展開並執行一組配方步驟 (全程進程內調用, 不啓動外部子進程)
pub fn 執行配方計劃(
    步驟列表: &[處方步驟],
    配置: &工作區配置,
    場地: &工作場地,
    選項: &處方執行選項,
) -> anyhow::Result<處方執行結果> {
    let 名錄 = 載入工作區名錄(配置, Some(&場地.工作區), &場地.下載場地, 選項)?;
    按名錄執行配方計劃(步驟列表, &名錄, 場地, 選項)
}

/// 使用已載入的配方名錄展開並執行一組配方步驟 (避免交互選單場景重複載入名錄)
pub fn 按名錄執行配方計劃(
    步驟列表: &[處方步驟],
    名錄: &配方名錄,
    場地: &工作場地,
    選項: &處方執行選項,
) -> anyhow::Result<處方執行結果> {
    let 計劃 = 展開處方計劃(
        步驟列表,
        名錄,
        選項.本地配方目錄.as_deref(),
        &場地.下載場地,
        選項,
    )?;

    if 選項.白跑 {
        return Ok(處方執行結果 {
            計劃,
            ..Default::default()
        });
    }

    let mut 結果 = 處方執行結果 {
        計劃: 計劃.clone(),
        ..Default::default()
    };

    let 指紋路徑 = 安裝指紋表::默認路徑(&場地.工作區);
    let mut 指紋表 = 安裝指紋表::從文件載入(&指紋路徑)?;
    let 初始指紋數 = 指紋表.files.len();
    let mut 指紋已變動 = false;

    let 執行結果: anyhow::Result<()> = (|| {
        for 動作 in &計劃 {
            match 動作 {
                計劃動作::安裝配方 {
                    來源, 安裝規則
                } => {
                    let mut 保護 = 寫入保護 {
                        指紋表: &mut 指紋表,
                        強制覆寫: 選項.強制覆寫,
                    };
                    let 統計 = match 來源 {
                        安裝源::配方名片(名片) => 按規則安全安裝配方(
                            名片,
                            &場地.下載場地,
                            &場地.源碼場地,
                            &場地.整備場地,
                            安裝規則.as_ref(),
                            Some(&mut 保護),
                        )?,
                        安裝源::本地目錄(目錄路徑) => 從目錄安全安裝配方(
                            目錄路徑,
                            &場地.源碼場地,
                            &場地.整備場地,
                            安裝規則.as_ref(),
                            Some(&mut 保護),
                        )?,
                    };
                    if 統計.更新文件數 > 0 {
                        指紋已變動 = true;
                    }
                    結果.安裝統計 += 統計;
                    結果.已安裝配方數 += 1;
                }
                計劃動作::加入方案(衆方案) => {
                    #[cfg(feature = "librime")]
                    {
                        設置引擎共享與構建參數(
                            場地.有效共享場地(),
                            &場地.源碼場地,
                            &場地.整備場地,
                        )?;
                        加入輸入方案列表(衆方案)?;
                    }
                    #[cfg(not(feature = "librime"))]
                    {
                        let _ = 衆方案;
                        bail!("當前構建未啓用 librime 特性, 無法執行加入方案步驟");
                    }
                }
                計劃動作::配置補丁(補丁) => {
                    #[cfg(feature = "librime")]
                    {
                        設置引擎共享與構建參數(
                            場地.有效共享場地(),
                            &場地.源碼場地,
                            &場地.整備場地,
                        )?;
                        配置補丁(&補丁.config, &補丁.key, &補丁.value)?;
                        結果.已執行補丁數 += 1;
                    }
                    #[cfg(not(feature = "librime"))]
                    {
                        let _ = 補丁;
                        bail!("當前構建未啓用 librime 特性, 無法執行配置補丁步驟");
                    }
                }
                計劃動作::選擇方案(方案) => {
                    #[cfg(feature = "librime")]
                    {
                        let (目標場地, _) = 場地.解析部署目標()?;
                        在目標目錄選擇輸入方案(&目標場地, 方案)?;
                    }
                    #[cfg(not(feature = "librime"))]
                    {
                        let _ = 方案;
                        bail!("當前構建未啓用 librime 特性, 無法執行選擇方案步驟");
                    }
                }
            }
        }
        Ok(())
    })();

    if 指紋已變動 || 指紋表.files.len() != 初始指紋數 {
        指紋表.保存至文件(&指紋路徑)?;
    }
    執行結果?;

    Ok(結果)
}

/// 配方展開期間攜帶的倉庫上下文 (標記當前所在的遠端倉庫或本地目錄)
#[derive(Debug, Clone)]
struct 倉庫上下文 {
    來源: 安裝源,
    路徑: PathBuf,
}

struct 安裝源說明 {
    說明: 配方說明,
    有顯式說明: bool,
    倉庫名錄: Option<配方名錄>,
    所屬倉庫: Option<倉庫上下文>,
    基準目錄: Option<PathBuf>,
}

struct 已解析配方 {
    說明: 配方說明,
    安裝目標: Option<安裝源>,
    基礎標識: String,
    倉庫名錄: Option<配方名錄>,
    所屬倉庫: Option<倉庫上下文>,
    基準目錄: Option<PathBuf>,
    需要自動推斷依賴: bool,
    名錄提供資產: BTreeSet<資產標識>,
}

fn 構造子配方文件路徑(倉庫根目錄: &Path, 子配方名: &str) -> PathBuf {
    let mut 路徑 = 倉庫根目錄.to_path_buf();
    let mut 段列表 = 子配方名.split('/').peekable();
    while let Some(段) = 段列表.next() {
        if 段列表.peek().is_none() {
            路徑.push(format!("{段}.recipe.toml"));
        } else {
            路徑.push(段);
        }
    }
    路徑
}

fn 規範化本地路徑(路徑文本: &str, 基準目錄: Option<&Path>) -> PathBuf {
    let 展開後 = 展開家目錄(Path::new(路徑文本.trim()));
    let 完整路徑 = if 展開後.is_relative() {
        match 基準目錄 {
            Some(基準) => 基準.join(&展開後),
            None => std::env::current_dir()
                .map(|cwd| cwd.join(&展開後))
                .unwrap_or(展開後),
        }
    } else {
        展開後
    };
    std::fs::canonicalize(&完整路徑).unwrap_or(完整路徑)
}

fn 解析可選安裝源(
    配方名: &str,
    源: Option<&str>,
    基準目錄: Option<&Path>,
) -> anyhow::Result<Option<安裝源>> {
    match 源.map(str::trim).filter(|s| !s.is_empty()) {
        Some(文本) if 是本地路徑引用(文本) => Ok(Some(安裝源::本地目錄(
            規範化本地路徑(文本, 基準目錄),
        ))),
        Some(名片文本) => 名片文本
            .parse::<配方名片>()
            .with_context(|| format!("配方 [{}] 的 source 配方名片無效", 配方名))
            .map(|名片| Some(安裝源::配方名片(名片))),
        None => Ok(None),
    }
}

fn 解析直接配方名片(目標: &str) -> anyhow::Result<配方名片> {
    let 倉庫部分 = 目標.split_once('@').map_or(目標, |(前, _)| 前);
    if 倉庫部分.contains('/') {
        目標.parse()
    } else {
        bail!(
            "配方名錄中找不到簡寫 [{}] (若要直接指定遠端倉庫, 請使用 owner/repo[@branch] 格式; 若爲本地目錄請使用 ./ 或絕對路徑)",
            目標
        );
    }
}

fn 解析倉庫來源(
    名錄: &配方名錄,
    倉庫文本: &str,
    基準目錄: Option<&Path>,
) -> anyhow::Result<安裝源> {
    if 是本地路徑引用(倉庫文本) {
        return Ok(安裝源::本地目錄(規範化本地路徑(倉庫文本, 基準目錄)));
    }
    if let Some(條目) = 名錄.recipes.get(倉庫文本) {
        let 源 = 解析可選安裝源(倉庫文本, 條目.source.as_deref(), 基準目錄)?.ok_or_else(|| {
            anyhow!(
                "名錄配方 [{}] 沒有關聯倉庫 (source), 無法作爲倉庫引用",
                倉庫文本
            )
        })?;
        return Ok(源);
    }
    if let Some((基名, 版本)) = 倉庫文本.split_once('@') {
        if let Some(條目) = 名錄.recipes.get(基名) {
            let 版本 = 版本.trim();
            if 版本.is_empty() {
                bail!("無效的配方引用 [{}]: `@` 後缺少分支或版本名", 倉庫文本);
            }
            let 源 = 解析可選安裝源(基名, 條目.source.as_deref(), 基準目錄)?.ok_or_else(|| {
                anyhow!(
                    "名錄配方 [{}] 沒有關聯倉庫 (source), 無法指定分支 [{}]",
                    基名,
                    版本
                )
            })?;
            return match 源 {
                安裝源::配方名片(mut 名片) => {
                    名片.版本 = Some(版本.to_string());
                    Ok(安裝源::配方名片(名片))
                }
                安裝源::本地目錄(_) => {
                    bail!("本地目錄配方 [{}] 不支持指定分支 [{}]", 基名, 版本)
                }
            };
        }
    }
    Ok(安裝源::配方名片(解析直接配方名片(倉庫文本)?))
}

struct 計劃展開器<'a> {
    下載場地: &'a Path,
    選項: &'a 處方執行選項,
    已同步倉庫: HashSet<(String, String)>,
    已計劃安裝包: HashSet<(安裝源, Option<安裝規則>)>,
    已提供資產: BTreeSet<資產標識>,
    正在展開棧: Vec<String>,
    計劃: Vec<計劃動作>,
}

impl 計劃展開器<'_> {
    fn 確保倉庫就緒(&mut self, 名片: &配方名片) -> anyhow::Result<PathBuf> {
        let 倉庫紐 = (名片.方家.clone(), 名片.名字.clone());
        if !self.選項.不下載 && !self.選項.白跑 && !self.已同步倉庫.contains(&倉庫紐)
        {
            下載配方包(
                std::slice::from_ref(名片),
                self.下載場地,
                &self.選項.下載參數,
            )?;
            self.已同步倉庫.insert(倉庫紐);
        }

        let 包 = 配方包 {
            配方: 名片.clone(),
            倉庫域名: self.選項.下載參數.倉庫域名(),
        };
        let 本地倉庫 = 包.本地路徑(self.下載場地);
        if 本地倉庫.exists() && !self.選項.白跑 {
            檢出倉庫分支(&本地倉庫, 包.倉庫分支())?;
        }
        Ok(本地倉庫)
    }

    fn 準備安裝源並加載說明(
        &mut self,
        來源: &安裝源,
        預設說明: 配方說明,
        允許覆蓋說明: bool,
    ) -> anyhow::Result<安裝源說明> {
        match 來源 {
            安裝源::配方名片(名片) => {
                let 本地倉庫 = self.確保倉庫就緒(名片)?;
                let 說明路徑 = 本地倉庫.join("recipe.toml");
                let 有顯式說明 = 說明路徑.is_file();
                let 說明 = if 允許覆蓋說明 && 有顯式說明 {
                    配方說明::從文件讀取(&說明路徑)?
                } else {
                    預設說明
                };
                let 名錄路徑 = 本地倉庫.join("catalog.toml");
                let 倉庫名錄 = if 允許覆蓋說明 && 名錄路徑.is_file() {
                    Some(配方名錄::從文件讀取(&名錄路徑)?)
                } else {
                    None
                };
                let 所屬倉庫 = if 本地倉庫.is_dir() {
                    Some(倉庫上下文 {
                        來源: 來源.clone(),
                        路徑: 本地倉庫,
                    })
                } else {
                    None
                };
                Ok(安裝源說明 {
                    說明,
                    有顯式說明,
                    倉庫名錄,
                    所屬倉庫,
                    基準目錄: None,
                })
            }
            安裝源::本地目錄(目錄路徑) => {
                if !目錄路徑.is_dir() {
                    bail!("找不到本地配方目錄: {}", 目錄路徑.display());
                }
                let 說明路徑 = 目錄路徑.join("recipe.toml");
                let 有顯式說明 = 說明路徑.is_file();
                let 說明 = if 允許覆蓋說明 && 有顯式說明 {
                    配方說明::從文件讀取(&說明路徑)?
                } else {
                    預設說明
                };
                let 名錄文件 = 目錄路徑.join("catalog.toml");
                let 倉庫名錄 = if 允許覆蓋說明 && 名錄文件.is_file() {
                    Some(配方名錄::從文件讀取(&名錄文件)?)
                } else {
                    None
                };
                let 所屬倉庫 = Some(倉庫上下文 {
                    來源: 來源.clone(),
                    路徑: 目錄路徑.clone(),
                });
                Ok(安裝源說明 {
                    說明,
                    有顯式說明,
                    倉庫名錄,
                    所屬倉庫,
                    基準目錄: Some(目錄路徑.clone()),
                })
            }
        }
    }

    fn 解析目標配方(
        &mut self,
        原始引用: &str,
        名錄: &配方名錄,
        所在倉庫: Option<&倉庫上下文>,
        基準目錄: Option<&Path>,
    ) -> anyhow::Result<已解析配方> {
        match 配方引用::解析(原始引用)? {
            配方引用::名錄配方(名稱) => {
                // 在當前所屬倉庫/目錄內優先查找 <name>.recipe.toml (支持相對子路徑如 others/recipes/full)
                if let Some(當前倉庫) = 所在倉庫 {
                    let 子說明路徑 = 構造子配方文件路徑(&當前倉庫.路徑, &名稱);
                    if 子說明路徑.is_file() {
                        let 說明 = 配方說明::從文件讀取(&子說明路徑)?;
                        let 倉庫名錄路徑 = 當前倉庫.路徑.join("catalog.toml");
                        let 倉庫名錄 = if 倉庫名錄路徑.is_file() {
                            Some(配方名錄::從文件讀取(&倉庫名錄路徑)?)
                        } else {
                            None
                        };
                        let 安裝目標 = if let Some(目標源) = 解析可選安裝源(
                            原始引用,
                            說明.recipe.source.as_deref(),
                            Some(&當前倉庫.路徑),
                        )? {
                            if 目標源 != 當前倉庫.來源 {
                                self.準備安裝源並加載說明(&目標源, 說明.clone(), false)?;
                            }
                            Some(目標源)
                        } else if 說明.install.is_some() {
                            Some(當前倉庫.來源.clone())
                        } else {
                            None
                        };
                        let 下級基準 = match 當前倉庫.來源 {
                            安裝源::本地目錄(_) => Some(當前倉庫.路徑.clone()),
                            安裝源::配方名片(_) => None,
                        };
                        return Ok(已解析配方 {
                            說明,
                            安裝目標,
                            基礎標識: format!("{}:{名稱}", 當前倉庫.來源),
                            倉庫名錄,
                            所屬倉庫: Some(當前倉庫.clone()),
                            基準目錄: 下級基準,
                            需要自動推斷依賴: false,
                            名錄提供資產: BTreeSet::new(),
                        });
                    }
                }

                let 條目 = 名錄
                    .recipes
                    .get(&名稱)
                    .ok_or_else(|| anyhow!("配方名錄中找不到配方 [:{}]", 名稱))?;
                let 名錄提供資產 = 名錄資產索引::配方提供資產(名錄, &名稱);
                let mut 說明 = 條目.轉爲配方說明(&名稱);
                let 安裝目標 = 解析可選安裝源(&名稱, 條目.source.as_deref(), 基準目錄)?;
                let mut 倉庫名錄 = None;
                let mut 目標所屬倉庫 = None;
                let mut 下級基準 = None;

                if let Some(ref 源) = 安裝目標 {
                    let 結果 = self.準備安裝源並加載說明(源, 說明, true)?;
                    說明 = 結果.說明;
                    倉庫名錄 = 結果.倉庫名錄;
                    目標所屬倉庫 = 結果.所屬倉庫;
                    下級基準 = 結果.基準目錄;
                }

                let 基礎標識 = 安裝目標
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!(":{名稱}"));
                Ok(已解析配方 {
                    說明,
                    安裝目標,
                    基礎標識,
                    倉庫名錄,
                    所屬倉庫: 目標所屬倉庫,
                    基準目錄: 下級基準,
                    需要自動推斷依賴: false,
                    名錄提供資產,
                })
            }
            配方引用::倉庫子配方 { 倉庫, 名稱 } => {
                let 倉庫來源 = 解析倉庫來源(名錄, &倉庫, 基準目錄)?;
                let 倉庫路徑 = match &倉庫來源 {
                    安裝源::配方名片(名片) => {
                        let 路徑 = self.確保倉庫就緒(名片)?;
                        if !路徑.exists() {
                            bail!(
                                "找不到本地配方倉庫: {} (無法解析子配方 [{}], 請先下載或移除 --no-download / --dry-run)",
                                路徑.display(),
                                原始引用
                            );
                        }
                        路徑
                    }
                    安裝源::本地目錄(目錄路徑) => {
                        if !目錄路徑.is_dir() {
                            bail!(
                                "找不到本地配方目錄: {} (無法解析子配方 [{}])",
                                目錄路徑.display(),
                                原始引用
                            );
                        }
                        目錄路徑.clone()
                    }
                };

                let 倉庫名錄路徑 = 倉庫路徑.join("catalog.toml");
                let 倉庫名錄 = if 倉庫名錄路徑.is_file() {
                    Some(配方名錄::從文件讀取(&倉庫名錄路徑)?)
                } else {
                    None
                };

                // 按約定順序查找: 優先 <name>.recipe.toml (支持相對子路徑), 其次倉庫內 catalog.toml [recipes.<name>]
                let 子說明路徑 = 構造子配方文件路徑(&倉庫路徑, &名稱);
                let (mut 說明, 來自倉庫名錄) = if 子說明路徑.is_file() {
                    (配方說明::從文件讀取(&子說明路徑)?, false)
                } else if let Some(條目) = 倉庫名錄.as_ref().and_then(|c| c.recipes.get(&名稱))
                {
                    (條目.轉爲配方說明(&名稱), true)
                } else {
                    bail!(
                        "倉庫 [{}] 中找不到子配方 [{}] (未發現 {}.recipe.toml, 且 catalog.toml 中無對應條目)",
                        倉庫來源,
                        名稱,
                        名稱
                    );
                };

                let 安裝目標 = if let Some(目標源) =
                    解析可選安裝源(原始引用, 說明.recipe.source.as_deref(), Some(&倉庫路徑))?
                {
                    if 目標源 != 倉庫來源 {
                        let 結果 =
                            self.準備安裝源並加載說明(&目標源, 說明, 來自倉庫名錄)?;
                        說明 = 結果.說明;
                    }
                    Some(目標源)
                } else if 說明.install.is_some() {
                    Some(倉庫來源.clone())
                } else {
                    None
                };

                let 下級基準 = match 倉庫來源 {
                    安裝源::本地目錄(_) => Some(倉庫路徑.clone()),
                    安裝源::配方名片(_) => None,
                };
                let 目標所屬倉庫 = Some(倉庫上下文 {
                    來源: 倉庫來源.clone(),
                    路徑: 倉庫路徑,
                });

                Ok(已解析配方 {
                    說明,
                    安裝目標,
                    基礎標識: format!("{倉庫來源}:{名稱}"),
                    倉庫名錄,
                    所屬倉庫: 目標所屬倉庫,
                    基準目錄: 下級基準,
                    需要自動推斷依賴: false,
                    名錄提供資產: BTreeSet::new(),
                })
            }
            配方引用::名稱或倉庫(目標) => {
                // 直接傳入單文件配方路徑 (如 ./my.recipe.toml 或 user.recipe.toml)
                if 目標.ends_with(".toml") {
                    let 文件路徑 = 規範化本地路徑(&目標, 基準目錄);
                    if !文件路徑.is_file() {
                        bail!("找不到本地配方文件: {}", 文件路徑.display());
                    }
                    let 說明 = 配方說明::從文件讀取(&文件路徑)?;
                    let 父目錄 = 文件路徑
                        .parent()
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| PathBuf::from("."));
                    let 倉庫名錄路徑 = 父目錄.join("catalog.toml");
                    let 倉庫名錄 = if 倉庫名錄路徑.is_file() {
                        Some(配方名錄::從文件讀取(&倉庫名錄路徑)?)
                    } else {
                        None
                    };
                    let 目錄來源 = 安裝源::本地目錄(父目錄.clone());
                    let 安裝目標 = if let Some(目標源) = 解析可選安裝源(
                        原始引用,
                        說明.recipe.source.as_deref(),
                        Some(&父目錄),
                    )? {
                        if 目標源 != 目錄來源 {
                            self.準備安裝源並加載說明(&目標源, 說明.clone(), false)?;
                        }
                        Some(目標源)
                    } else if 說明.install.is_some() {
                        Some(目錄來源.clone())
                    } else {
                        None
                    };
                    return Ok(已解析配方 {
                        說明,
                        安裝目標,
                        基礎標識: 文件路徑.display().to_string(),
                        倉庫名錄,
                        所屬倉庫: Some(倉庫上下文 {
                            來源: 目錄來源,
                            路徑: 父目錄.clone(),
                        }),
                        基準目錄: Some(父目錄),
                        需要自動推斷依賴: false,
                        名錄提供資產: BTreeSet::new(),
                    });
                }

                let (mut 說明, 安裝目標, 來自名錄, 名錄提供資產) = if 是本地路徑引用(&目標)
                {
                    (
                        配方說明::default(),
                        Some(安裝源::本地目錄(規範化本地路徑(&目標, 基準目錄))),
                        false,
                        BTreeSet::new(),
                    )
                } else if let Some(條目) = 名錄.recipes.get(&目標) {
                    let 源 = 解析可選安裝源(&目標, 條目.source.as_deref(), 基準目錄)?;
                    (
                        條目.轉爲配方說明(&目標),
                        源,
                        true,
                        名錄資產索引::配方提供資產(名錄, &目標),
                    )
                } else if let Some((基名, 版本)) = 目標.split_once('@') {
                    if let Some(條目) = 名錄.recipes.get(基名) {
                        let 版本 = 版本.trim();
                        if 版本.is_empty() {
                            bail!("無效的配方引用 [{}]: `@` 後缺少分支或版本名", 目標);
                        }
                        let 源 = 解析可選安裝源(基名, 條目.source.as_deref(), 基準目錄)?
                            .ok_or_else(|| {
                                anyhow!(
                                    "名錄配方 [{}] 沒有關聯倉庫 (source), 無法指定分支 [{}]",
                                    基名,
                                    版本
                                )
                            })?;
                        let 目標源 = match 源 {
                            安裝源::配方名片(mut 名片) => {
                                名片.版本 = Some(版本.to_string());
                                安裝源::配方名片(名片)
                            }
                            安裝源::本地目錄(_) => {
                                bail!("本地目錄配方 [{}] 不支持指定分支 [{}]", 基名, 版本)
                            }
                        };
                        (
                            條目.轉爲配方說明(基名),
                            Some(目標源),
                            true,
                            名錄資產索引::配方提供資產(名錄, 基名),
                        )
                    } else {
                        (
                            配方說明::default(),
                            Some(安裝源::配方名片(解析直接配方名片(&目標)?)),
                            false,
                            BTreeSet::new(),
                        )
                    }
                } else {
                    (
                        配方說明::default(),
                        Some(安裝源::配方名片(解析直接配方名片(&目標)?)),
                        false,
                        BTreeSet::new(),
                    )
                };

                let mut 倉庫名錄 = None;
                let mut 目標所屬倉庫 = None;
                let mut 下級基準 = None;
                let mut 有顯式說明 = false;
                if let Some(ref 源) = 安裝目標 {
                    let 結果 = self.準備安裝源並加載說明(源, 說明, true)?;
                    說明 = 結果.說明;
                    有顯式說明 = 結果.有顯式說明;
                    倉庫名錄 = 結果.倉庫名錄;
                    目標所屬倉庫 = 結果.所屬倉庫;
                    下級基準 = 結果.基準目錄;
                }

                let 基礎標識 = 安裝目標
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!(":{目標}"));
                Ok(已解析配方 {
                    說明,
                    安裝目標,
                    基礎標識,
                    倉庫名錄,
                    所屬倉庫: 目標所屬倉庫,
                    基準目錄: 下級基準,
                    需要自動推斷依賴: !來自名錄 && !有顯式說明,
                    名錄提供資產,
                })
            }
        }
    }

    fn 展開步驟(
        &mut self,
        步驟: &處方步驟,
        名錄: &配方名錄,
        所在倉庫: Option<&倉庫上下文>,
        基準目錄: Option<&Path>,
    ) -> anyhow::Result<()> {
        match 步驟 {
            處方步驟::簡寫配方(目標) => self.展開配方調用(
                &配方調用 {
                    recipe: 目標.clone(),
                    params: BTreeMap::new(),
                },
                名錄,
                所在倉庫,
                基準目錄,
            ),
            處方步驟::調用配方(調用) => {
                self.展開配方調用(調用, 名錄, 所在倉庫, 基準目錄)
            }
            處方步驟::加入方案(s) => {
                self.計劃.push(計劃動作::加入方案(s.add.clone()));
                Ok(())
            }
            處方步驟::配置補丁(s) => {
                self.計劃.push(計劃動作::配置補丁(s.patch.clone()));
                Ok(())
            }
            處方步驟::選擇方案(s) => {
                self.計劃.push(計劃動作::選擇方案(s.select.clone()));
                Ok(())
            }
        }
    }

    fn 展開配方調用(
        &mut self,
        調用: &配方調用,
        名錄: &配方名錄,
        所在倉庫: Option<&倉庫上下文>,
        基準目錄: Option<&Path>,
    ) -> anyhow::Result<()> {
        let 已解析 = self.解析目標配方(&調用.recipe, 名錄, 所在倉庫, 基準目錄)?;
        let 說明 = &已解析.說明;

        // 1. 檢查預留的腳本構建欄位
        if let Some(腳本) = 說明
            .recipe
            .build
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            bail!(
                "配方 [{}] 聲明了構建腳本 [{}], 當前版本尚未啓用腳本引擎",
                調用.recipe,
                腳本
            );
        }

        // 2. 校驗並補全參數表
        let 參數表 = 說明.解析參數(&調用.recipe, &調用.params)?;

        // 3. 循環依賴檢測
        let 調用標識 = if 參數表.is_empty() {
            已解析.基礎標識
        } else {
            let 參數摘要 = 參數表
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(",");
            format!("{}({參數摘要})", 已解析.基礎標識)
        };
        if self.正在展開棧.contains(&調用標識) {
            bail!(
                "配方依賴存在循環引用: {} -> {}",
                self.正在展開棧.join(" -> "),
                調用標識
            );
        }
        self.正在展開棧.push(調用標識);

        let 下級基準 = 已解析.基準目錄.as_deref().or(基準目錄);
        let 下級所屬倉庫 = 已解析.所屬倉庫.as_ref().or(所在倉庫);

        // 詞法作用域名錄: 依序疊加 [recipe].catalogs 與同倉 catalog.toml,
        // 僅在當前配方展開其 dependencies 與 steps 時生效, 退出後自動釋放, 絕不污染調用方
        let 作用域名錄: Cow<'_, 配方名錄> =
            if !說明.recipe.catalogs.is_empty() || 已解析.倉庫名錄.is_some() {
                let mut 合併名錄 = 名錄.clone();
                let mut 已訪問名錄 = HashSet::new();
                for 名錄模板 in &說明.recipe.catalogs {
                    let 展開名錄 = 展開佔位符(名錄模板, &參數表)?;
                    if let Some(附加名錄) = 載入單條配方名錄(
                        &展開名錄,
                        下級基準,
                        &合併名錄,
                        self.下載場地,
                        self.選項,
                        &mut self.已同步倉庫,
                        &mut 已訪問名錄,
                    )? {
                        合併名錄.合併(附加名錄);
                    }
                }
                if let Some(倉庫名錄) = 已解析.倉庫名錄 {
                    合併名錄.合併(倉庫名錄);
                }
                Cow::Owned(合併名錄)
            } else {
                Cow::Borrowed(名錄)
            };

        // 記錄當前名錄條目顯式聲明的資產; 若對應倉庫已就緒於本地磁盤, 一併實時掃描其真實資產
        // (使同批安裝中前序配方如 `:preset` 拉取的最新文件能即時惠及後續未知配方包)
        self.已提供資產.extend(已解析.名錄提供資產);
        if !已解析.需要自動推斷依賴 {
            if let Some(ref 倉庫) = 已解析.所屬倉庫 {
                if 倉庫.路徑.is_dir() {
                    if let Ok(掃描) = 掃描目錄資產(&倉庫.路徑) {
                        self.已提供資產.extend(掃描.自有資產);
                    }
                }
            }
        }

        // 4. 保序後序遍歷: 先展開顯式依賴, 或對無名錄且無 recipe.toml 的未知配方包自動分析依賴
        for 依賴模板 in &說明.recipe.dependencies {
            let 展開依賴 = 依賴模板.展開佔位符(&參數表)?;
            self.展開步驟(
                &展開依賴.轉爲處方步驟(),
                &作用域名錄,
                下級所屬倉庫,
                下級基準,
            )?;
        }

        if 已解析.需要自動推斷依賴 {
            if let Some(ref 倉庫) = 已解析.所屬倉庫 {
                if 倉庫.路徑.is_dir() {
                    let 報告 = 按緩存與已提供資產分析目錄依賴(
                        &倉庫.路徑,
                        &作用域名錄,
                        Some(self.下載場地),
                        &self.已提供資產,
                    )?;
                    self.已提供資產.extend(報告.自有資產.clone());

                    let mut 推斷依賴: Vec<String> = Vec::new();
                    for 配方 in 報告.唯一命中配方列表() {
                        log::info!("自動推斷配方 [{}] 的依賴: {}", 調用.recipe, 配方);
                        if !推斷依賴.contains(&配方) {
                            推斷依賴.push(配方);
                        }
                    }

                    let 未決列表 = 報告.需確認項列表();
                    if !未決列表.is_empty() {
                        if self.選項.白跑 {
                            for 項 in &未決列表 {
                                log::warn!(
                                    "配方 [{}] 存在未決依賴 (白跑模式已略過確認): {}",
                                    調用.recipe,
                                    格式化未決依賴摘要(項)
                                );
                            }
                        } else if let Some(ref 回調) = self.選項.依賴確認回調 {
                            for 項 in 未決列表 {
                                let 請求 = 待確認依賴請求 {
                                    目標配方: 調用.recipe.clone(),
                                    資產: 項.資產.clone(),
                                    來源列表: 項.來源列表.clone(),
                                    解析狀態: 項.解析狀態.clone(),
                                };
                                match 回調.確認依賴(&請求)? {
                                    依賴確認決定::選用配方(引用) => {
                                        let 清理 = 引用.trim();
                                        if !清理.is_empty() && !推斷依賴.iter().any(|d| d == 清理)
                                        {
                                            推斷依賴.push(清理.to_string());
                                        }
                                    }
                                    依賴確認決定::跳過 => {
                                        log::warn!(
                                            "已跳過配方 [{}] 的未決依賴: {}",
                                            調用.recipe,
                                            項.資產.中文說明()
                                        );
                                    }
                                    依賴確認決定::中止 => {
                                        self.正在展開棧.pop();
                                        bail!("已中止展開配方 [{}]", 調用.recipe);
                                    }
                                }
                            }
                        } else if self.選項.忽略未決依賴 {
                            for 項 in &未決列表 {
                                log::warn!(
                                    "已忽略配方 [{}] 的未決依賴: {}",
                                    調用.recipe,
                                    格式化未決依賴摘要(項)
                                );
                            }
                        } else {
                            let 詳情: Vec<String> = 未決列表
                                .iter()
                                .map(|項| format!("  - {}", 格式化未決依賴摘要(項)))
                                .collect();
                            self.正在展開棧.pop();
                            bail!(
                                "配方 [{}] 存在無法自動確定的依賴 (非交互模式已中止):\n{}\n提示: 請在命令中顯式補充對應配方, 在 config.toml 添加相關 catalog, 使用 --ignore-unresolved 忽略, 或在交互終端運行以手動確認",
                                調用.recipe,
                                詳情.join("\n")
                            );
                        }
                    }

                    for 依賴 in 推斷依賴 {
                        self.展開步驟(
                            &處方步驟::簡寫配方(依賴),
                            &作用域名錄,
                            下級所屬倉庫,
                            下級基準,
                        )?;
                    }
                }
            } else if self.選項.白跑 {
                log::warn!(
                    "白跑模式下未知配方倉庫尚未緩存, 暫時無法掃描其 YAML 依賴: {}",
                    調用.recipe
                );
            }
        }

        // 5. 若此配方對應具體安裝目標且尚未排入計劃, 記錄安裝動作 (按 (來源, 規則) 自動去重)
        if let Some(來源) = 已解析.安裝目標 {
            if self
                .已計劃安裝包
                .insert((來源.clone(), 說明.install.clone()))
            {
                self.計劃.push(計劃動作::安裝配方 {
                    來源,
                    安裝規則: 說明.install.clone(),
                });
            }
        }

        // 6. 展開此配方自身的有序 steps (如參數化補丁)
        for 子步驟 in 說明.全部步驟() {
            let 已展開 = 子步驟.展開佔位符(&參數表)?;
            self.展開步驟(&已展開, &作用域名錄, 下級所屬倉庫, 下級基準)?;
        }

        self.正在展開棧.pop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};
    use std::fs;

    fn 簡寫步驟(列表: &[&str]) -> Vec<處方步驟> {
        列表
            .iter()
            .map(|s| 處方步驟::簡寫配方((*s).into()))
            .collect()
    }

    #[test]
    fn 測試保序依賴展開與去重及參數化配方重複調用() {
        let tmp = tempfile::tempdir().unwrap();
        let 說明 = assert_ok!(配方說明::從文本解析(
            r#"
[recipe]
steps = [
  "prelude",
  "luna-pinyin",
  "terra-pinyin",
  "lotem/rime-override",
  { recipe = "octagram", params = { schema = "luna_pinyin" } },
  { recipe = "octagram", params = { schema = "terra_pinyin", variant = "hans" } },
  { add = ["luna_pinyin", "terra_pinyin"] },
  { patch = { config = "default", key = "menu/page_size", value = "9" } },
  { select = "luna_pinyin" },
]
"#
        ));
        let 名錄 = 配方名錄::內置默認();
        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: true,
            ..Default::default()
        };
        let 計劃 = assert_ok!(展開處方計劃(
            &說明.全部步驟(),
            &名錄,
            None,
            tmp.path(),
            &選項
        ));

        let 摘要: Vec<String> = 計劃.iter().map(ToString::to_string).collect();
        assert_eq!(
            摘要,
            vec![
                "install rime/rime-prelude",
                "install rime/rime-essay",
                "install rime/rime-luna-pinyin",
                "install rime/rime-terra-pinyin",
                "install lotem/rime-override",
                "install lotem/rime-octagram-data",
                "install lotem/rime-octagram-data@hant",
                "patch luna_pinyin __include grammar:/hant",
                "install lotem/rime-octagram-data@hans",
                "patch terra_pinyin __include grammar:/hans",
                "add luna_pinyin terra_pinyin",
                "patch default menu/page_size 9",
                "select luna_pinyin",
            ]
        );
    }

    #[test]
    fn 測試循環依賴檢測() {
        let tmp = tempfile::tempdir().unwrap();
        let 名錄 = assert_ok!(配方名錄::從文本解析(
            r#"
[recipes.alpha]
source = "rime/rime-alpha"
dependencies = ["beta"]

[recipes.beta]
source = "rime/rime-beta"
dependencies = ["alpha"]

[recipes.meta-a]
dependencies = [":meta-b"]

[recipes.meta-b]
dependencies = [":meta-a"]
"#
        ));
        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: true,
            ..Default::default()
        };
        assert_err!(展開處方計劃(
            &簡寫步驟(&["alpha"]),
            &名錄,
            None,
            tmp.path(),
            &選項
        ));
        assert_err!(展開處方計劃(
            &簡寫步驟(&[":meta-a"]),
            &名錄,
            None,
            tmp.path(),
            &選項
        ));
    }

    #[test]
    fn 測試倉庫自帶_recipe_toml_優先覆蓋與自定義安裝規則及文件覆蓋順序() {
        let tmp = tempfile::tempdir().unwrap();
        let 場地 = 工作場地::從工作區(tmp.path().join("ws"));

        // 1. 準備基礎包 pkg/rime/rime-base (無 recipe.toml, 按默認規則)
        let base_dir = 場地.下載場地.join("rime/rime-base");
        fs::create_dir_all(&base_dir).unwrap();
        fs::write(base_dir.join("default.yaml"), "menu:\n  page_size: 5\n").unwrap();
        fs::write(base_dir.join("base.yaml"), "base: true\n").unwrap();

        // 2. 準備覆蓋包 pkg/lotem/rime-custom (自帶 recipe.toml: 聲明依賴 rime/rime-base 與自定義 [install] 規則)
        let custom_dir = 場地.下載場地.join("lotem/rime-custom");
        fs::create_dir_all(custom_dir.join("data")).unwrap();
        fs::write(
            custom_dir.join("recipe.toml"),
            r#"
[recipe]
id = "custom"
name = "自定義覆蓋包"
dependencies = ["rime/rime-base"]

[install]
source = ["default.yaml"]
assets = ["data/**"]
exclude = ["data/ignore.txt"]
"#,
        )
        .unwrap();
        fs::write(custom_dir.join("default.yaml"), "menu:\n  page_size: 8\n").unwrap();
        fs::write(custom_dir.join("ignored.yaml"), "should not install\n").unwrap();
        fs::write(custom_dir.join("data/model.bin"), b"BIN").unwrap();
        fs::write(custom_dir.join("data/ignore.txt"), "skip").unwrap();

        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            ..Default::default()
        };

        let 結果 = assert_ok!(執行配方計劃(
            &簡寫步驟(&["lotem/rime-custom"]),
            &工作區配置::default(),
            &場地,
            &選項
        ));
        assert_eq!(結果.已安裝配方數, 2);

        // base 先裝入, custom 後裝入並覆蓋 default.yaml
        assert!(場地.源碼場地.join("base.yaml").exists());
        assert_eq!(
            fs::read_to_string(場地.源碼場地.join("default.yaml")).unwrap(),
            "menu:\n  page_size: 8\n"
        );
        // 自定義 [install] 規則生效
        assert!(!場地.源碼場地.join("ignored.yaml").exists());
        assert!(場地.整備場地.join("data/model.bin").exists());
        assert!(!場地.整備場地.join("data/ignore.txt").exists());
    }

    #[test]
    fn 測試元配方集合展開_依賴先於自身且跨配方統一去重() {
        let tmp = tempfile::tempdir().unwrap();
        let 名錄 = 配方名錄::內置默認();
        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: true,
            ..Default::default()
        };

        // 同時指定 :preset 與其中已含的 luna-pinyin, prelude, 結果應統一排序且絕無重複
        let 計劃 = assert_ok!(展開處方計劃(
            &簡寫步驟(&[":preset", "luna-pinyin", "prelude"]),
            &名錄,
            None,
            tmp.path(),
            &選項
        ));
        let 摘要: Vec<String> = 計劃.iter().map(ToString::to_string).collect();
        assert_eq!(
            摘要,
            vec![
                "install rime/rime-prelude",
                "install rime/rime-essay",
                "install rime/rime-luna-pinyin",
                "install rime/rime-terra-pinyin",
                "install rime/rime-bopomofo",
                "install rime/rime-cangjie",
                "install rime/rime-quick",
                "install rime/rime-stroke",
            ]
        );

        // 驗證 :all 嵌套引用 :preset 與 :extra, 所有條目均唯一且無重複
        let 全量計劃 = assert_ok!(展開處方計劃(
            &簡寫步驟(&[":all"]),
            &名錄,
            None,
            tmp.path(),
            &選項
        ));
        let 全量摘要: Vec<String> = 全量計劃.iter().map(ToString::to_string).collect();
        let 去重集合: HashSet<&String> = 全量摘要.iter().collect();
        assert_eq!(全量摘要.len(), 去重集合.len());
        assert!(全量摘要.len() > 摘要.len());
        assert!(全量摘要.contains(&"install rime/rime-wubi".to_string()));

        // 不存在的 :unknown 應報錯, 不得誤作倉庫名
        assert_err!(展開處方計劃(
            &簡寫步驟(&[":nonexistent"]),
            &名錄,
            None,
            tmp.path(),
            &選項
        ));
    }

    #[test]
    fn 測試倉庫子配方_優先讀取獨立_recipe_toml_並支持參數化補丁() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let emoji_dir = 下載場地.join("rime/rime-emoji");
        fs::create_dir_all(&emoji_dir).unwrap();

        // 同時放置 customize.recipe.toml 與 catalog.toml (同名條目), 驗證獨立文件優先
        fs::write(
            emoji_dir.join("customize.recipe.toml"),
            r#"
[recipe]
id = "customize"
name = "掛載繪文字"
dependencies = ["emoji"]

[params]
schema = { required = true }

[[steps]]
patch = { config = "{schema}", key = "__include", value = "emoji_suggestion:/patch" }
"#,
        )
        .unwrap();
        fs::write(
            emoji_dir.join("catalog.toml"),
            r#"
[recipes.customize]
name = "應被獨立文件覆蓋的條目"
dependencies = ["prelude"]
"#,
        )
        .unwrap();

        let 說明 = assert_ok!(配方說明::從文本解析(
            r#"
[recipe]
steps = [
  { recipe = "emoji:customize", params = { schema = "luna_pinyin" } },
  { recipe = "rime/rime-emoji:customize", params = { schema = "terra_pinyin" } },
]
"#
        ));
        let 名錄 = 配方名錄::內置默認();
        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: true,
            ..Default::default()
        };
        let 計劃 = assert_ok!(展開處方計劃(
            &說明.全部步驟(),
            &名錄,
            None,
            &下載場地,
            &選項
        ));
        let 摘要: Vec<String> = 計劃.iter().map(ToString::to_string).collect();
        // emoji 只安裝一次, 兩次參數化補丁依序執行
        assert_eq!(
            摘要,
            vec![
                "install rime/rime-emoji",
                "patch luna_pinyin __include emoji_suggestion:/patch",
                "patch terra_pinyin __include emoji_suggestion:/patch",
            ]
        );
    }

    #[test]
    fn 測試倉庫子配方_回退讀取倉庫_catalog_toml_與作用域短名解析() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let plum_dir = 下載場地.join("rime/plum");
        fs::create_dir_all(&plum_dir).unwrap();

        fs::write(
            plum_dir.join("catalog.toml"),
            r#"
[recipes.special-wubi]
name = "特製五筆"
source = "lotem/rime-special-wubi"
dependencies = ["prelude"]

[recipes.extra]
name = "梅花擴展集"
dependencies = ["special-wubi", "prelude"]
"#,
        )
        .unwrap();

        let 名錄 = 配方名錄::內置默認();
        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: true,
            ..Default::default()
        };
        let 計劃 = assert_ok!(展開處方計劃(
            &簡寫步驟(&["rime/plum:extra"]),
            &名錄,
            None,
            &下載場地,
            &選項
        ));
        let 摘要: Vec<String> = 計劃.iter().map(ToString::to_string).collect();
        // rime/plum 自身不應出現在安裝計劃中; prelude 先於 special-wubi 且去重
        assert_eq!(
            摘要,
            vec![
                "install rime/rime-prelude",
                "install lotem/rime-special-wubi",
            ]
        );
    }

    #[test]
    fn 測試倉庫子配方_帶自定義安裝規則從所屬倉庫按需提取() {
        let tmp = tempfile::tempdir().unwrap();
        let 場地 = 工作場地::從工作區(tmp.path().join("ws"));

        let repo_dir = 場地.下載場地.join("lotem/rime-multi");
        fs::create_dir_all(repo_dir.join("extra")).unwrap();
        fs::write(repo_dir.join("base.yaml"), "base: 1\n").unwrap();
        fs::write(repo_dir.join("extra/hans.yaml"), "hans: 1\n").unwrap();
        fs::write(
            repo_dir.join("hans.recipe.toml"),
            r#"
[recipe]
id = "hans"
name = "簡體附加包"
dependencies = ["lotem/rime-multi"]

[install]
source = ["extra/hans.yaml"]
"#,
        )
        .unwrap();

        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            ..Default::default()
        };
        let 結果 = assert_ok!(執行配方計劃(
            &簡寫步驟(&["lotem/rime-multi:hans"]),
            &工作區配置::default(),
            &場地,
            &選項
        ));
        assert_eq!(結果.已安裝配方數, 2);
        assert!(場地.源碼場地.join("base.yaml").exists());
        assert!(場地.源碼場地.join("extra/hans.yaml").exists());
        // *.recipe.toml 不應被誤複製到源碼場地
        assert!(!場地.源碼場地.join("hans.recipe.toml").exists());
    }

    #[test]
    fn 測試名錄簡寫打破_rime_前綴限制_並拒絕未收錄裸名() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");

        // 準備非 rime/rime-* 倉庫 pkg/rime/plum/catalog.toml
        let plum_dir = 下載場地.join("rime/plum");
        fs::create_dir_all(&plum_dir).unwrap();
        fs::write(
            plum_dir.join("catalog.toml"),
            r#"
[recipes.demo]
dependencies = ["prelude"]
"#,
        )
        .unwrap();

        // 在自定義名錄中映射任意方家與任意倉庫名 (無 rime/rime-* 限制)
        let mut 名錄 = 配方名錄::內置默認();
        名錄.合併(assert_ok!(配方名錄::從文本解析(
            r#"
[recipes.plum]
name = "東風破"
source = "rime/plum"

[recipes.ice]
name = "霧凇拼音"
source = "iDvel/rime-ice"

[recipes.steno]
name = "宮保並擊術"
source = "lotem/rime-combo-pinyin-steno"
"#
        )));

        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: true,
            ..Default::default()
        };

        let 計劃 = assert_ok!(展開處方計劃(
            &簡寫步驟(&["plum:demo", "ice", "ice@dev", "steno"]),
            &名錄,
            None,
            &下載場地,
            &選項
        ));
        let 摘要: Vec<String> = 計劃.iter().map(ToString::to_string).collect();
        assert_eq!(
            摘要,
            vec![
                "install rime/rime-prelude",
                "install iDvel/rime-ice",
                "install iDvel/rime-ice@dev",
                "install lotem/rime-combo-pinyin-steno",
            ]
        );

        // 未收錄的裸名 (或拼寫錯誤) 應立即報錯, 不再硬編碼猜測 rime/rime-*
        assert_err!(展開處方計劃(
            &簡寫步驟(&["luna-pinyn"]),
            &名錄,
            None,
            &下載場地,
            &選項
        ));
        assert_err!(展開處方計劃(
            &簡寫步驟(&["unknown@dev"]),
            &名錄,
            None,
            &下載場地,
            &選項
        ));
        assert_err!(展開處方計劃(
            &簡寫步驟(&["unknown:sub"]),
            &名錄,
            None,
            &下載場地,
            &選項
        ));
    }

    #[test]
    fn 測試本地配方_點號直接安裝與依賴展開() {
        let tmp = tempfile::tempdir().unwrap();
        let 場地 = 工作場地::從工作區(tmp.path().join("ws"));

        // 預備依賴包於工作區 pkg/
        let prelude_dir = 場地.下載場地.join("rime/rime-prelude");
        fs::create_dir_all(&prelude_dir).unwrap();
        fs::write(prelude_dir.join("default.yaml"), "schema_list: []\n").unwrap();

        // 預備本地開發中的配方目錄 (不在 pkg/ 內)
        let 本地開發目錄 = tmp.path().join("my-local-schema");
        fs::create_dir_all(本地開發目錄.join("opencc")).unwrap();
        fs::write(
            本地開發目錄.join("recipe.toml"),
            r#"
[recipe]
id = "my-local"
name = "本地試驗方案"
dependencies = ["prelude"]
"#,
        )
        .unwrap();
        fs::write(
            本地開發目錄.join("my_local.schema.yaml"),
            "schema:\n  schema_id: my_local\n",
        )
        .unwrap();
        fs::write(本地開發目錄.join("opencc/custom.json"), "{}").unwrap();

        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            本地配方目錄: Some(本地開發目錄.clone()),
            ..Default::default()
        };

        let 結果 = assert_ok!(執行配方計劃(
            &簡寫步驟(&["."]),
            &工作區配置::default(),
            &場地,
            &選項
        ));
        assert_eq!(結果.已安裝配方數, 2);
        // 依賴 prelude 先安裝, 本地目錄文件隨後安裝入工作區 src/ 與 stage/
        assert!(場地.源碼場地.join("default.yaml").exists());
        assert!(場地.源碼場地.join("my_local.schema.yaml").exists());
        assert!(場地.整備場地.join("opencc/custom.json").exists());
        assert!(!場地.源碼場地.join("recipe.toml").exists());
    }

    #[test]
    fn 測試本地子配方_裸冒號自動探測與點號冒號等價() {
        let tmp = tempfile::tempdir().unwrap();
        let 場地 = 工作場地::從工作區(tmp.path().join("ws"));

        let emoji_local = tmp.path().join("rime-emoji");
        fs::create_dir_all(&emoji_local).unwrap();
        fs::write(emoji_local.join("emoji_suggestion.yaml"), "patch: {}\n").unwrap();
        // 同時放置 customize.recipe.toml 與 catalog.toml, 驗證 <name>.recipe.toml 優先
        fs::write(
            emoji_local.join("customize.recipe.toml"),
            r#"
[recipe]
id = "customize"
name = "本地掛載繪文字"
dependencies = ["."]

[params]
schema = { default = "luna_pinyin" }

[[steps]]
patch = { config = "{schema}", key = "__include", value = "emoji_suggestion:/patch" }
"#,
        )
        .unwrap();
        fs::write(
            emoji_local.join("catalog.toml"),
            r#"
[recipes.customize]
dependencies = ["prelude"]
"#,
        )
        .unwrap();

        let 規範目錄 = fs::canonicalize(&emoji_local).unwrap();
        let 預期 = vec![
            format!("install {}", 規範目錄.display()),
            "patch luna_pinyin __include emoji_suggestion:/patch".to_string(),
        ];

        // 1. 裸冒號 :customize (經由本地配方自動探測)
        let 選項1 = 處方執行選項 {
            不下載: true,
            白跑: true,
            本地配方目錄: Some(emoji_local.clone()),
            ..Default::default()
        };
        let 結果1 = assert_ok!(執行配方計劃(
            &簡寫步驟(&[":customize"]),
            &工作區配置::default(),
            &場地,
            &選項1
        ));
        let 摘要1: Vec<String> = 結果1.計劃.iter().map(ToString::to_string).collect();
        assert_eq!(摘要1, 預期);

        // 2. 顯式 .:customize (無須開啓自動探測亦可生效)
        let 選項2 = 處方執行選項 {
            不下載: true,
            白跑: true,
            本地配方目錄: None,
            ..Default::default()
        };
        let 計劃2 = assert_ok!(展開處方計劃(
            &簡寫步驟(&[".:customize"]),
            &配方名錄::內置默認(),
            Some(&emoji_local),
            &場地.下載場地,
            &選項2
        ));
        let 摘要2: Vec<String> = 計劃2.iter().map(ToString::to_string).collect();
        assert_eq!(摘要2, 預期);
    }

    #[test]
    fn 測試當前目錄_catalog_toml_自動疊加與跨目錄本地路徑引用() {
        let tmp = tempfile::tempdir().unwrap();
        let 場地 = 工作場地::從工作區(tmp.path().join("ws"));

        // 構造本地 plum 目錄 (含 catalog.toml 與同級子包 ./local-sub)
        let plum_local = tmp.path().join("plum");
        let local_sub = plum_local.join("local-sub");
        fs::create_dir_all(&local_sub).unwrap();
        fs::write(local_sub.join("sub.yaml"), "sub: true\n").unwrap();
        fs::write(
            plum_local.join("catalog.toml"),
            r#"
[recipes.local-sub]
name = "本地子包"
source = "./local-sub"

[recipes.extra]
name = "本地擴展集"
dependencies = ["prelude", "local-sub"]
"#,
        )
        .unwrap();

        let 規範子包 = fs::canonicalize(&local_sub).unwrap();

        // 1. 身處 plum 目錄下直接執行 :extra -> 自動載入 ./catalog.toml
        let 選項1 = 處方執行選項 {
            不下載: true,
            白跑: true,
            本地配方目錄: Some(plum_local.clone()),
            ..Default::default()
        };
        let 結果1 = assert_ok!(執行配方計劃(
            &簡寫步驟(&[":extra"]),
            &工作區配置::default(),
            &場地,
            &選項1
        ));
        let 摘要1: Vec<String> = 結果1.計劃.iter().map(ToString::to_string).collect();
        assert_eq!(
            摘要1,
            vec![
                "install rime/rime-prelude".to_string(),
                format!("install {}", 規範子包.display()),
            ]
        );

        // 2. 在隔壁目錄用 ../plum:extra 跨目錄引用 -> 同樣正確解析 ./local-sub
        let 隔壁目錄 = tmp.path().join("other");
        fs::create_dir_all(&隔壁目錄).unwrap();
        let 選項2 = 處方執行選項 {
            不下載: true,
            白跑: true,
            本地配方目錄: None,
            ..Default::default()
        };
        let 計劃2 = assert_ok!(展開處方計劃(
            &簡寫步驟(&["../plum:extra"]),
            &配方名錄::內置默認(),
            Some(&隔壁目錄),
            &場地.下載場地,
            &選項2
        ));
        let 摘要2: Vec<String> = 計劃2.iter().map(ToString::to_string).collect();
        assert_eq!(摘要2, 摘要1);
    }

    #[test]
    fn 測試詞法作用域名錄_配方自帶_catalogs_與同倉_catalog_toml_絕不污染調用方() {
        let tmp = tempfile::tempdir().unwrap();
        let 場地 = 工作場地::從工作區(tmp.path().join("ws"));

        // 1. 準備遠端附加名錄倉庫 pkg/lotem/my-catalog/catalog.toml (定義 ice 且覆蓋 prelude)
        let ext_cat = 場地.下載場地.join("lotem/my-catalog");
        fs::create_dir_all(&ext_cat).unwrap();
        fs::write(
            ext_cat.join("catalog.toml"),
            r#"
[recipes.ice]
name = "霧凇拼音"
source = "iDvel/rime-ice"

[recipes.prelude]
name = "改寫版基礎配置"
source = "lotem/custom-prelude"
"#,
        )
        .unwrap();

        // 2. 準備個人共享配置倉庫 pkg/alice/my-rime (帶 recipe.toml 聲明 catalogs 與同倉 catalog.toml)
        let alice_dir = 場地.下載場地.join("alice/my-rime");
        fs::create_dir_all(&alice_dir).unwrap();
        fs::write(
            alice_dir.join("catalog.toml"),
            r#"
[recipes.my-group]
dependencies = ["prelude", "ice"]
"#,
        )
        .unwrap();
        fs::write(
            alice_dir.join("recipe.toml"),
            r#"
[recipe]
id = "my-rime"
catalogs = ["lotem/my-catalog"]
dependencies = [":my-group"]
"#,
        )
        .unwrap();

        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: true,
            ..Default::default()
        };

        // 同時安裝 alice/my-rime 與緊隨其後的兄弟配方 prelude:
        // alice 內部應看到 lotem/custom-prelude 與 iDvel/rime-ice,
        // 但出了 alice 作用域後, 兄弟配方 prelude 仍解析回 rime/rime-prelude!
        let 結果 = assert_ok!(執行配方計劃(
            &簡寫步驟(&["alice/my-rime", "prelude"]),
            &工作區配置::default(),
            &場地,
            &選項
        ));
        let 摘要: Vec<String> = 結果.計劃.iter().map(ToString::to_string).collect();
        assert_eq!(
            摘要,
            vec![
                "install lotem/custom-prelude",
                "install iDvel/rime-ice",
                "install alice/my-rime",
                "install rime/rime-prelude",
            ]
        );

        // alice 作用域內的簡寫 ice 絕不能外洩給後續步驟
        assert_err!(執行配方計劃(
            &簡寫步驟(&["alice/my-rime", "ice"]),
            &工作區配置::default(),
            &場地,
            &選項
        ));
    }

    #[test]
    fn 測試單文件配方直接安裝_不複製同目錄雜文件() {
        let tmp = tempfile::tempdir().unwrap();
        let 場地 = 工作場地::從工作區(tmp.path().join("ws"));

        let prelude_dir = 場地.下載場地.join("rime/rime-prelude");
        fs::create_dir_all(&prelude_dir).unwrap();
        fs::write(prelude_dir.join("default.yaml"), "schema_list: []\n").unwrap();

        let 處方目錄 = tmp.path().join("configs");
        fs::create_dir_all(&處方目錄).unwrap();
        fs::write(處方目錄.join("stray.yaml"), "should not copy\n").unwrap();
        fs::write(
            處方目錄.join("my.recipe.toml"),
            r#"
[recipe]
name = "我的單文件配置"
dependencies = ["prelude"]

[[steps]]
patch = { config = "default", key = "menu/page_size", value = "7" }
"#,
        )
        .unwrap();

        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            本地配方目錄: Some(處方目錄.clone()),
            ..Default::default()
        };
        let 執行結果 = 執行配方計劃(
            &簡寫步驟(&["my.recipe.toml"]),
            &工作區配置::default(),
            &場地,
            &選項,
        );
        #[cfg(feature = "librime")]
        {
            let 結果 = assert_ok!(執行結果);
            assert_eq!(結果.已安裝配方數, 1);
            assert_eq!(結果.已執行補丁數, 1);
        }
        #[cfg(not(feature = "librime"))]
        {
            assert_err!(執行結果);
        }
        assert!(場地.源碼場地.join("default.yaml").exists());
        assert!(!場地.源碼場地.join("stray.yaml").exists());
    }

    #[test]
    fn 測試命令行空格傳參與帶參依賴與子目錄子配方() {
        let tmp = tempfile::tempdir().unwrap();
        let 場地 = 工作場地::從工作區(tmp.path().join("ws"));

        // 1. 準備遠端緩存倉庫 iDvel/rime-ice, 其子配方置於 others/recipes/ 子目錄
        let ice_dir = 場地.下載場地.join("iDvel/rime-ice");
        fs::create_dir_all(ice_dir.join("others/recipes")).unwrap();
        fs::create_dir_all(ice_dir.join("cn_dicts")).unwrap();
        fs::write(ice_dir.join("rime_ice.schema.yaml"), "schema: rime_ice\n").unwrap();
        fs::write(ice_dir.join("cn_dicts/base.dict.yaml"), "name: base\n").unwrap();
        fs::write(
            ice_dir.join("others/recipes/cn_dicts.recipe.toml"),
            r#"
[recipe]
name = "霧凇詞庫子配方"

[install]
source = ["cn_dicts/**"]
"#,
        )
        .unwrap();
        fs::write(
            ice_dir.join("others/recipes/full.recipe.toml"),
            r#"
[recipe]
name = "霧凇完整子配方"
dependencies = [
  ":others/recipes/cn_dicts",
  { recipe = ":octagram", params = { schema = "{schema}", variant = "{variant}" } },
]

[install]
source = ["rime_ice.schema.yaml"]

[params]
schema = { default = "rime_ice" }
variant = { default = "hans", values = ["hant", "hans"] }
"#,
        )
        .unwrap();

        // 準備八股文依賴倉庫 (僅白跑不切換分支, 確保路徑存在)
        fs::create_dir_all(場地.下載場地.join("lotem/rime-octagram-data")).unwrap();

        // 通過命令行空格傳參調用子目錄子配方: iDvel/rime-ice:others/recipes/full variant=hant
        let 命令行詞元: Vec<String> = [
            "iDvel/rime-ice:others/recipes/full",
            "schema=rime_ice",
            "variant=hant",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        let 步驟列表 = assert_ok!(crate::解析安裝參數(&命令行詞元, None));

        let 白跑選項 = 處方執行選項 {
            不下載: true,
            白跑: true,
            ..Default::default()
        };
        let 白跑結果 = assert_ok!(執行配方計劃(
            &步驟列表,
            &工作區配置::default(),
            &場地,
            &白跑選項
        ));
        let 摘要: Vec<String> = 白跑結果.計劃.iter().map(ToString::to_string).collect();
        assert_eq!(
            摘要,
            vec![
                "install iDvel/rime-ice",
                "install lotem/rime-octagram-data",
                "install lotem/rime-octagram-data@hant",
                "patch rime_ice __include grammar:/hant",
                "install iDvel/rime-ice",
            ]
        );

        // 2. 實際從本地目錄調用子目錄子配方 (:others/recipes/cn_dicts), 驗證文件從倉庫根目錄正確安裝
        let 實跑選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            本地配方目錄: Some(ice_dir.clone()),
            ..Default::default()
        };
        let 本地詞元 = vec![":others/recipes/cn_dicts".to_string()];
        let 本地步驟 = assert_ok!(crate::解析安裝參數(&本地詞元, Some(&ice_dir)));
        let 實跑結果 = assert_ok!(執行配方計劃(
            &本地步驟,
            &工作區配置::default(),
            &場地,
            &實跑選項
        ));
        assert_eq!(實跑結果.已安裝配方數, 1);
        assert!(場地.源碼場地.join("cn_dicts/base.dict.yaml").exists());
        assert!(!場地.源碼場地.join("rime_ice.schema.yaml").exists());
    }

    #[test]
    fn 測試處方選擇方案步驟_就地寫入目標場地且不污染源碼與整備區() {
        let tmp = tempfile::tempdir().unwrap();
        let mut 場地 = 工作場地::從工作區(tmp.path().join("ws"));
        let 自定目標 = tmp.path().join("frontend_user");
        fs::create_dir_all(&自定目標).unwrap();
        fs::write(
            自定目標.join("user.yaml"),
            "var:\n  option:\n    simplification: true\n",
        )
        .unwrap();
        場地.目標場地 = Some(自定目標.clone());

        let 配方文件 = tmp.path().join("select.recipe.toml");
        fs::write(
            &配方文件,
            r#"
[recipe]
steps = [
  { select = "terra_pinyin" },
]
"#,
        )
        .unwrap();

        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            ..Default::default()
        };
        let 執行結果 = 執行配方計劃(
            &簡寫步驟(&[配方文件.to_str().unwrap()]),
            &工作區配置::default(),
            &場地,
            &選項,
        );

        #[cfg(feature = "librime")]
        {
            assert_ok!(執行結果);
            let 目標配置 = fs::read_to_string(自定目標.join("user.yaml")).unwrap();
            assert!(目標配置.contains("previously_selected_schema: terra_pinyin"));
            assert!(目標配置.contains("simplification: true"));
            assert!(!場地.源碼場地.join("user.yaml").exists());
            assert!(!場地.整備場地.join("user.yaml").exists());
            assert!(!自定目標.join("build").exists());
        }
        #[cfg(not(feature = "librime"))]
        {
            assert_err!(執行結果);
        }
    }

    #[test]
    fn 測試未知配方包免recipe_toml_唯一命中自動展開依賴() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let 未知包目錄 = 下載場地.join("alice").join("rime-my-sp");
        fs::create_dir_all(&未知包目錄).unwrap();
        fs::write(
            未知包目錄.join("my_sp.schema.yaml"),
            r#"
schema:
  schema_id: my_sp
  dependencies:
    - stroke
key_binder:
  __include: default:/key_binder
translator:
  dictionary: my_sp
"#,
        )
        .unwrap();
        fs::write(
            未知包目錄.join("my_sp.dict.yaml"),
            "---\nname: my_sp\nuse_preset_vocabulary: true\nimport_tables:\n  - luna_pinyin\n...\n",
        )
        .unwrap();

        let 名錄 = 配方名錄::內置默認();
        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            ..Default::default()
        };
        let 計劃 = assert_ok!(展開處方計劃(
            &簡寫步驟(&["alice/rime-my-sp"]),
            &名錄,
            None,
            &下載場地,
            &選項,
        ));
        let 動作名列表: Vec<String> = 計劃.iter().map(ToString::to_string).collect();
        let 自身位置 = 動作名列表
            .iter()
            .position(|s| s == "install alice/rime-my-sp")
            .expect("應包含未知包本身");
        let prelude位置 = 動作名列表
            .iter()
            .position(|s| s == "install rime/rime-prelude")
            .expect("應自動推斷 prelude");
        let essay位置 = 動作名列表
            .iter()
            .position(|s| s == "install rime/rime-essay")
            .expect("應自動推斷 essay");
        let luna位置 = 動作名列表
            .iter()
            .position(|s| s == "install rime/rime-luna-pinyin")
            .expect("應自動推斷 luna-pinyin");
        let stroke位置 = 動作名列表
            .iter()
            .position(|s| s == "install rime/rime-stroke")
            .expect("應自動推斷 stroke");
        assert!(prelude位置 < 自身位置);
        assert!(essay位置 < 自身位置);
        assert!(luna位置 < 自身位置);
        assert!(stroke位置 < 自身位置);
    }

    #[test]
    fn 測試未知配方包_歧義與猜測與未知_非交互報錯與回調確認與同行消歧() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let 未知包目錄 = tmp.path().join("local-pkg");
        fs::create_dir_all(&未知包目錄).unwrap();
        fs::write(
            未知包目錄.join("demo.schema.yaml"),
            r#"
schema:
  schema_id: demo
  dependencies:
    - dup_schema
    - foo_bar
    - missing_one
"#,
        )
        .unwrap();

        let 名錄 = assert_ok!(配方名錄::從文本解析(
            r#"
[recipes.pkg-a]
source = "acme/pkg-a"
provides = ["schema:dup_schema"]

[recipes.pkg-b]
source = "acme/pkg-b"
provides = ["schema:dup_schema"]

[recipes.foo-bar]
source = "acme/rime-foo-bar"
"#
        ));
        let 目標參數 = 未知包目錄.to_str().unwrap();

        // 1. 非交互無回調時, 遇到歧義/猜測/未找到應嚴格報錯中止
        let 嚴格選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            ..Default::default()
        };
        let 錯誤 = assert_err!(展開處方計劃(
            &簡寫步驟(&[目標參數]),
            &名錄,
            None,
            &下載場地,
            &嚴格選項,
        ));
        let 錯文 = 錯誤.to_string();
        assert!(錯文.contains("dup_schema"));
        assert!(錯文.contains("foo_bar"));
        assert!(錯文.contains("missing_one"));

        // 2. --dry-run (白跑) 與 --ignore-unresolved 不阻塞
        let 白跑選項 = 處方執行選項 {
            不下載: true,
            白跑: true,
            ..Default::default()
        };
        assert_ok!(展開處方計劃(
            &簡寫步驟(&[目標參數]),
            &名錄,
            None,
            &下載場地,
            &白跑選項,
        ));

        let 忽略選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            忽略未決依賴: true,
            ..Default::default()
        };
        assert_ok!(展開處方計劃(
            &簡寫步驟(&[目標參數]),
            &名錄,
            None,
            &下載場地,
            &忽略選項,
        ));

        // 3. 掛載確認回調時, 按用家決定展開選中的依賴
        struct 測試回調;
        impl 依賴確認回調 for 測試回調 {
            fn 確認依賴(
                &self, 請求: &待確認依賴請求
            ) -> anyhow::Result<依賴確認決定> {
                match 請求.資產.to_string().as_str() {
                    "schema:dup_schema" => Ok(依賴確認決定::選用配方("pkg-b".into())),
                    "schema:foo_bar" => Ok(依賴確認決定::選用配方("foo-bar".into())),
                    _ => Ok(依賴確認決定::跳過),
                }
            }
        }
        let 交互選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            ..Default::default()
        }
        .附帶依賴確認回調(Arc::new(測試回調));
        let 確認計劃 = assert_ok!(展開處方計劃(
            &簡寫步驟(&[目標參數]),
            &名錄,
            None,
            &下載場地,
            &交互選項,
        ));
        let 確認動作: Vec<String> = 確認計劃.iter().map(ToString::to_string).collect();
        assert!(確認動作.contains(&"install acme/pkg-b".to_string()));
        assert!(確認動作.contains(&"install acme/rime-foo-bar".to_string()));
        assert!(!確認動作.contains(&"install acme/pkg-a".to_string()));

        // 4. 同行顯式消歧: 同一命令已包含提供 missing_one / foo_bar 的本地目錄與 pkg-a
        let 補包目錄 = tmp.path().join("extra-pkg");
        fs::create_dir_all(&補包目錄).unwrap();
        fs::write(
            補包目錄.join("missing_one.schema.yaml"),
            "schema:\n  schema_id: missing_one\n",
        )
        .unwrap();
        fs::write(
            補包目錄.join("foo_bar.schema.yaml"),
            "schema:\n  schema_id: foo_bar\n",
        )
        .unwrap();
        let 消歧計劃 = assert_ok!(展開處方計劃(
            &簡寫步驟(&[目標參數, "pkg-a", 補包目錄.to_str().unwrap()]),
            &名錄,
            None,
            &下載場地,
            &嚴格選項,
        ));
        let 消歧動作: Vec<String> = 消歧計劃.iter().map(ToString::to_string).collect();
        assert!(消歧動作.contains(&"install acme/pkg-a".to_string()));
    }

    #[test]
    fn 測試本地pkg緩存實時掃描刷新資產索引_補全缺失或過時provides() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");

        // 1. 名錄條目完全未寫 provides (或 provides 過時), 但本地 pkg/ 已有其實際文件
        let base包目錄 = 下載場地.join("acme").join("rime-base-kit");
        fs::create_dir_all(&base包目錄).unwrap();
        fs::write(
            base包目錄.join("base_new.schema.yaml"),
            "schema:\n  schema_id: base_new\n",
        )
        .unwrap();
        fs::write(
            base包目錄.join("base_new.dict.yaml"),
            "---\nname: base_new\n...\n",
        )
        .unwrap();

        let 未知包目錄 = 下載場地.join("alice").join("my-rime");
        fs::create_dir_all(&未知包目錄).unwrap();
        fs::write(
            未知包目錄.join("my_rime.schema.yaml"),
            r#"
schema:
  schema_id: my_rime
  dependencies:
    - base_new
translator:
  dictionary: base_new
"#,
        )
        .unwrap();

        let 名錄 = assert_ok!(配方名錄::從文本解析(
            r#"
[recipes.preset-lite]
dependencies = ["base-kit"]

[recipes.base-kit]
source = "acme/rime-base-kit"
# 刻意只寫舊資產, 未包含新增的 base_new
provides = ["schema:base_old"]
"#
        ));

        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            ..Default::default()
        };

        // 情形 A: 單獨安裝未知包 alice/my-rime -> 實時掃描 pkg/ 中已緩存的名錄倉庫, 自動唯一命中 base-kit
        let 單獨計劃 = assert_ok!(展開處方計劃(
            &簡寫步驟(&["alice/my-rime"]),
            &名錄,
            None,
            &下載場地,
            &選項,
        ));
        let 單獨動作: Vec<String> = 單獨計劃.iter().map(ToString::to_string).collect();
        assert_eq!(
            單獨動作,
            vec!["install acme/rime-base-kit", "install alice/my-rime"]
        );

        // 情形 B: 同批安裝 `:preset-lite` 與 `alice/my-rime` -> 前序展開拉取的本地文件即時併入已提供資產, 無阻塞通過
        let 同批計劃 = assert_ok!(展開處方計劃(
            &簡寫步驟(&[":preset-lite", "alice/my-rime"]),
            &名錄,
            None,
            &下載場地,
            &選項,
        ));
        let 同批動作: Vec<String> = 同批計劃.iter().map(ToString::to_string).collect();
        assert_eq!(
            同批動作,
            vec!["install acme/rime-base-kit", "install alice/my-rime"]
        );
    }

    #[test]
    fn 測試倉庫內命名配方名錄解析與載入() {
        // 1. 語法拆分單元驗證: 須顯式以 .toml 結尾, 支持子路徑, Windows 盤符與防呆
        let (倉, 文) = assert_ok!(拆分名錄來源("rime/plum:community.toml"));
        assert_eq!(倉, "rime/plum");
        assert_eq!(文, Some(PathBuf::from("community.toml")));

        let (倉, 文) = assert_ok!(拆分名錄來源("rime/plum@dev:catalogs/extra.toml"));
        assert_eq!(倉, "rime/plum@dev");
        assert_eq!(文, Some(PathBuf::from("catalogs/extra.toml")));

        let (倉, 文) = assert_ok!(拆分名錄來源("C:\\Users\\alice\\community.toml"));
        assert_eq!(倉, "C:\\Users\\alice\\community.toml");
        assert_eq!(文, None);

        let (倉, 文) = assert_ok!(拆分名錄來源("C:\\Users\\alice\\plum:community.toml"));
        assert_eq!(倉, "C:\\Users\\alice\\plum");
        assert_eq!(文, Some(PathBuf::from("community.toml")));

        // 省略 .toml 後綴會被拒絕, 避免與倉庫子配方引用 (如 rime/plum:extra) 混淆
        assert_err!(拆分名錄來源("rime/plum:community"));
        assert_err!(拆分名錄來源(":community.toml"));
        assert_err!(拆分名錄來源("rime/plum:"));
        assert_err!(拆分名錄來源("rime/plum:../evil.toml"));
        assert_err!(拆分名錄來源("rime/plum:/abs.toml"));

        // 2. 端到端載入: 同一倉庫同時載入默認 catalog.toml 與命名 community.toml (及子目錄 / 本地目錄形式)
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let plum_dir = 下載場地.join("rime").join("plum");
        fs::create_dir_all(plum_dir.join("sub")).unwrap();
        fs::write(
            plum_dir.join("catalog.toml"),
            r#"
[recipes.official-demo]
name = "官方示例"
source = "rime/rime-official-demo"
"#,
        )
        .unwrap();
        fs::write(
            plum_dir.join("community.toml"),
            r#"
[recipes.ice]
name = "霧凇拼音"
source = "iDvel/rime-ice"
"#,
        )
        .unwrap();
        fs::write(
            plum_dir.join("sub").join("extra.toml"),
            r#"
[recipes.sub-demo]
name = "子目錄名錄示例"
source = "acme/rime-sub-demo"
"#,
        )
        .unwrap();

        let 配置 = 工作區配置 {
            catalogs: vec![
                "rime/plum".into(),
                "rime/plum:community.toml".into(),
                "rime/plum:sub/extra.toml".into(),
            ],
            ..Default::default()
        };
        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            ..Default::default()
        };
        let 名錄 = assert_ok!(載入工作區名錄(
            &配置,
            Some(tmp.path()),
            &下載場地,
            &選項
        ));
        assert!(名錄.recipes.contains_key("official-demo"));
        assert_eq!(
            名錄.recipes["ice"].source.as_deref(),
            Some("iDvel/rime-ice")
        );
        assert_eq!(
            名錄.recipes["sub-demo"].source.as_deref(),
            Some("acme/rime-sub-demo")
        );

        // 本地目錄同樣支持 `<本地目錄>:<文件名.toml>`
        let 本地配置 = 工作區配置 {
            catalogs: vec![format!("{}:community.toml", plum_dir.display())],
            ..Default::default()
        };
        let 本地名錄 = assert_ok!(載入工作區名錄(
            &本地配置,
            Some(tmp.path()),
            &下載場地,
            &選項
        ));
        assert_eq!(
            本地名錄.recipes["ice"].source.as_deref(),
            Some("iDvel/rime-ice")
        );
    }

    #[test]
    fn 測試名錄頂層includes遞歸展開與循環防護與同名覆蓋() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let plum_dir = 下載場地.join("rime").join("plum");
        let sub_dir = plum_dir.join("community");
        fs::create_dir_all(&sub_dir).unwrap();

        // 總入口 community.toml 引入兩個子名錄, 並覆蓋其中同名條目
        fs::write(
            plum_dir.join("community.toml"),
            r#"
includes = ["./community/chinese.toml", "./community/shape.toml"]

[recipes.community]
name = "社區配方集"
dependencies = ["ice", "cangjie6"]

[recipes.ice]
name = "霧凇拼音 (入口覆蓋)"
source = "iDvel/rime-ice"
"#,
        )
        .unwrap();
        // chinese.toml 刻意回指 ../community.toml 測試循環防護
        fs::write(
            sub_dir.join("chinese.toml"),
            r#"
includes = ["../community.toml"]

[recipes.ice]
name = "霧凇拼音 (子名錄原始)"
source = "iDvel/rime-ice"
provides = ["schema:rime_ice"]
"#,
        )
        .unwrap();
        fs::write(
            sub_dir.join("shape.toml"),
            r#"
[recipes.cangjie6]
name = "倉頡六代"
source = "rime/rime-cangjie6"
"#,
        )
        .unwrap();

        let 配置 = 工作區配置 {
            catalogs: vec!["rime/plum:community.toml".into()],
            ..Default::default()
        };
        let 選項 = 處方執行選項 {
            不下載: true,
            白跑: false,
            ..Default::default()
        };
        let 名錄 = assert_ok!(載入工作區名錄(
            &配置,
            Some(tmp.path()),
            &下載場地,
            &選項
        ));
        assert!(名錄.recipes.contains_key("community"));
        assert!(名錄.recipes.contains_key("cangjie6"));
        // 入口名錄覆蓋同名條目名稱, 且因相同 source 自動保留子名錄的 provides
        let ice = &名錄.recipes["ice"];
        assert_eq!(ice.name.as_deref(), Some("霧凇拼音 (入口覆蓋)"));
        assert_eq!(ice.provides, vec!["schema:rime_ice"]);
    }
}
