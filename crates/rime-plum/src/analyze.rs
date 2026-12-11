use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::str::FromStr;

use anyhow::{bail, Context};
use yaml_rust2::{Yaml, YamlLoader};

use crate::manifest::配方名錄;
use crate::package::配方包;
use crate::recipe::配方名片;

/// `*.dict.yaml` 頭部元數據最大讀取字節數 (防止無 `...` 結束標記的巨型詞庫耗盡內存)
const 詞典頭部最大字節數: usize = 64 * 1024;

/// OpenCC 引擎自帶的標準簡繁/異體轉換配置 (不視作外部配方依賴)
const OPENCC_內置配置: &[&str] = &[
    "s2t.json",
    "t2s.json",
    "s2tw.json",
    "tw2s.json",
    "s2hk.json",
    "hk2s.json",
    "s2twp.json",
    "tw2sp.json",
    "t2tw.json",
    "t2hk.json",
    "t2jp.json",
    "jp2t.json",
    "hk2t.json",
    "tw2t.json",
];

/// Rime 配方包中可被跨包引用的資產標識
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum 資產標識 {
    /// 輸入方案 (`<id>.schema.yaml`)
    方案(String),
    /// 韻書詞典 (`<name>.dict.yaml`)
    韻書(String),
    /// 八股文預設詞彙表 (`essay.txt`)
    預設詞彙表,
    /// 頂層配置文件 (`<name>.yaml`, 如 `default`, `punctuation`, `symbols`)
    配置(String),
    /// 語言模型文件 (`<name>.gram`)
    語言模型(String),
    /// OpenCC 配置文件 (`opencc/<file>`)
    OpenCC配置(String),
}

impl 資產標識 {
    /// 適合向用家展示的中文資產描述
    pub fn 中文說明(&self) -> String {
        match self {
            Self::方案(id) => format!("輸入方案 [{id}]"),
            Self::韻書(name) => format!("韻書 [{name}]"),
            Self::預設詞彙表 => "預設詞彙表 [essay]".to_string(),
            Self::配置(name) => format!("配置 [{name}]"),
            Self::語言模型(name) => format!("語言模型 [{name}]"),
            Self::OpenCC配置(file) => format!("OpenCC 配置 [{file}]"),
        }
    }

    /// 用於命名約定猜測的核心名稱
    fn 約定比較名(&self) -> &str {
        match self {
            Self::方案(s) | Self::韻書(s) | Self::配置(s) | Self::語言模型(s) => {
                s.as_str()
            }
            Self::預設詞彙表 => "essay",
            Self::OpenCC配置(file) => file.strip_suffix(".json").unwrap_or(file.as_str()),
        }
    }

    /// 解析 `catalog.toml` `provides` 中的單條聲明:
    /// - 精確前綴: `schema:<id>`, `dict:<name>`, `config:<name>`, `gram:<name>`, `opencc:<file>`, `essay`
    /// - 無前綴簡寫 `<name>`: 同時覆蓋 `schema:<name>` 與 `dict:<name>`
    pub fn 展開提供項(原始: &str) -> anyhow::Result<Vec<Self>> {
        let 文本 = 原始.trim();
        if 文本.is_empty() {
            bail!("provides 條目不能爲空");
        }
        if 文本 == "essay" {
            return Ok(vec![Self::預設詞彙表]);
        }
        if let Some((前綴, 值)) = 文本.split_once(':') {
            let 值 = 值.trim();
            if 值.is_empty() {
                bail!("無效的 provides 條目 [{}]: 冒號後缺少資產名", 原始);
            }
            let 標識 = match 前綴.trim() {
                "schema" => Self::方案(值.to_string()),
                "dict" => Self::韻書(值.to_string()),
                "config" => Self::配置(值.to_string()),
                "gram" => Self::語言模型(值.to_string()),
                "opencc" => Self::OpenCC配置(值.to_string()),
                其他 => bail!(
                    "無效的 provides 前綴 [{}] (可選: schema, dict, config, gram, opencc 或 essay)",
                    其他
                ),
            };
            return Ok(vec![標識]);
        }
        Ok(vec![
            Self::方案(文本.to_string()),
            Self::韻書(文本.to_string()),
        ])
    }
}

impl fmt::Display for 資產標識 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::方案(id) => write!(f, "schema:{id}"),
            Self::韻書(name) => write!(f, "dict:{name}"),
            Self::預設詞彙表 => write!(f, "essay"),
            Self::配置(name) => write!(f, "config:{name}"),
            Self::語言模型(name) => write!(f, "gram:{name}"),
            Self::OpenCC配置(file) => write!(f, "opencc:{file}"),
        }
    }
}

impl FromStr for 資產標識 {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let 文本 = s.trim();
        if 文本 == "essay" {
            return Ok(Self::預設詞彙表);
        }
        let Some((前綴, 值)) = 文本.split_once(':') else {
            bail!(
                "無效的資產標識 [{}]: 必須包含類型前綴 (schema:, dict:, config:, gram:, opencc:) 或爲 essay",
                s
            );
        };
        let 值 = 值.trim();
        if 值.is_empty() {
            bail!("無效的資產標識 [{}]: 冒號後缺少名稱", s);
        }
        match 前綴.trim() {
            "schema" => Ok(Self::方案(值.to_string())),
            "dict" => Ok(Self::韻書(值.to_string())),
            "config" => Ok(Self::配置(值.to_string())),
            "gram" => Ok(Self::語言模型(值.to_string())),
            "opencc" => Ok(Self::OpenCC配置(值.to_string())),
            其他 => bail!("未知的資產類型前綴 [{}]", 其他),
        }
    }
}

/// 單個外部依賴資產的解析結果狀態
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum 依賴解析狀態 {
    /// 在生效名錄顯式 `provides` 中恰好唯一命中一個無必填參數的配方包 (可信, 可自主納入)
    唯一命中(String),
    /// 在生效名錄顯式 `provides` 中命中多個配方包 (存在重名歧義, 須確認)
    重名歧義(Vec<String>),
    /// 顯式 `provides` 未命中 (或命中的是帶必填參數的定製配方), 僅按命名約定或參數化候選猜測 (不可靠, 須確認)
    約定猜測(Vec<String>),
    /// 生效名錄中完全未找到提供者 (須由用家指定來源或跳過)
    未找到,
}

impl 依賴解析狀態 {
    pub fn 是唯一可信命中(&self) -> bool {
        matches!(self, Self::唯一命中(_))
    }
}

/// 單項外部缺失資產及其引用證據與名錄解析結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 外部依賴項 {
    pub 資產: 資產標識,
    /// 引用了該資產的文件與欄位證據 (如 `double_pinyin.schema.yaml (schema.dependencies)`)
    pub 來源列表: Vec<String>,
    pub 解析狀態: 依賴解析狀態,
}

/// 目錄靜態掃描結果 (不依賴名錄)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct 目錄掃描結果 {
    pub 探測方案: Vec<String>,
    pub 探測韻書: Vec<String>,
    pub 自有資產: BTreeSet<資產標識>,
    /// 所有外部資產引用 (已扣除 `自有資產`) 及其來源證據
    pub 外部引用: BTreeMap<資產標識, Vec<String>>,
}

/// 向用家或調用方請求確認單項未決依賴的上下文
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 待確認依賴請求 {
    /// 當前正在分析的目標配方名或目錄名
    pub 目標配方: String,
    /// 缺失的外部資產
    pub 資產: 資產標識,
    /// 引用出處證據列表
    pub 來源列表: Vec<String>,
    /// 解析狀態 (必爲 `重名歧義`, `約定猜測` 或 `未找到`)
    pub 解析狀態: 依賴解析狀態,
}

/// 用家或調用方對單項未決依賴的決策
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum 依賴確認決定 {
    /// 選用指定配方引用 (名錄簡寫, `owner/repo[@branch]` 或本地路徑)
    選用配方(String),
    /// 跳過此依賴 (交由其他途徑提供或暫時忽略)
    跳過,
    /// 中止本次操作
    中止,
}

/// 當自動依賴分析遇到重名歧義, 約定猜測或未找到時的可插拔確認回調
pub trait 依賴確認回調: Send + Sync {
    fn 確認依賴(&self, 請求: &待確認依賴請求) -> anyhow::Result<依賴確認決定>;
}

/// 格式化未決依賴項的可讀摘要 (供非交互模式報錯, 白跑告警與 `recipe.toml` TODO 註釋共用)
pub fn 格式化未決依賴摘要(項: &外部依賴項) -> String {
    let 出處 = if 項.來源列表.is_empty() {
        String::new()
    } else {
        format!(" [引用自: {}]", 項.來源列表.join(", "))
    };
    match &項.解析狀態 {
        依賴解析狀態::唯一命中(配方) => {
            format!("{} -> {}{}", 項.資產.中文說明(), 配方, 出處)
        }
        依賴解析狀態::重名歧義(候選) => format!(
            "{} 在名錄中存在重名提供者 ({}){}",
            項.資產.中文說明(),
            候選.join(" / "),
            出處
        ),
        依賴解析狀態::約定猜測(候選) => format!(
            "{} 未在名錄 provides 中顯式登記, 推測可能來自 ({}){}",
            項.資產.中文說明(),
            候選.join(" / "),
            出處
        ),
        依賴解析狀態::未找到 => {
            format!("{} 在當前名錄中未找到提供者{}", 項.資產.中文說明(), 出處)
        }
    }
}

/// 結合生效名錄解析後的完整依賴分析報告
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct 依賴分析報告 {
    pub 探測方案: Vec<String>,
    pub 探測韻書: Vec<String>,
    pub 自有資產: BTreeSet<資產標識>,
    pub 外部依賴: Vec<外部依賴項>,
}

impl 依賴分析報告 {
    /// 返回所有 `唯一命中` 的配方引用列表 (按首次出現順序去重)
    pub fn 唯一命中配方列表(&self) -> Vec<String> {
        let mut 結果 = Vec::new();
        for 項 in &self.外部依賴 {
            if let 依賴解析狀態::唯一命中(ref 配方名) = 項.解析狀態 {
                if !結果.contains(配方名) {
                    結果.push(配方名.clone());
                }
            }
        }
        結果
    }

    /// 返回所有非 `唯一命中` (即重名歧義, 約定猜測, 未找到) 的待確認項
    pub fn 需確認項列表(&self) -> Vec<&外部依賴項> {
        self.外部依賴
            .iter()
            .filter(|項| !項.解析狀態.是唯一可信命中())
            .collect()
    }

    /// 是否全部外部依賴均已唯一可信命中 (可無阻塞自主運行)
    pub fn 可自主解析(&self) -> bool {
        self.外部依賴.iter().all(|項| 項.解析狀態.是唯一可信命中())
    }
}

/// 從配方名錄構建的資產反向索引
#[derive(Debug, Clone, Default)]
pub struct 名錄資產索引 {
    /// 顯式 `provides` 反向映射: `資產標識 -> Vec<(配方引用, 含必填參數)>`
    顯式映射: BTreeMap<資產標識, Vec<(String, bool)>>,
    /// 具名配方包列表 (用於約定規則猜測): `(配方引用, 規範化標識, 規範化倉庫名)`
    約定候選集: Vec<(String, String, Option<String>)>,
}

fn 規範化名稱(原始: &str) -> String {
    原始.trim().to_ascii_lowercase().replace('_', "-")
}

fn 提取倉庫名(source: &str) -> Option<String> {
    let 無版本 = source.split_once('@').map_or(source, |(前, _)| 前).trim();
    let (_, 倉庫) = 無版本.split_once('/')?;
    let 倉庫 = 倉庫.trim();
    if 倉庫.is_empty() {
        None
    } else {
        Some(倉庫.to_string())
    }
}

impl 名錄資產索引 {
    /// 從生效的 `配方名錄` 構建資產反向索引 (僅使用名錄靜態 `provides`)
    pub fn 從名錄構建(名錄: &配方名錄) -> Self {
        Self::從名錄與緩存構建(名錄, None)
    }

    /// 從生效的 `配方名錄` 構建資產反向索引, 並對已緩存在 `下載場地` (`pkg/`) 中的單分支名錄倉庫
    /// 執行實時掃描以刷新其資產清單 (解決靜態 `provides` 留空或滯後於上游改動的問題;
    /// 若多個名錄條目共享同一遠端倉庫的不同分支, 則直接沿用各條目各自聲明的 `provides` 以免工作樹衝突)
    pub fn 從名錄與緩存構建(名錄: &配方名錄, 下載場地: Option<&Path>) -> Self {
        let mut 索引 = Self::default();

        // 統計每個 (方家, 名字) 倉庫在名錄中被多少個條目引用, 識別同倉多分支條目
        let mut 倉庫條目計數: BTreeMap<(String, String), usize> = BTreeMap::new();
        for 條目 in 名錄.recipes.values() {
            if let Some(源) = 條目.source.as_deref() {
                if let Ok(名片) = 源.parse::<配方名片>() {
                    *倉庫條目計數.entry((名片.方家, 名片.名字)).or_insert(0) += 1;
                }
            }
        }

        for (標識, 條目) in &名錄.recipes {
            let 含必填參數 = 條目.params.values().any(|p| p.required);
            let 調用引用 = if 條目.source.is_none() {
                format!(":{標識}")
            } else {
                標識.clone()
            };

            // 若該名錄條目對應的單分支倉庫已在本地 pkg/ 緩存, 優先以本地真實文件掃描結果刷新其資產表
            let 本地掃描資產: Option<BTreeSet<資產標識>> = 下載場地.and_then(|pkg_dir| {
                let 源 = 條目.source.as_deref()?;
                let 名片: 配方名片 = 源.parse().ok()?;
                let 多分支共用 = 倉庫條目計數
                    .get(&(名片.方家.clone(), 名片.名字.clone()))
                    .copied()
                    .unwrap_or(0)
                    > 1;
                if 多分支共用 {
                    return None;
                }
                let 本地目錄 = 配方包 {
                    配方: 名片,
                    倉庫域名: None,
                }
                .本地路徑(pkg_dir);
                if !本地目錄.is_dir() {
                    return None;
                }
                match 掃描目錄資產(&本地目錄) {
                    Ok(掃描) => Some(掃描.自有資產),
                    Err(e) => {
                        log::debug!(
                            "掃描本地緩存名錄倉庫 {} 失敗, 回退靜態 provides: {}",
                            本地目錄.display(),
                            e
                        );
                        None
                    }
                }
            });

            if let Some(實時資產集) = 本地掃描資產 {
                for 資產 in 實時資產集 {
                    let 列表 = 索引.顯式映射.entry(資產).or_default();
                    if !列表.iter().any(|(r, _)| r == &調用引用) {
                        列表.push((調用引用.clone(), 含必填參數));
                    }
                }
            } else {
                for 原始提供 in &條目.provides {
                    match 資產標識::展開提供項(原始提供) {
                        Ok(資產列) => {
                            for 資產 in 資產列 {
                                let 列表 = 索引.顯式映射.entry(資產).or_default();
                                if !列表.iter().any(|(r, _)| r == &調用引用) {
                                    列表.push((調用引用.clone(), 含必填參數));
                                }
                            }
                        }
                        Err(e) => {
                            log::warn!(
                                "名錄條目 [{}] 包含無效 provides [{}]: {}",
                                標識,
                                原始提供,
                                e
                            );
                        }
                    }
                }
            }

            // 僅將具備具體安裝源且無必填參數的配方納入約定規則猜測候選
            if let Some(ref 源) = 條目.source {
                if !含必填參數 {
                    let 倉庫名 = 提取倉庫名(源).map(|repo| {
                        let 小寫 = 規範化名稱(&repo);
                        小寫
                            .strip_prefix("rime-")
                            .map(ToString::to_string)
                            .unwrap_or(小寫)
                    });
                    索引.約定候選集.push((調用引用, 規範化名稱(標識), 倉庫名));
                }
            }
        }

        索引
    }

    /// 查詢指定名錄配方條目所顯式提供的全部資產集合
    pub fn 配方提供資產(名錄: &配方名錄, 配方標識: &str) -> BTreeSet<資產標識> {
        let 去冒號 = 配方標識.strip_prefix(':').unwrap_or(配方標識);
        let Some(條目) = 名錄.recipes.get(去冒號) else {
            return BTreeSet::new();
        };
        let mut 集合 = BTreeSet::new();
        for 原始 in &條目.provides {
            if let Ok(列) = 資產標識::展開提供項(原始) {
                集合.extend(列);
            }
        }
        集合
    }

    /// 按四態規則解析單個外部資產
    pub fn 解析資產(&self, 資產: &資產標識) -> 依賴解析狀態 {
        if let Some(命中列) = self.顯式映射.get(資產) {
            let 無參命中: Vec<String> = 命中列
                .iter()
                .filter(|(_, 含必填)| !含必填)
                .map(|(引用, _)| 引用.clone())
                .collect();
            if 無參命中.len() == 1 {
                return 依賴解析狀態::唯一命中(無參命中[0].clone());
            }
            if 無參命中.len() > 1 {
                return 依賴解析狀態::重名歧義(無參命中);
            }
            // 僅命中需要必填參數的配方 (如 `:octagram`), 不能無參自動納入, 降級爲待確認提示
            if !命中列.is_empty() {
                let 全部命中: Vec<String> = 命中列.iter().map(|(引用, _)| 引用.clone()).collect();
                return 依賴解析狀態::約定猜測(全部命中);
            }
        }

        // 顯式 provides 未命中時, 嘗試按命名約定給出猜測候選 (不可靠, 一律標記爲約定猜測)
        let 目標名 = 規範化名稱(資產.約定比較名());
        let mut 猜測 = Vec::new();
        for (引用, 規範標識, 規範倉庫) in &self.約定候選集 {
            let 命中 = 規範標識 == &目標名 || 規範倉庫.as_deref() == Some(目標名.as_str());
            if 命中 && !猜測.contains(引用) {
                猜測.push(引用.clone());
            }
        }
        if !猜測.is_empty() {
            return 依賴解析狀態::約定猜測(猜測);
        }

        依賴解析狀態::未找到
    }
}

fn 是內置opencc配置(文件名: &str) -> bool {
    let 檔名 = Path::new(文件名)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(文件名);
    OPENCC_內置配置
        .iter()
        .any(|內置| 內置.eq_ignore_ascii_case(檔名))
}

fn 記錄引用(
    引用表: &mut BTreeMap<資產標識, Vec<String>>, 資產: 資產標識, 來源證據: String
) {
    let 列表 = 引用表.entry(資產).or_default();
    if !列表.contains(&來源證據) {
        列表.push(來源證據);
    }
}

/// 解析 `__include` / `__patch` 字符串中的跨文件配置引用 (如 `default:/...`, `luna_pinyin.schema:/...`)
/// - 跳過以 `?` 結尾的可選引用 (Rime 語法: 目標不存在時靜默忽略, 不屬硬依賴)
/// - 跳過 `*.custom` 用家個人補丁文件引用 (非外部配方包提供)
fn 解析跨文件引用(值: &str) -> Option<資產標識> {
    let 文本 = 值.trim();
    if 文本.is_empty() || 文本.starts_with(':') || 文本.ends_with('?') {
        return None;
    }
    let (前綴, 剩餘) = 文本.split_once(':')?;
    // 排除 URL 協議或非配置引用 (Rime 跨文件引用格式爲 `<config>:/path` 或 `<config>:path`)
    if 剩餘.starts_with("//") {
        return None;
    }
    let 配置名 = 前綴.trim();
    if 配置名.is_empty()
        || 配置名.contains('/')
        || 配置名.contains('\\')
        || 配置名.ends_with(".custom")
    {
        return None;
    }
    if let Some(方案名) = 配置名.strip_suffix(".schema") {
        if !方案名.is_empty() {
            return Some(資產標識::方案(方案名.to_string()));
        }
    }
    Some(資產標識::配置(配置名.to_string()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum 掃描模式 {
    /// `*.schema.yaml`: 同時提取跨文件 `__include`/`__patch` 與運行時資源 (`grammar.language`, `opencc_config`)
    方案文件,
    /// 普通頂層 `*.yaml` 配置片段庫: 僅提取跨文件 `__include`/`__patch`
    配置片段,
}

fn 遞歸掃描yaml通用引用(
    節點: &Yaml,
    文件名: &str,
    模式: 掃描模式,
    引用表: &mut BTreeMap<資產標識, Vec<String>>,
) {
    match 節點 {
        Yaml::Hash(映射) => {
            for (紐, 值) in 映射 {
                let Some(紐名) = 紐.as_str() else {
                    遞歸掃描yaml通用引用(值, 文件名, 模式, 引用表);
                    continue;
                };
                match 紐名 {
                    "__include" | "__patch" => match 值 {
                        Yaml::String(s) => {
                            if let Some(資產) = 解析跨文件引用(s) {
                                記錄引用(引用表, 資產, format!("{文件名} ({紐名}: {s})"));
                            }
                        }
                        Yaml::Array(項列) => {
                            for 項 in 項列 {
                                if let Some(s) = 項.as_str() {
                                    if let Some(資產) = 解析跨文件引用(s) {
                                        記錄引用(
                                            引用表,
                                            資產,
                                            format!("{文件名} ({紐名}: {s})"),
                                        );
                                    }
                                } else {
                                    遞歸掃描yaml通用引用(項, 文件名, 模式, 引用表);
                                }
                            }
                        }
                        _ => 遞歸掃描yaml通用引用(值, 文件名, 模式, 引用表),
                    },
                    "opencc_config" if 模式 == 掃描模式::方案文件 => {
                        if let Some(s) = 值.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                            if !是內置opencc配置(s) {
                                let 檔名 = Path::new(s)
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or(s);
                                記錄引用(
                                    引用表,
                                    資產標識::OpenCC配置(檔名.to_string()),
                                    format!("{文件名} (opencc_config)"),
                                );
                            }
                        }
                    }
                    "grammar" if 模式 == 掃描模式::方案文件 => {
                        if let Some(grammar_map) = 值.as_hash() {
                            if let Some(語言) = grammar_map
                                .get(&Yaml::String("language".to_string()))
                                .and_then(Yaml::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                記錄引用(
                                    引用表,
                                    資產標識::語言模型(語言.to_string()),
                                    format!("{文件名} (grammar.language)"),
                                );
                            }
                        }
                        遞歸掃描yaml通用引用(值, 文件名, 模式, 引用表);
                    }
                    _ => 遞歸掃描yaml通用引用(值, 文件名, 模式, 引用表),
                }
            }
        }
        Yaml::Array(列) => {
            for 項 in 列 {
                遞歸掃描yaml通用引用(項, 文件名, 模式, 引用表);
            }
        }
        _ => {}
    }
}

fn 掃描方案文件(
    路徑: &Path,
    文件名: &str,
    方案文件名標識: &str,
    引用表: &mut BTreeMap<資產標識, Vec<String>>,
) {
    let 原文 = match fs::read_to_string(路徑) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("讀取方案文件失敗, 已跳過 {}: {}", 路徑.display(), e);
            return;
        }
    };
    let 文檔列表 = match YamlLoader::load_from_str(&原文) {
        Ok(docs) => docs,
        Err(e) => {
            log::warn!("解析方案 YAML 失敗, 已跳過 {}: {}", 路徑.display(), e);
            return;
        }
    };

    for 文檔 in &文檔列表 {
        if let Some(根映射) = 文檔.as_hash() {
            // 1. 校驗 schema.schema_id 與文件名一致性, 並提取 schema.dependencies (外部方案依賴)
            if let Some(schema節點) = 根映射
                .get(&Yaml::String("schema".to_string()))
                .and_then(Yaml::as_hash)
            {
                if let Some(id) = schema節點
                    .get(&Yaml::String("schema_id".to_string()))
                    .and_then(Yaml::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if id != 方案文件名標識 {
                        log::debug!(
                            "方案文件 {} 內部的 schema_id [{}] 與文件名不一致, 以文件名 [{}] 登記資產",
                            文件名,
                            id,
                            方案文件名標識
                        );
                    }
                }
                if let Some(依賴列) = schema節點
                    .get(&Yaml::String("dependencies".to_string()))
                    .and_then(Yaml::as_vec)
                {
                    for 項 in 依賴列 {
                        if let Some(dep_id) = 項.as_str().map(str::trim).filter(|s| !s.is_empty())
                        {
                            記錄引用(
                                引用表,
                                資產標識::方案(dep_id.to_string()),
                                format!("{文件名} (schema.dependencies)"),
                            );
                        }
                    }
                }
            }

            // 2. translator / *_translator / reverse_lookup 等頂層組件中的 dictionary 欄位
            for (紐, 值) in 根映射 {
                let Some(紐名) = 紐.as_str() else {
                    continue;
                };
                if 紐名 == "translator"
                    || 紐名.ends_with("_translator")
                    || 紐名 == "reverse_lookup"
                    || 紐名.ends_with("_lookup")
                {
                    if let Some(子映射) = 值.as_hash() {
                        if let Some(詞典名) = 子映射
                            .get(&Yaml::String("dictionary".to_string()))
                            .and_then(Yaml::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            記錄引用(
                                引用表,
                                資產標識::韻書(詞典名.to_string()),
                                format!("{文件名} ({紐名}.dictionary)"),
                            );
                        }
                    }
                }
            }
        }

        // 3. 通用引用: __include / __patch / opencc_config / grammar.language
        遞歸掃描yaml通用引用(文檔, 文件名, 掃描模式::方案文件, 引用表);
    }
}

/// 僅讀取 `*.dict.yaml` 的 YAML 頭部 (遇見單獨成行的 `...` 或達到字節上限即停止)
fn 讀取詞典頭部(路徑: &Path) -> anyhow::Result<String> {
    let 文件 = File::open(路徑).with_context(|| format!("無法打開韻書文件: {}", 路徑.display()))?;
    let mut 讀取器 = BufReader::new(文件);
    let mut 頭部 = String::new();
    let mut 行緩衝 = String::new();
    let mut 已讀字節 = 0usize;

    loop {
        行緩衝.clear();
        let 字節數 = 讀取器.read_line(&mut 行緩衝)?;
        if 字節數 == 0 {
            break;
        }
        let 去空白 = 行緩衝.trim();
        if 去空白 == "..." {
            break;
        }
        已讀字節 += 字節數;
        if 已讀字節 > 詞典頭部最大字節數 {
            log::debug!(
                "韻書頭部超過 {} 字節上限, 截斷解析: {}",
                詞典頭部最大字節數,
                路徑.display()
            );
            break;
        }
        頭部.push_str(&行緩衝);
    }
    Ok(頭部)
}

fn 掃描詞典文件(
    路徑: &Path,
    文件名: &str,
    詞典文件名標識: &str,
    引用表: &mut BTreeMap<資產標識, Vec<String>>,
) {
    let 頭部文本 = match 讀取詞典頭部(路徑) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("讀取韻書頭部失敗, 已跳過 {}: {}", 路徑.display(), e);
            return;
        }
    };
    let 文檔列表 = match YamlLoader::load_from_str(&頭部文本) {
        Ok(docs) => docs,
        Err(e) => {
            log::warn!("解析韻書頭部 YAML 失敗, 已跳過 {}: {}", 路徑.display(), e);
            return;
        }
    };

    for 文檔 in &文檔列表 {
        let Some(根映射) = 文檔.as_hash() else {
            continue;
        };
        if let Some(詞典名) = 根映射
            .get(&Yaml::String("name".to_string()))
            .and_then(Yaml::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if 詞典名 != 詞典文件名標識 {
                log::debug!(
                    "韻書文件 {} 內部的 name [{}] 與文件名不一致, 以文件名 [{}] 登記資產",
                    文件名,
                    詞典名,
                    詞典文件名標識
                );
            }
        }
        if let Some(導入列) = 根映射
            .get(&Yaml::String("import_tables".to_string()))
            .and_then(Yaml::as_vec)
        {
            for 項 in 導入列 {
                if let Some(表名) = 項.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    記錄引用(
                        引用表,
                        資產標識::韻書(表名.to_string()),
                        format!("{文件名} (import_tables)"),
                    );
                }
            }
        }
        if 根映射
            .get(&Yaml::String("use_preset_vocabulary".to_string()))
            .and_then(Yaml::as_bool)
            == Some(true)
        {
            記錄引用(
                引用表,
                資產標識::預設詞彙表,
                format!("{文件名} (use_preset_vocabulary)"),
            );
        }
    }
}

fn 掃描普通配置文件(
    路徑: &Path,
    文件名: &str,
    引用表: &mut BTreeMap<資產標識, Vec<String>>,
) {
    let 原文 = match fs::read_to_string(路徑) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("讀取配置文件失敗, 已跳過 {}: {}", 路徑.display(), e);
            return;
        }
    };
    let 文檔列表 = match YamlLoader::load_from_str(&原文) {
        Ok(docs) => docs,
        Err(e) => {
            log::warn!("解析配置 YAML 失敗, 已跳過 {}: {}", 路徑.display(), e);
            return;
        }
    };
    // 普通頂層配置片段庫 (如 grammar.yaml, emoji_suggestion.yaml) 常並列多種可選變體供他方按需 __include,
    // 僅提取其跨文件 __include / __patch, 不將變體內的 grammar.language / opencc_config 視爲必選硬依賴
    for 文檔 in &文檔列表 {
        遞歸掃描yaml通用引用(文檔, 文件名, 掃描模式::配置片段, 引用表);
    }
}

/// 嘗試從目錄內首個 `*.schema.yaml` 讀取 `schema.name` 作爲默認顯示名稱
pub fn 探測目錄方案名稱(目錄: &Path) -> Option<String> {
    if !目錄.is_dir() {
        return None;
    }
    let mut 方案文件列: Vec<std::path::PathBuf> = fs::read_dir(目錄)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.ends_with(".schema.yaml") && !n.starts_with('.'))
        })
        .collect();
    方案文件列.sort();
    for 路徑 in 方案文件列 {
        let Ok(原文) = fs::read_to_string(&路徑) else {
            continue;
        };
        let Ok(文檔列) = YamlLoader::load_from_str(&原文) else {
            continue;
        };
        for 文檔 in &文檔列 {
            if let Some(名稱) = 文檔
                .as_hash()
                .and_then(|m| m.get(&Yaml::String("schema".to_string())))
                .and_then(Yaml::as_hash)
                .and_then(|s| s.get(&Yaml::String("name".to_string())))
                .and_then(Yaml::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(名稱.to_string());
            }
        }
    }
    None
}

/// 掃描指定配方包目錄下的全部 YAML 與運行時資產, 提取自有資產與外部缺失引用
pub fn 掃描目錄資產(目錄: &Path) -> anyhow::Result<目錄掃描結果> {
    if !目錄.is_dir() {
        return Ok(目錄掃描結果::default());
    }

    let mut 探測方案 = Vec::new();
    let mut 探測韻書 = Vec::new();
    let mut 自有資產 = BTreeSet::new();
    let mut 全部引用: BTreeMap<資產標識, Vec<String>> = BTreeMap::new();

    // 收集並按文件名排序, 保證掃描結果穩定可重現
    let mut 條目列 = Vec::new();
    for 條目結果 in
        fs::read_dir(目錄).with_context(|| format!("無法讀取配方包目錄: {}", 目錄.display()))?
    {
        let 條目 = 條目結果?;
        let Ok(文件名) = 條目.file_name().into_string() else {
            continue;
        };
        if 文件名.starts_with('.') {
            continue;
        }
        條目列.push((文件名, 條目.path(), 條目.file_type()?));
    }
    條目列.sort_by(|a, b| a.0.cmp(&b.0));

    // 第一輪: 盤點自有資產並掃描各類 YAML 引用
    for (文件名, 路徑, 類型) in &條目列 {
        if 類型.is_dir() {
            if 文件名 == "opencc" {
                if let Ok(子項列) = fs::read_dir(路徑) {
                    for 子項 in 子項列.flatten() {
                        if let Ok(子名) = 子項.file_name().into_string() {
                            if !子名.starts_with('.') && 子名.ends_with(".json") {
                                自有資產.insert(資產標識::OpenCC配置(子名));
                            }
                        }
                    }
                }
            }
            continue;
        }
        if !類型.is_file() {
            continue;
        }

        if 文件名 == "essay.txt" {
            自有資產.insert(資產標識::預設詞彙表);
            continue;
        }
        if let Some(模型名) = 文件名.strip_suffix(".gram") {
            if !模型名.is_empty() {
                自有資產.insert(資產標識::語言模型(模型名.to_string()));
            }
            continue;
        }
        if !文件名.ends_with(".yaml")
            || 文件名.ends_with(".custom.yaml")
            || 文件名.ends_with(".recipe.yaml")
        {
            continue;
        }

        if let Some(方案名) = 文件名.strip_suffix(".schema.yaml") {
            if !方案名.is_empty() {
                探測方案.push(方案名.to_string());
                自有資產.insert(資產標識::方案(方案名.to_string()));
                掃描方案文件(路徑, 文件名, 方案名, &mut 全部引用);
            }
        } else if let Some(詞典名) = 文件名.strip_suffix(".dict.yaml") {
            if !詞典名.is_empty() {
                探測韻書.push(詞典名.to_string());
                自有資產.insert(資產標識::韻書(詞典名.to_string()));
                掃描詞典文件(路徑, 文件名, 詞典名, &mut 全部引用);
            }
        } else if let Some(配置名) = 文件名.strip_suffix(".yaml") {
            if !配置名.is_empty() {
                自有資產.insert(資產標識::配置(配置名.to_string()));
                掃描普通配置文件(路徑, 文件名, &mut 全部引用);
            }
        }
    }

    // 第二輪: 扣除自有資產, 僅保留真正的外部缺失引用
    let 外部引用 = 全部引用
        .into_iter()
        .filter(|(資產, _)| !自有資產.contains(資產))
        .collect();

    Ok(目錄掃描結果 {
        探測方案,
        探測韻書,
        自有資產,
        外部引用,
    })
}

/// 掃描目標目錄並結合生效名錄解析外部依賴
pub fn 分析目錄依賴(
    目錄: &Path, 名錄: &配方名錄
) -> anyhow::Result<依賴分析報告> {
    按已提供資產分析目錄依賴(目錄, 名錄, &BTreeSet::new())
}

/// 掃描目標目錄並結合生效名錄解析外部依賴, 同時扣除 `已提供資產` (如同一命令中已計劃安裝的配方)
pub fn 按已提供資產分析目錄依賴(
    目錄: &Path,
    名錄: &配方名錄,
    已提供資產: &BTreeSet<資產標識>,
) -> anyhow::Result<依賴分析報告> {
    按緩存與已提供資產分析目錄依賴(目錄, 名錄, None, 已提供資產)
}

/// 掃描目標目錄並結合生效名錄與本地 `pkg/` 緩存倉庫實時掃描結果解析外部依賴,
/// 同時扣除 `已提供資產`
pub fn 按緩存與已提供資產分析目錄依賴(
    目錄: &Path,
    名錄: &配方名錄,
    下載場地: Option<&Path>,
    已提供資產: &BTreeSet<資產標識>,
) -> anyhow::Result<依賴分析報告> {
    let 掃描 = 掃描目錄資產(目錄)?;
    let 索引 = 名錄資產索引::從名錄與緩存構建(名錄, 下載場地);

    let mut 外部依賴 = Vec::new();
    for (資產, 來源列表) in 掃描.外部引用 {
        if 已提供資產.contains(&資產) {
            continue;
        }
        let 解析狀態 = 索引.解析資產(&資產);
        外部依賴.push(外部依賴項 {
            資產,
            來源列表,
            解析狀態,
        });
    }

    Ok(依賴分析報告 {
        探測方案: 掃描.探測方案,
        探測韻書: 掃描.探測韻書,
        自有資產: 掃描.自有資產,
        外部依賴,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::assert_ok;

    #[test]
    fn 測試掃描目錄與內置名錄唯一命中() {
        let 臨時 = tempfile::tempdir().unwrap();
        // 模擬一個第三方雙拼方案倉庫: 引用 default/punctuation/symbols, luna_pinyin 方案與詞典, 以及自帶詞典引用 essay
        fs::write(
            臨時.path().join("my_sp.schema.yaml"),
            r#"
schema:
  schema_id: my_sp
  name: 自訂雙拼
  dependencies:
    - stroke

switches:
  - name: simplification
    reset: 0

engine:
  translators:
    - table_translator

speller:
  algebra:
    __include: luna_pinyin.schema:/speller/algebra

translator:
  dictionary: my_sp

reverse_lookup:
  dictionary: stroke

punctuator:
  import_preset: default
  __include: punctuation:/full_shape

key_binder:
  __include: default:/key_binder

simplifier:
  opencc_config: s2t.json

emoji_suggestion:
  opencc_config: emoji.json
"#,
        )
        .unwrap();

        fs::write(
            臨時.path().join("my_sp.dict.yaml"),
            "---\nname: my_sp\nversion: \"1.0\"\nuse_preset_vocabulary: true\nimport_tables:\n  - luna_pinyin\n...\n測試\tce shi\t100\n",
        )
        .unwrap();

        let 名錄 = 配方名錄::內置默認();
        let 報告 = assert_ok!(分析目錄依賴(臨時.path(), &名錄));

        assert_eq!(報告.探測方案, vec!["my_sp"]);
        assert_eq!(報告.探測韻書, vec!["my_sp"]);
        // 自帶 my_sp 與 OpenCC 內置 s2t.json 均不應被當作外部缺失依賴
        assert!(!報告
            .外部依賴
            .iter()
            .any(|x| x.資產 == 資產標識::韻書("my_sp".into())));
        assert!(!報告
            .外部依賴
            .iter()
            .any(|x| x.資產 == 資產標識::OpenCC配置("s2t.json".into())));

        // 全部外部依賴應均爲唯一可信命中
        assert!(
            報告.可自主解析(),
            "外部依賴應全部唯一命中: {:?}",
            報告.外部依賴
        );
        let 命中配方 = 報告.唯一命中配方列表();
        assert!(命中配方.contains(&"prelude".to_string()));
        assert!(命中配方.contains(&"essay".to_string()));
        assert!(命中配方.contains(&"luna-pinyin".to_string()));
        assert!(命中配方.contains(&"stroke".to_string()));
        assert!(命中配方.contains(&"emoji".to_string()));
    }

    #[test]
    fn 測試四態解析_重名歧義與約定猜測與未找到() {
        let 臨時 = tempfile::tempdir().unwrap();
        fs::write(
            臨時.path().join("custom.schema.yaml"),
            r#"
schema:
  schema_id: custom
  dependencies:
    - dup_schema
    - foo_bar
    - totally_unknown
"#,
        )
        .unwrap();

        let 自定義名錄 = assert_ok!(配方名錄::從文本解析(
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

        let 報告 = assert_ok!(分析目錄依賴(臨時.path(), &自定義名錄));
        assert!(!報告.可自主解析());
        assert_eq!(報告.需確認項列表().len(), 3);

        let 查找狀態 = |資產: 資產標識| {
            報告
                .外部依賴
                .iter()
                .find(|x| x.資產 == 資產)
                .map(|x| x.解析狀態.clone())
                .unwrap()
        };

        assert_eq!(
            查找狀態(資產標識::方案("dup_schema".into())),
            依賴解析狀態::重名歧義(vec!["pkg-a".into(), "pkg-b".into()])
        );
        assert_eq!(
            查找狀態(資產標識::方案("foo_bar".into())),
            依賴解析狀態::約定猜測(vec!["foo-bar".into()])
        );
        assert_eq!(
            查找狀態(資產標識::方案("totally_unknown".into())),
            依賴解析狀態::未找到
        );
    }

    #[test]
    fn 測試帶必填參數配方不靜默無參納入與語言模型數據包唯一命中() {
        let 臨時 = tempfile::tempdir().unwrap();
        fs::write(
            臨時.path().join("gram_user.schema.yaml"),
            r#"
schema:
  schema_id: gram_user
grammar:
  language: zh-hant-t-essay-bgw
"#,
        )
        .unwrap();

        // 1. 內置名錄已將 octagram-hant 拆爲獨立無參數據包, 可直接唯一命中
        let 內置名錄 = 配方名錄::內置默認();
        let 內置報告 = assert_ok!(分析目錄依賴(臨時.path(), &內置名錄));
        assert!(內置報告.可自主解析());
        assert_eq!(內置報告.唯一命中配方列表(), vec!["octagram-hant"]);

        // 2. 若名錄中僅有帶必填參數的配方提供該資產, 絕不靜默無參納入
        let 帶參名錄 = assert_ok!(配方名錄::從文本解析(
            r#"
[recipes.param-only]
provides = ["gram:zh-hant-t-essay-bgw"]
[recipes.param-only.params]
schema = { required = true }
"#
        ));
        let 帶參報告 = assert_ok!(分析目錄依賴(臨時.path(), &帶參名錄));
        assert!(!帶參報告.可自主解析());
        assert_eq!(
            帶參報告.外部依賴[0].解析狀態,
            依賴解析狀態::約定猜測(vec![":param-only".into()])
        );
    }

    #[test]
    fn 測試詞典頭部截斷不解析正文無效yaml() {
        let 臨時 = tempfile::tempdir().unwrap();
        // 正文包含大量非 YAML 語法行 (如冒號, 製表符), 截斷讀取應完全忽略正文
        fs::write(
            臨時.path().join("big.dict.yaml"),
            "---\nname: big\nuse_preset_vocabulary: true\n...\n:非法:yaml:行\tfoo\t100\n[未閉合\tbar\t50\n",
        )
        .unwrap();

        let 名錄 = 配方名錄::內置默認();
        let 報告 = assert_ok!(分析目錄依賴(臨時.path(), &名錄));
        assert!(報告.可自主解析());
        assert_eq!(報告.唯一命中配方列表(), vec!["essay"]);
    }

    #[test]
    fn 測試跳過可選引用與custom個人補丁引用() {
        let 臨時 = tempfile::tempdir().unwrap();
        fs::write(
            臨時.path().join("combo_jyutping.schema.yaml"),
            r#"
schema:
  schema_id: combo_jyutping
__patch:
  - combo_jyutping.custom:/patch?
  - optional_extra:/patch?
  - user_override.custom:/patch
  - default:/key_binder
"#,
        )
        .unwrap();

        let 名錄 = 配方名錄::內置默認();
        let 報告 = assert_ok!(分析目錄依賴(臨時.path(), &名錄));
        assert!(報告.可自主解析());
        assert_eq!(報告.唯一命中配方列表(), vec!["prelude"]);
    }

    #[test]
    fn 測試普通配置片段庫不將多變體語言模型誤判爲必選依賴() {
        let 臨時 = tempfile::tempdir().unwrap();
        // 模擬 lotem/rime-octagram-data 的 grammar.yaml: 並列 hant / hans / hant_char / hans_char 四套變體
        fs::write(
            臨時.path().join("grammar.yaml"),
            r#"
hant:
  grammar:
    language: zh-hant-t-essay-bgw
hans:
  grammar:
    language: zh-hans-t-essay-bgw
hant_char:
  grammar:
    language: zh-hant-t-essay-bgc
hans_char:
  grammar:
    language: zh-hans-t-essay-bgc
"#,
        )
        .unwrap();

        let 名錄 = 配方名錄::內置默認();
        let 報告 = assert_ok!(分析目錄依賴(臨時.path(), &名錄));
        assert!(
            報告.外部依賴.is_empty(),
            "配置片段庫不應將可選變體的 grammar.language 誤報爲硬依賴: {:?}",
            報告.外部依賴
        );
    }
}
