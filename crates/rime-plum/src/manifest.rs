use anyhow::{anyhow, bail, Context};
use indexmap::IndexMap;
use lazy_static::lazy_static;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::analyze::{
    依賴確認回調, 依賴確認決定, 待確認依賴請求, 按緩存與已提供資產分析目錄依賴, 格式化未決依賴摘要,
};
use crate::{展開家目錄, 工作場地};

const 內置名錄原文: &str = include_str!("default_catalog.toml");

lazy_static! {
    /// 僅匹配單純標識符佔位符 `{param}`, 不干擾 YAML 行內映射 `{k: v}`
    static ref 佔位符正則: Regex =
        Regex::new(r"\{([A-Za-z0-9_\-\u{4E00}-\u{9FFF}]+)\}").expect("佔位符正則表達式有效");
}

pub(crate) fn 跳過盤符前綴偏移(文本: &str) -> usize {
    let bytes = 文本.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
    {
        2
    } else {
        0
    }
}

/// 判斷引用文本是否顯式指向本地文件系統路徑 (`.`, `./...`, `../...`, `/...`, `~...`, `C:\...`)
pub fn 是本地路徑引用(文本: &str) -> bool {
    let t = 文本.trim();
    t == "."
        || t == ".."
        || t.starts_with("./")
        || t.starts_with(".\\")
        || t.starts_with("../")
        || t.starts_with("..\\")
        || t.starts_with('/')
        || t.starts_with('\\')
        || t == "~"
        || t.starts_with("~/")
        || t.starts_with("~\\")
        || 跳過盤符前綴偏移(t) > 0
}

/// 判斷字符串是否爲合法的配方參數紐 (`[A-Za-z0-9_\-\u{4E00}-\u{9FFF}]+`, 與佔位符規則一致)
fn 是合法參數紐(紐: &str) -> bool {
    !紐.is_empty()
        && 紐.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || c == '_'
                || c == '-'
                || ('\u{4E00}'..='\u{9FFF}').contains(&c)
        })
}

/// 若詞元爲 `紐=值` 形式的配方參數賦值 (紐須爲純參數標識符, 不含路徑或冒號), 返回 `(紐, 值)`
pub fn 解析參數賦值(詞: &str) -> Option<(&str, &str)> {
    let (紐, 值) = 詞.split_once('=')?;
    if 是合法參數紐(紐) {
        Some((紐, 值))
    } else {
        None
    }
}

/// 解析命令行包安裝詞元序列 (如 `:octagram schema=luna_pinyin variant=hans`) 爲有序處方步驟:
/// - 配方引用後緊跟的 `紐=值` 詞元自動歸屬於前一個配方;
/// - 零參數或全部爲 `紐=值` 時, 若當前目錄存在 `recipe.toml`, 自動歸屬當前目錄 `.`;
/// - 參數出現在目標配方之前或同一配方重複賦值時報錯防呆.
pub fn 解析安裝參數(
    參數列表: &[String],
    當前目錄: Option<&Path>,
) -> anyhow::Result<Vec<處方步驟>> {
    let 當前目錄有配方 = || 當前目錄.is_some_and(|dir| dir.join("recipe.toml").is_file());

    if 參數列表.is_empty() {
        if 當前目錄有配方() {
            return Ok(vec![處方步驟::簡寫配方(".".into())]);
        }
        bail!("當前目錄未找到 recipe.toml, 請指定要處理的配方引用 (如 :preset, luna-pinyin 或 .)");
    }

    if 參數列表.iter().all(|詞| 解析參數賦值(詞).is_some()) {
        if !當前目錄有配方() {
            bail!(
                "參數 [{}] 之前未指定目標配方, 且當前目錄未找到 recipe.toml",
                參數列表[0]
            );
        }
        let mut 參數表 = BTreeMap::new();
        for 詞 in 參數列表 {
            let (紐, 值) = 解析參數賦值(詞).expect("已確認全部爲參數賦值");
            if 參數表.contains_key(紐) {
                bail!("配方 [.] 重複指定了參數: {}", 紐);
            }
            參數表.insert(紐.to_string(), 值.to_string());
        }
        return Ok(vec![處方步驟::調用配方(配方調用 {
            recipe: ".".into(),
            params: 參數表,
        })]);
    }

    let mut 調用列表: Vec<配方調用> = Vec::new();
    for 詞 in 參數列表 {
        if let Some((紐, 值)) = 解析參數賦值(詞) {
            let Some(當前調用) = 調用列表.last_mut() else {
                let 示例配方 = 參數列表
                    .iter()
                    .find(|s| 解析參數賦值(s).is_none())
                    .map(String::as_str)
                    .unwrap_or(":octagram");
                bail!(
                    "參數 [{}] 須緊跟在目標配方之後 (例如: {} {})",
                    詞,
                    示例配方,
                    詞
                );
            };
            if 當前調用.params.contains_key(紐) {
                bail!("配方 [{}] 重複指定了參數: {}", 當前調用.recipe, 紐);
            }
            當前調用.params.insert(紐.to_string(), 值.to_string());
        } else {
            if 詞.trim().is_empty() {
                bail!("配方引用不能爲空");
            }
            調用列表.push(配方調用 {
                recipe: 詞.clone(),
                params: BTreeMap::new(),
            });
        }
    }

    Ok(調用列表
        .into_iter()
        .map(|調用| {
            if 調用.params.is_empty() {
                處方步驟::簡寫配方(調用.recipe)
            } else {
                處方步驟::調用配方(調用)
            }
        })
        .collect())
}

fn 校驗子配方名稱(原始: &str, 倉庫: &str, 名稱: &str) -> anyhow::Result<()> {
    // 針對東風破舊式冒號行內傳參 (如 emoji:customize:schema=luna_pinyin) 給出友好遷移提示
    if let Some((前段, 參數段)) = 名稱.split_once(':') {
        if 參數段.contains('=') {
            let 建議目標 = if 倉庫.is_empty() {
                format!(":{前段}")
            } else {
                format!("{倉庫}:{前段}")
            };
            bail!(
                "配方引用 [{}] 不支持冒號行內傳參, 請以空格分隔寫在配方之後 (例如: {} {})",
                原始,
                建議目標,
                參數段.replace(',', " ")
            );
        }
    }
    if 名稱.contains('=') {
        let 空格參數 = 名稱.replace(',', " ");
        if 倉庫.is_empty() {
            bail!(
                "無效的配方引用 [{}]: 參數須緊跟在目標配方之後, 以空格分隔 (例如: . {} 或 :配方名 {})",
                原始,
                空格參數,
                空格參數
            );
        }
        bail!(
            "配方引用 [{}] 不支持冒號行內傳參, 請以空格分隔寫在配方之後 (例如: {} {})",
            原始,
            倉庫,
            空格參數
        );
    }
    if 名稱.contains(':') || 名稱.contains('\\') {
        bail!("無效的子配方名稱 [{}]: 不得包含反斜槓或額外冒號", 原始);
    }
    if 名稱.starts_with('/') || 名稱.ends_with('/') {
        bail!(
            "無效的子配方名稱 [{}]: 必須使用倉庫內相對路徑 (不得以 `/` 開頭或結尾)",
            原始
        );
    }
    for 段 in 名稱.split('/') {
        if 段.is_empty() || 段 == "." || 段 == ".." {
            bail!(
                "無效的子配方名稱 [{}]: 不得包含空路徑段, `.` 或父目錄引用 `..`",
                原始
            );
        }
    }
    Ok(())
}

/// 解析後的配方引用 (`[repo]:<name>` 統一語法, 支持倉庫相對子路徑如 `others/recipes/full`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum 配方引用 {
    /// 僅查當前生效名錄或本地配方文件 `<name>.recipe.toml` (如 `:preset`, `:extra`, `:others/recipes/full`)
    名錄配方(String),
    /// 指定倉庫或本地目錄內的命名子配方/名錄條目 (如 `rime/plum:extra`, `emoji:customize`, `iDvel/rime-ice:others/recipes/full`, `.:extra`)
    倉庫子配方 { 倉庫: String, 名稱: String },
    /// 普通配方簡寫, 完整配方名片或本地路徑 (如 `prelude`, `lotem/rime-octagram-data@hant`, `.`, `./my-pkg`)
    名稱或倉庫(String),
}

impl 配方引用 {
    /// 解析 `[repo]:<name>`, 名錄簡寫, 本地路徑或完整配方名片
    pub fn 解析(原始: &str) -> anyhow::Result<Self> {
        let 文本 = 原始.trim();
        if 文本.is_empty() {
            bail!("配方引用不能爲空");
        }
        let 起始偏移 = 跳過盤符前綴偏移(文本);
        if let Some(相對位置) = 文本[起始偏移..].find(':') {
            let 冒號位置 = 起始偏移 + 相對位置;
            let 倉庫 = 文本[..冒號位置].trim();
            let 名稱 = 文本[冒號位置 + 1..].trim();
            if 名稱.is_empty() {
                bail!("無效的配方引用 [{}]: 冒號後缺少配方名", 原始);
            }
            校驗子配方名稱(原始, 倉庫, 名稱)?;
            if 倉庫.is_empty() {
                Ok(Self::名錄配方(名稱.to_string()))
            } else {
                Ok(Self::倉庫子配方 {
                    倉庫: 倉庫.to_string(),
                    名稱: 名稱.to_string(),
                })
            }
        } else {
            Ok(Self::名稱或倉庫(文本.to_string()))
        }
    }
}

/// 配方依賴項: 支持簡寫字符串或帶參數的結構化配方調用
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum 配方依賴 {
    /// 簡寫配方引用 (如 "prelude", ":preset", "lotem/rime-octagram-data@{variant}")
    簡寫(String),
    /// 帶參數的配方調用 (如 { recipe = "emoji:customize", params = { schema = "{schema}" } })
    調用(配方調用),
}

impl From<&str> for 配方依賴 {
    fn from(s: &str) -> Self {
        Self::簡寫(s.to_string())
    }
}

impl From<String> for 配方依賴 {
    fn from(s: String) -> Self {
        Self::簡寫(s)
    }
}

impl 配方依賴 {
    /// 將依賴中的字符串字段按參數表展開 `{param}` 佔位符
    pub fn 展開佔位符(&self, 參數表: &BTreeMap<String, String>) -> anyhow::Result<Self> {
        match self {
            Self::簡寫(s) => Ok(Self::簡寫(展開佔位符(s, 參數表)?)),
            Self::調用(調用) => Ok(Self::調用(調用.展開佔位符(參數表)?)),
        }
    }

    /// 轉換爲可交由展開器執行的 `處方步驟`
    pub fn 轉爲處方步驟(self) -> 處方步驟 {
        match self {
            Self::簡寫(s) => 處方步驟::簡寫配方(s),
            Self::調用(調用) => 處方步驟::調用配方(調用),
        }
    }
}

/// 處方或配方中的單條有序步驟, 與 `rime` 原子子命令一一對應
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum 處方步驟 {
    /// 簡寫配方引用 (如 "prelude", "lotem/rime-octagram-data@hant", ":preset", "rime/plum:extra")
    簡寫配方(String),
    /// 帶參數的配方調用 (如 { recipe = "octagram", params = { schema = "luna_pinyin" } })
    調用配方(配方調用),
    /// 加入輸入方案列表 (對應 `rime add`)
    加入方案(加入方案步驟),
    /// 配置補丁 (對應 `rime patch`)
    配置補丁(配置補丁步驟),
    /// 選擇當前輸入方案 (對應 `rime select`)
    選擇方案(選擇方案步驟),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 配方調用 {
    pub recipe: String,
    #[serde(default)]
    pub params: BTreeMap<String, String>,
}

impl 配方調用 {
    /// 將配方引用與參數表中的所有字符串按參數表展開 `{param}` 佔位符
    pub fn 展開佔位符(&self, 參數表: &BTreeMap<String, String>) -> anyhow::Result<Self> {
        let mut 展開參數 = BTreeMap::new();
        for (紐, 值) in &self.params {
            展開參數.insert(紐.clone(), 展開佔位符(值, 參數表)?);
        }
        Ok(Self {
            recipe: 展開佔位符(&self.recipe, 參數表)?,
            params: 展開參數,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 加入方案步驟 {
    pub add: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 配置補丁步驟 {
    pub patch: 補丁定義,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 補丁定義 {
    pub config: String,
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 選擇方案步驟 {
    pub select: String,
}

impl 處方步驟 {
    /// 將步驟中的所有字符串字段按參數表展開 `{param}` 佔位符
    pub fn 展開佔位符(&self, 參數表: &BTreeMap<String, String>) -> anyhow::Result<Self> {
        match self {
            Self::簡寫配方(s) => Ok(Self::簡寫配方(展開佔位符(s, 參數表)?)),
            Self::調用配方(調用) => Ok(Self::調用配方(調用.展開佔位符(參數表)?)),
            Self::加入方案(步驟) => {
                let mut 展開方案 = Vec::with_capacity(步驟.add.len());
                for 方案 in &步驟.add {
                    展開方案.push(展開佔位符(方案, 參數表)?);
                }
                Ok(Self::加入方案(加入方案步驟 { add: 展開方案 }))
            }
            Self::配置補丁(步驟) => Ok(Self::配置補丁(配置補丁步驟 {
                patch: 補丁定義 {
                    config: 展開佔位符(&步驟.patch.config, 參數表)?,
                    key: 展開佔位符(&步驟.patch.key, 參數表)?,
                    value: 展開佔位符(&步驟.patch.value, 參數表)?,
                },
            })),
            Self::選擇方案(步驟) => Ok(Self::選擇方案(選擇方案步驟 {
                select: 展開佔位符(&步驟.select, 參數表)?,
            })),
        }
    }
}

/// 配方參數聲明
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 參數定義 {
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// 覆蓋默認文件分流規則的安裝配置
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 安裝規則 {
    #[serde(default)]
    pub source: Vec<String>,
    #[serde(default)]
    pub assets: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// 配方基本元數據 (`[recipe]` 段落)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 配方元數據 {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// 對應的 Git 配方名片 (如 `rime/rime-prelude`; 留空表示當前倉庫自身或純元配方)
    #[serde(default)]
    pub source: Option<String>,
    /// 預留: 可選的預處理腳本路徑
    #[serde(default)]
    pub build: Option<String>,
    /// 詞法作用域名錄列表 (僅在本配方展開依賴與步驟時生效)
    #[serde(default)]
    pub catalogs: Vec<String>,
    /// 傳遞依賴列表 (支持簡稱, owner/repo@branch, `{ recipe, params }` 結構化調用與 `{param}` 佔位符)
    #[serde(default)]
    pub dependencies: Vec<配方依賴>,
    /// 行內簡寫步驟 (亦可改寫在頂層 `[[steps]]`)
    #[serde(default)]
    pub steps: Vec<處方步驟>,
}

/// 單個配方倉庫的說明文件 (`recipe.toml`)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 配方說明 {
    #[serde(default)]
    pub recipe: 配方元數據,
    #[serde(default)]
    pub install: Option<安裝規則>,
    #[serde(default)]
    pub params: IndexMap<String, 參數定義>,
    #[serde(default)]
    pub steps: Vec<處方步驟>,
}

impl 配方說明 {
    /// 返回全部有序步驟 (`[recipe].steps` 在前, 頂層 `[[steps]]` 在後)
    pub fn 全部步驟(&self) -> Vec<處方步驟> {
        let mut 結果 = self.recipe.steps.clone();
        結果.extend(self.steps.iter().cloned());
        結果
    }

    pub fn 從文本解析(原文: &str) -> anyhow::Result<Self> {
        toml::from_str(原文).context("解析 recipe.toml 失敗")
    }

    pub fn 從文件讀取(路徑: &Path) -> anyhow::Result<Self> {
        let 原文 = fs::read_to_string(路徑)
            .with_context(|| format!("無法讀取配方說明文件: {}", 路徑.display()))?;
        Self::從文本解析(&原文).with_context(|| format!("解析配方說明文件失敗: {}", 路徑.display()))
    }

    /// 校驗傳入參數並補全默認值, 返回完整的參數映射表
    pub fn 解析參數(
        &self,
        配方名: &str,
        傳入參數: &BTreeMap<String, String>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        for 紐 in 傳入參數.keys() {
            if !self.params.contains_key(紐) {
                if self.params.is_empty() {
                    bail!(
                        "配方 [{}] 不接受未知參數 [{}] (該配方不接受任何參數)",
                        配方名,
                        紐
                    );
                }
                let 可接受: Vec<&str> = self.params.keys().map(String::as_str).collect();
                bail!(
                    "配方 [{}] 不接受未知參數 [{}] (支持參數: {})",
                    配方名,
                    紐,
                    可接受.join(", ")
                );
            }
        }

        let mut 結果 = BTreeMap::new();
        for (紐, 定義) in &self.params {
            let 值 = 傳入參數.get(紐).cloned().or_else(|| 定義.default.clone());
            match 值 {
                Some(v) => {
                    if !定義.values.is_empty() && !定義.values.contains(&v) {
                        bail!(
                            "配方 [{}] 的參數 {} 值無效: {} (可選: {})",
                            配方名,
                            紐,
                            v,
                            定義.values.join(", ")
                        );
                    }
                    結果.insert(紐.clone(), v);
                }
                None if 定義.required => {
                    let 說明片段 = match (&定義.description, 定義.values.is_empty()) {
                        (Some(描述), false) => {
                            format!(" ({}; 可選: {})", 描述, 定義.values.join(", "))
                        }
                        (Some(描述), true) => format!(" ({})", 描述),
                        (None, false) => format!(" (可選: {})", 定義.values.join(", ")),
                        (None, true) => String::new(),
                    };
                    bail!(
                        "配方 [{}] 缺少必填參數: {}{} (例: {} {}=<值>)",
                        配方名,
                        紐,
                        說明片段,
                        配方名,
                        紐
                    );
                }
                None => {}
            }
        }
        Ok(結果)
    }
}

/// 配方名錄中的單條配方條目 (容忍未來新增的可選元數據欄位以保持向前兼容; 頂層 `配方名錄` 仍嚴格禁止 `[profile]`)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct 名錄配方項 {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub catalogs: Vec<String>,
    #[serde(default)]
    pub dependencies: Vec<配方依賴>,
    /// 顯式聲明本配方包提供的資產列表 (如 `schema:luna_pinyin`, `dict:luna_pinyin`, `config:default`, `essay`, `opencc:emoji_suggestion.json`, `gram:zh-hant-t-essay-bgw`)
    #[serde(default)]
    pub provides: Vec<String>,
    #[serde(default)]
    pub install: Option<安裝規則>,
    #[serde(default)]
    pub params: IndexMap<String, 參數定義>,
    #[serde(default)]
    pub steps: Vec<處方步驟>,
}

impl 名錄配方項 {
    /// 將名錄條目轉換爲統一的 `配方說明` 結構
    pub fn 轉爲配方說明(&self, id: &str) -> 配方說明 {
        配方說明 {
            recipe: 配方元數據 {
                id: Some(id.to_string()),
                name: self.name.clone(),
                description: self.description.clone(),
                source: self.source.clone(),
                build: None,
                catalogs: self.catalogs.clone(),
                dependencies: self.dependencies.clone(),
                steps: Vec::new(),
            },
            install: self.install.clone(),
            params: self.params.clone(),
            steps: self.steps.clone(),
        }
    }
}

/// 配方名錄 (`catalog.toml`), 提供元配方集合 (`:preset` 等), 別名查表與存量倉庫兜底依賴
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 配方名錄 {
    /// 可選的頂層子名錄引入列表 (如 `["./community.toml"]`, 載入時遞歸合併並自動去重防循環)
    #[serde(default)]
    pub includes: Vec<String>,
    #[serde(default)]
    pub recipes: IndexMap<String, 名錄配方項>,
}

impl 配方名錄 {
    /// 加載內置的默認配方名錄快照
    pub fn 內置默認() -> Self {
        Self::從文本解析(內置名錄原文).expect("內置 default_catalog.toml 格式有效")
    }

    pub fn 從文本解析(原文: &str) -> anyhow::Result<Self> {
        toml::from_str(原文).context("解析 catalog.toml 失敗")
    }

    pub fn 從文件讀取(路徑: &Path) -> anyhow::Result<Self> {
        let 原文 = fs::read_to_string(路徑)
            .with_context(|| format!("無法讀取配方名錄文件: {}", 路徑.display()))?;
        Self::從文本解析(&原文).with_context(|| format!("解析配方名錄文件失敗: {}", 路徑.display()))
    }

    /// 合併附加名錄, 同名配方條目由新名錄覆蓋
    /// (若新條目未顯式聲明 `provides` 且與舊條目指向相同 `source`, 則保留舊條目的 `provides` 以免丟失資產索引)
    pub fn 合併(&mut self, 其他: 配方名錄) {
        for (配方名, mut 條目) in 其他.recipes {
            if 條目.provides.is_empty() {
                if let Some(舊條目) = self.recipes.get(&配方名) {
                    if 舊條目.source == 條目.source && !舊條目.provides.is_empty() {
                        條目.provides = 舊條目.provides.clone();
                    }
                }
            }
            self.recipes.insert(配方名, 條目);
        }
    }
}

/// 用家處方中的場地配置檔 (`[profile.<name>]`)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 場地配置檔 {
    #[serde(default)]
    pub workspace: Option<PathBuf>,
    #[serde(default)]
    pub download_dir: Option<PathBuf>,
    #[serde(default)]
    pub source_dir: Option<PathBuf>,
    #[serde(default)]
    pub staging_dir: Option<PathBuf>,
    #[serde(default)]
    pub target_dir: Option<PathBuf>,
    #[serde(default)]
    pub frontend: Option<String>,
}

impl 場地配置檔 {
    /// 以當前配置檔作爲默認基線, 保留用家在命令行或環境變量中顯式指定的場地設定
    pub fn 套用至(
        &self, 基準: &工作場地, 顯式覆蓋: &顯式場地標記
    ) -> 工作場地 {
        let mut 結果 = 基準.clone();
        if !顯式覆蓋.工作區 {
            if let Some(ref p) = self.workspace {
                if !p.as_os_str().is_empty() {
                    let 新工作區 = 展開家目錄(p);
                    結果.工作區 = 新工作區.clone();
                    if !顯式覆蓋.下載場地 {
                        結果.下載場地 = 新工作區.join("pkg");
                    }
                    if !顯式覆蓋.源碼場地 {
                        結果.源碼場地 = 新工作區.join("src");
                    }
                    if !顯式覆蓋.整備場地 {
                        結果.整備場地 = 新工作區.join("stage");
                    }
                }
            }
        }
        if !顯式覆蓋.下載場地 {
            if let Some(ref p) = self.download_dir {
                if !p.as_os_str().is_empty() {
                    結果.下載場地 = 展開家目錄(p);
                }
            }
        }
        if !顯式覆蓋.源碼場地 {
            if let Some(ref p) = self.source_dir {
                if !p.as_os_str().is_empty() {
                    結果.源碼場地 = 展開家目錄(p);
                }
            }
        }
        if !顯式覆蓋.整備場地 {
            if let Some(ref p) = self.staging_dir {
                if !p.as_os_str().is_empty() {
                    結果.整備場地 = 展開家目錄(p);
                }
            }
        }
        if 結果
            .目標場地
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .is_none()
        {
            if let Some(ref p) = self.target_dir {
                if !p.as_os_str().is_empty() {
                    結果.目標場地 = Some(展開家目錄(p));
                }
            }
        }
        if 結果
            .前端
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none()
        {
            if let Some(ref f) = self.frontend {
                if !f.trim().is_empty() {
                    結果.前端 = Some(f.clone());
                }
            }
        }
        結果
    }
}

/// 標記哪些目錄場地已由命令行或環境變量顯式指定 (避免被本機 `config.toml` profile 覆蓋)
#[derive(Debug, Clone, Copy, Default)]
pub struct 顯式場地標記 {
    pub 工作區: bool,
    pub 下載場地: bool,
    pub 源碼場地: bool,
    pub 整備場地: bool,
}

/// 本機工作區配置文件 (`<RIME_WORKSPACE>/config.toml`, 僅限本機環境與默認名錄)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct 工作區配置 {
    #[serde(default)]
    pub catalogs: Vec<String>,
    #[serde(default)]
    pub profile: IndexMap<String, 場地配置檔>,
}

impl 工作區配置 {
    pub fn 從文本解析(原文: &str) -> anyhow::Result<Self> {
        toml::from_str(原文).context("解析工作區配置文件失敗")
    }

    pub fn 從文件讀取(路徑: &Path) -> anyhow::Result<Self> {
        let 原文 = fs::read_to_string(路徑)
            .with_context(|| format!("無法讀取工作區配置文件: {}", 路徑.display()))?;
        Self::從文本解析(&原文)
            .with_context(|| format!("解析工作區配置文件失敗: {}", 路徑.display()))
    }

    /// 嘗試讀取 `<工作區>/config.toml`; 若文件不存在則返回空默認配置
    pub fn 從工作區載入(工作區: &Path) -> anyhow::Result<Self> {
        let 路徑 = 工作區.join("config.toml");
        if !路徑.is_file() {
            return Ok(Self::default());
        }
        log::debug!("載入工作區配置: {}", 路徑.display());
        Self::從文件讀取(&路徑)
    }

    /// 根據名稱選取配置檔; 未指定時嘗試使用 `[profile.default]`
    pub fn 選取配置檔(
        &self,
        配置檔名: Option<&str>,
    ) -> anyhow::Result<Option<&場地配置檔>> {
        match 配置檔名 {
            Some(名稱) => self.profile.get(名稱).map(Some).ok_or_else(|| {
                let 可選: Vec<&str> = self.profile.keys().map(String::as_str).collect();
                anyhow!(
                    "工作區配置中找不到配置檔 [{}] (可選: {})",
                    名稱,
                    if 可選.is_empty() {
                        "無".to_string()
                    } else {
                        可選.join(", ")
                    }
                )
            }),
            None => Ok(self.profile.get("default")),
        }
    }
}

/// 將模板字符串中的 `{param}` 佔位符替換爲實際參數值
pub fn 展開佔位符(
    模板: &str, 參數表: &BTreeMap<String, String>
) -> anyhow::Result<String> {
    let mut 缺失參數: Option<String> = None;
    let 展開結果 = 佔位符正則.replace_all(模板, |caps: &regex::Captures| {
        let 紐 = &caps[1];
        match 參數表.get(紐) {
            Some(值) => 值.clone(),
            None => {
                if 缺失參數.is_none() {
                    缺失參數 = Some(紐.to_string());
                }
                caps[0].to_string()
            }
        }
    });
    if let Some(紐) = 缺失參數 {
        bail!("模板 [{}] 中引用了未定義的參數: {}", 模板, 紐);
    }
    Ok(展開結果.into_owned())
}

/// `rime new` 生成的配方模板類型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum 配方模板類型 {
    /// 目錄中已探測到 `*.schema.yaml`, 生成輸入方案倉庫模板
    方案倉庫,
    /// 目錄中無現有方案文件, 生成個人配置處方模板
    個人配置,
}

impl fmt::Display for 配方模板類型 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::方案倉庫 => write!(f, "方案倉庫"),
            Self::個人配置 => write!(f, "個人配置"),
        }
    }
}

/// `創建配方模板` 的執行結果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 新建配方結果 {
    pub 文件路徑: PathBuf,
    pub 模板類型: 配方模板類型,
    pub 探測方案: Vec<String>,
    pub 探測韻書: Vec<String>,
    pub 推斷依賴: Vec<String>,
    pub 未決依賴: Vec<String>,
}

fn toml字符串字面量(值: &str) -> String {
    toml::Value::String(值.to_string()).to_string()
}

fn 生成方案倉庫模板(
    配方標識: &str,
    探測方案: &[String],
    探測韻書: &[String],
    依賴列表: &[String],
    未決依賴: &[String],
) -> String {
    let 標識字面量 = toml字符串字面量(配方標識);
    let mut 頭註釋 =
        String::from("# Rime 方案倉庫配方 (由 `rime new` 掃描目錄內 YAML 資產並分析依賴生成)\n");
    if !探測方案.is_empty() {
        頭註釋.push_str(&format!("# 探測到的輸入方案: {}\n", 探測方案.join(", ")));
    }
    if !探測韻書.is_empty() {
        頭註釋.push_str(&format!("# 探測到的韻書: {}\n", 探測韻書.join(", ")));
    }
    頭註釋.push_str(
        "# 使用方式: 在本目錄執行 `rime install --deploy`, 或發佈後供他人 `rime install <方家>/<倉庫名>`\n",
    );

    let 依賴段落 = if 依賴列表.is_empty() {
        "# 聲明本方案依賴的其他配方 (支持名錄簡寫, 完整名片或帶參調用)\n# dependencies = [\"prelude\"]\n"
            .to_string()
    } else {
        let mut 段 = String::from("dependencies = [\n");
        for 依賴 in 依賴列表 {
            段.push_str(&format!("  {},\n", toml字符串字面量(依賴)));
        }
        段.push_str("]\n");
        段
    };

    let 未決註釋 = if 未決依賴.is_empty() {
        String::new()
    } else {
        let mut 註釋 =
            String::from("# TODO: 以下外部依賴尚未確定來源, 請核實後補入 dependencies:\n");
        for 條 in 未決依賴 {
            註釋.push_str(&format!("#   - {條}\n"));
        }
        註釋
    };

    let 步驟註釋 = if 探測方案.is_empty() {
        "# 可選後置步驟 (安裝文件之後依序執行)\n# [[steps]]\n# patch = { config = \"default\", key = \"menu/page_size\", value = \"9\" }\n"
            .to_string()
    } else {
        let 方案數組文本 = 探測方案
            .iter()
            .map(|s| toml字符串字面量(s))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "# 可選後置步驟 (安裝文件之後依序執行)\n# [[steps]]\n# add = [{方案數組文本}]\n#\n# [[steps]]\n# patch = {{ config = \"default\", key = \"menu/page_size\", value = \"9\" }}\n"
        )
    };

    format!(
        r#"{頭註釋}
[recipe]
id = {標識字面量}
name = {標識字面量}
{依賴段落}{未決註釋}
# 按需精確控制編譯期源碼與運行時資源的分流規則 (省略時按默認約定自動分流)
# [install]
# source = ["*.schema.yaml", "*.dict.yaml"]
# assets = ["opencc/**", "lua/**", "rime.lua"]
# exclude = ["tests/**"]

# 供調用方傳入的參數 (如 `rime install <配方> schema=luna_pinyin`)
# [params]
# schema = {{ required = true, description = "目標輸入方案" }}

{步驟註釋}"#
    )
}

fn 生成個人配置模板(配方標識: &str) -> String {
    let 標識字面量 = toml字符串字面量(配方標識);
    format!(
        r#"# 自釀 Rime 配方 (由 `rime new` 生成)
# 可分享/跨機複用; 本機前端與路徑偏好請另置於 ~/.rime/config.toml
# 使用方式:
#   rime install --dry-run     # 白跑預覽, 展開安裝計劃
#   rime install --deploy      # 一鍵安裝, 構建, 測試並部署至目標目錄

[recipe]
id = {標識字面量}
name = "我的 Rime 配置"
dependencies = [
  "prelude",
  "luna-pinyin",
  # 帶參數依賴示例 (八股文語言模型):
  # {{ recipe = ":octagram", params = {{ schema = "luna_pinyin", variant = "hant" }} }},
]

steps = [
  {{ add = ["luna_pinyin"] }},
  {{ patch = {{ config = "default", key = "menu/page_size", value = "9" }} }},
  # 可選: 在目標目錄 user.yaml 中選定初始輸入方案
  # {{ select = "luna_pinyin" }},
]
"#
    )
}

/// 在指定基準目錄 (或子目錄 `名稱`) 內生成起步 `recipe.toml`:
/// - 使用內置默認名錄掃描目錄內 YAML 依賴 (非交互模式);
/// - 若目標目錄已有 `*.schema.yaml` 或 `*.dict.yaml`, 生成含依賴分析結果的方案倉庫模板; 否則生成個人配置模板.
/// - 若 `recipe.toml` 已存在則報錯中止, 絕不覆蓋既有文件.
pub fn 創建配方模板(
    基準目錄: &Path,
    名稱: Option<&str>,
) -> anyhow::Result<新建配方結果> {
    let 名錄 = 配方名錄::內置默認();
    按名錄創建配方模板(基準目錄, 名稱, &名錄, None)
}

/// 結合生效名錄與可選 `依賴確認回調` 掃描目錄並生成完整的 `recipe.toml`:
/// - `唯一命中` 的名錄依賴自動寫入 `dependencies`;
/// - `重名歧義` / `約定猜測` / `未找到` 項目若提供 `確認回調` 則詢問用家決定, 否則以 `# TODO` 註釋記錄.
pub fn 按名錄創建配方模板(
    基準目錄: &Path,
    名稱: Option<&str>,
    名錄: &配方名錄,
    確認回調: Option<&dyn 依賴確認回調>,
) -> anyhow::Result<新建配方結果> {
    按名錄與緩存創建配方模板(基準目錄, 名稱, 名錄, None, 確認回調)
}

/// 結合生效名錄, 本地 `pkg/` 緩存倉庫實時掃描結果與可選 `依賴確認回調` 掃描目錄並生成 `recipe.toml`
pub fn 按名錄與緩存創建配方模板(
    基準目錄: &Path,
    名稱: Option<&str>,
    名錄: &配方名錄,
    下載場地: Option<&Path>,
    確認回調: Option<&dyn 依賴確認回調>,
) -> anyhow::Result<新建配方結果> {
    let 清理名稱 = 名稱.map(str::trim).filter(|s| !s.is_empty());
    let 目標目錄 = match 清理名稱 {
        Some(子名) => 基準目錄.join(子名),
        None => 基準目錄.to_path_buf(),
    };
    if 目標目錄.exists() && !目標目錄.is_dir() {
        bail!("目標路徑已存在且不是目錄: {}", 目標目錄.display());
    }

    let 配方路徑 = 目標目錄.join("recipe.toml");
    if 配方路徑.exists() {
        bail!("配方文件已存在, 爲防覆蓋已中止: {}", 配方路徑.display());
    }

    let 配方標識 = 清理名稱
        .and_then(|n| Path::new(n).file_name())
        .and_then(|s| s.to_str())
        .or_else(|| 目標目錄.file_name().and_then(|s| s.to_str()))
        .filter(|s| !s.is_empty())
        .unwrap_or("my-rime");

    let 報告 =
        按緩存與已提供資產分析目錄依賴(&目標目錄, 名錄, 下載場地, &BTreeSet::new())?;
    let 是方案倉庫 = !報告.探測方案.is_empty() || !報告.探測韻書.is_empty();

    let mut 推斷依賴 = Vec::new();
    let mut 未決依賴 = Vec::new();

    let (模板類型, 內容) = if !是方案倉庫 {
        (配方模板類型::個人配置, 生成個人配置模板(配方標識))
    } else {
        推斷依賴.extend(報告.唯一命中配方列表());
        for 項 in 報告.需確認項列表() {
            if let Some(回調) = 確認回調 {
                let 請求 = 待確認依賴請求 {
                    目標配方: 配方標識.to_string(),
                    資產: 項.資產.clone(),
                    來源列表: 項.來源列表.clone(),
                    解析狀態: 項.解析狀態.clone(),
                };
                match 回調.確認依賴(&請求)? {
                    依賴確認決定::選用配方(引用) => {
                        let 清理 = 引用.trim();
                        if !清理.is_empty() && !推斷依賴.iter().any(|d| d == 清理) {
                            推斷依賴.push(清理.to_string());
                        }
                    }
                    依賴確認決定::跳過 => {
                        未決依賴.push(格式化未決依賴摘要(項));
                    }
                    依賴確認決定::中止 => {
                        bail!("已取消創建 recipe.toml");
                    }
                }
            } else {
                未決依賴.push(格式化未決依賴摘要(項));
            }
        }
        (
            配方模板類型::方案倉庫,
            生成方案倉庫模板(
                配方標識,
                &報告.探測方案,
                &報告.探測韻書,
                &推斷依賴,
                &未決依賴,
            ),
        )
    };

    fs::create_dir_all(&目標目錄)
        .with_context(|| format!("無法創建配方目錄: {}", 目標目錄.display()))?;
    let mut 文件 = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&配方路徑)
        .with_context(|| format!("無法創建配方文件: {}", 配方路徑.display()))?;
    文件
        .write_all(內容.as_bytes())
        .with_context(|| format!("寫入配方模板失敗: {}", 配方路徑.display()))?;

    Ok(新建配方結果 {
        文件路徑: 配方路徑,
        模板類型,
        探測方案: 報告.探測方案,
        探測韻書: 報告.探測韻書,
        推斷依賴,
        未決依賴,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};

    #[test]
    fn 測試配方步驟解析與工作區配置隔離() {
        let 配方原文 = r#"
[recipe]
id = "my-setup"
name = "我的主力配置"
catalogs = ["rime/rime-recipes"]
steps = [
  "prelude",
  { recipe = "octagram", params = { schema = "luna_pinyin" } },
  { add = ["luna_pinyin", "terra_pinyin"] },
  { patch = { config = "default", key = "menu/page_size", value = "9" } },
  { select = "luna_pinyin" },
]
"#;
        let 說明 = assert_ok!(配方說明::從文本解析(配方原文));
        assert_eq!(說明.recipe.catalogs, vec!["rime/rime-recipes"]);
        let 步驟 = 說明.全部步驟();
        assert_eq!(步驟.len(), 5);
        assert_eq!(步驟[0], 處方步驟::簡寫配方("prelude".into()));
        assert_eq!(
            步驟[2],
            處方步驟::加入方案(加入方案步驟 {
                add: vec!["luna_pinyin".into(), "terra_pinyin".into()]
            })
        );
        assert_eq!(
            步驟[4],
            處方步驟::選擇方案(選擇方案步驟 {
                select: "luna_pinyin".into()
            })
        );

        let 表陣列寫法 = r#"
[[steps]]
recipe = "octagram"
[steps.params]
schema = "luna_pinyin"
variant = "hans"

[[steps]]
patch = { config = "default", key = "menu/page_size", value = "9" }
"#;
        let 說明2 = assert_ok!(配方說明::從文本解析(表陣列寫法));
        assert_eq!(說明2.steps.len(), 2);
        match &說明2.steps[0] {
            處方步驟::調用配方(調用) => {
                assert_eq!(調用.recipe, "octagram");
                assert_eq!(
                    調用.params.get("schema").map(String::as_str),
                    Some("luna_pinyin")
                );
                assert_eq!(調用.params.get("variant").map(String::as_str), Some("hans"));
            }
            other => panic!("預期調用配方, 實際得到: {:?}", other),
        }

        // 配方中嚴格禁止夾帶本機環境 [profile.*] 或未知步驟字段
        assert_err!(配方說明::從文本解析(
            "[profile.default]\nfrontend = \"squirrel\"\n"
        ));
        assert_err!(配方說明::從文本解析("steps = [{ bogus = 1 }]"));

        // 本機工作區配置 (config.toml) 承載 catalogs 與 [profile.*], 禁止混入 steps
        let 配置原文 = r#"
catalogs = ["rime/rime-recipes"]

[profile.default]
frontend = "auto"

[profile.emacs-rime]
target_dir = "/tmp/emacs-rime"
"#;
        let 配置 = assert_ok!(工作區配置::從文本解析(配置原文));
        assert_eq!(配置.catalogs, vec!["rime/rime-recipes"]);
        assert_eq!(
            assert_ok!(配置.選取配置檔(None)).and_then(|p| p.frontend.as_deref()),
            Some("auto")
        );
        assert_eq!(
            assert_ok!(配置.選取配置檔(Some("emacs-rime"))).and_then(|p| p.target_dir.as_deref()),
            Some(Path::new("/tmp/emacs-rime"))
        );
        assert_err!(配置.選取配置檔(Some("missing")));
        assert_err!(工作區配置::從文本解析(r#"steps = ["prelude"]"#));
    }

    #[test]
    fn 測試配方參數校驗與佔位符展開_兼容_yaml_行內映射() {
        let 原文 = r#"
[recipe]
id = "octagram"
name = "八股文語言模型"
dependencies = ["lotem/rime-octagram-data@{variant}"]

[params]
schema = { required = true }
variant = { default = "hant", values = ["hant", "hans"] }

[[steps]]
patch = { config = "{schema}", key = "grammar", value = "{__include: grammar:/{variant}}" }
"#;
        let 說明 = assert_ok!(配方說明::從文本解析(原文));

        // 缺少必填參數應報錯並附帶示例提示
        let 缺參錯誤 = assert_err!(說明.解析參數("octagram", &BTreeMap::new())).to_string();
        assert!(缺參錯誤.contains("schema"));
        assert!(缺參錯誤.contains("octagram schema="));

        // 傳入非法枚舉值應報錯
        let mut 非法參數 = BTreeMap::new();
        非法參數.insert("schema".into(), "luna_pinyin".into());
        非法參數.insert("variant".into(), "jp".into());
        assert_err!(說明.解析參數("octagram", &非法參數));

        // 傳入未知參數應報錯並提示支持的參數紐
        let mut 未知參數 = BTreeMap::new();
        未知參數.insert("schema".into(), "luna_pinyin".into());
        未知參數.insert("scheam".into(), "typo".into());
        let 未知錯誤 = assert_err!(說明.解析參數("octagram", &未知參數)).to_string();
        assert!(未知錯誤.contains("scheam"));
        assert!(未知錯誤.contains("schema"));
        assert!(未知錯誤.contains("variant"));

        // 正常補全默認值並正確展開 YAML 行內映射中的佔位符
        let mut 合法參數 = BTreeMap::new();
        合法參數.insert("schema".into(), "luna_pinyin".into());
        let 已解析 = assert_ok!(說明.解析參數("octagram", &合法參數));
        assert_eq!(已解析.get("variant").map(String::as_str), Some("hant"));

        let 展開依賴 = assert_ok!(說明.recipe.dependencies[0].展開佔位符(&已解析));
        assert_eq!(
            展開依賴,
            配方依賴::簡寫("lotem/rime-octagram-data@hant".into())
        );

        let 全部步驟 = 說明.全部步驟();
        let 展開步驟 = assert_ok!(全部步驟[0].展開佔位符(&已解析));
        assert_eq!(
            展開步驟,
            處方步驟::配置補丁(配置補丁步驟 {
                patch: 補丁定義 {
                    config: "luna_pinyin".into(),
                    key: "grammar".into(),
                    value: "{__include: grammar:/hant}".into(),
                }
            })
        );
    }

    #[test]
    fn 測試配方引用解析_名錄配方與倉庫子配方與名片() {
        assert_eq!(
            assert_ok!(配方引用::解析(":preset")),
            配方引用::名錄配方("preset".into())
        );
        assert_eq!(
            assert_ok!(配方引用::解析(":others/recipes/full")),
            配方引用::名錄配方("others/recipes/full".into())
        );
        assert_eq!(
            assert_ok!(配方引用::解析("rime/plum:extra")),
            配方引用::倉庫子配方 {
                倉庫: "rime/plum".into(),
                名稱: "extra".into(),
            }
        );
        assert_eq!(
            assert_ok!(配方引用::解析("emoji:customize")),
            配方引用::倉庫子配方 {
                倉庫: "emoji".into(),
                名稱: "customize".into(),
            }
        );
        assert_eq!(
            assert_ok!(配方引用::解析("iDvel/rime-ice:others/recipes/full")),
            配方引用::倉庫子配方 {
                倉庫: "iDvel/rime-ice".into(),
                名稱: "others/recipes/full".into(),
            }
        );
        assert_eq!(
            assert_ok!(配方引用::解析("lotem/rime-forge@dev:full")),
            配方引用::倉庫子配方 {
                倉庫: "lotem/rime-forge@dev".into(),
                名稱: "full".into(),
            }
        );
        assert_eq!(
            assert_ok!(配方引用::解析("lotem/rime-octagram-data@hant")),
            配方引用::名稱或倉庫("lotem/rime-octagram-data@hant".into())
        );

        // 本地目錄路徑與 Windows 盤符路徑
        assert_eq!(
            assert_ok!(配方引用::解析(".")),
            配方引用::名稱或倉庫(".".into())
        );
        assert_eq!(
            assert_ok!(配方引用::解析(".:extra")),
            配方引用::倉庫子配方 {
                倉庫: ".".into(),
                名稱: "extra".into(),
            }
        );
        assert_eq!(
            assert_ok!(配方引用::解析(".:others/recipes/dev")),
            配方引用::倉庫子配方 {
                倉庫: ".".into(),
                名稱: "others/recipes/dev".into(),
            }
        );
        assert_eq!(
            assert_ok!(配方引用::解析("../plum:extra")),
            配方引用::倉庫子配方 {
                倉庫: "../plum".into(),
                名稱: "extra".into(),
            }
        );
        assert_eq!(
            assert_ok!(配方引用::解析(r"C:\src\rime-emoji")),
            配方引用::名稱或倉庫(r"C:\src\rime-emoji".into())
        );
        assert_eq!(
            assert_ok!(配方引用::解析(r"C:\src\rime-emoji:customize")),
            配方引用::倉庫子配方 {
                倉庫: r"C:\src\rime-emoji".into(),
                名稱: "customize".into(),
            }
        );
        assert!(是本地路徑引用("."));
        assert!(是本地路徑引用("./foo"));
        assert!(是本地路徑引用("../plum"));
        assert!(是本地路徑引用("/tmp/plum"));
        assert!(是本地路徑引用("~/src/plum"));
        assert!(是本地路徑引用(r"C:\src\plum"));
        assert!(!是本地路徑引用("prelude"));
        assert!(!是本地路徑引用("rime/rime-prelude"));
        assert!(!是本地路徑引用("lotem/rime-octagram-data@hant"));

        // 非法子路徑與冒號越界輸入應報錯
        assert_err!(配方引用::解析(""));
        assert_err!(配方引用::解析(":"));
        assert_err!(配方引用::解析("rime/plum:"));
        assert_err!(配方引用::解析("rime/plum:../secret"));
        assert_err!(配方引用::解析("rime/plum:a/../secret"));
        assert_err!(配方引用::解析("rime/plum:./local"));
        assert_err!(配方引用::解析("rime/plum:/abs"));
        assert_err!(配方引用::解析("rime/plum:recipes/"));
        assert_err!(配方引用::解析("rime/plum:a//b"));
        assert_err!(配方引用::解析(r"rime/plum:a\b"));
        assert_err!(配方引用::解析("rime/plum:a:b"));

        // 針對舊式冒號行內傳參應報錯並給出空格傳參提示
        let 提示1 = assert_err!(配方引用::解析("emoji:customize:schema=luna_pinyin")).to_string();
        assert!(提示1.contains("emoji:customize schema=luna_pinyin"));
        let 提示2 =
            assert_err!(配方引用::解析(":octagram:schema=luna_pinyin,variant=hans")).to_string();
        assert!(提示2.contains(":octagram schema=luna_pinyin variant=hans"));
        let 提示3 = assert_err!(配方引用::解析("octagram:schema=luna_pinyin")).to_string();
        assert!(提示3.contains("octagram schema=luna_pinyin"));
        let 提示4 = assert_err!(配方引用::解析(":schema=luna_pinyin")).to_string();
        assert!(提示4.contains(". schema=luna_pinyin"));
    }

    #[test]
    fn 測試包安裝參數解析_空格傳參與多配方與當前目錄與防呆() {
        let 轉列表 = |xs: &[&str]| xs.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        // 1. 單配方多參數, 含特殊字符值 (逗號, 冒號, 等號, 空格, 空值, 中文紐)
        let 步驟 = assert_ok!(解析安裝參數(
            &轉列表(&[
                ":octagram",
                "schema=luna_pinyin",
                "variant=hans",
                "include={__include: grammar:/hans}",
                "tags=a,b,c",
                "expr=k=v",
                "prefix=",
                "title=我的 方案",
                "目標方案=朙月拼音",
            ]),
            None
        ));
        assert_eq!(步驟.len(), 1);
        match &步驟[0] {
            處方步驟::調用配方(調用) => {
                assert_eq!(調用.recipe, ":octagram");
                assert_eq!(
                    調用.params.get("schema").map(String::as_str),
                    Some("luna_pinyin")
                );
                assert_eq!(調用.params.get("variant").map(String::as_str), Some("hans"));
                assert_eq!(
                    調用.params.get("include").map(String::as_str),
                    Some("{__include: grammar:/hans}")
                );
                assert_eq!(調用.params.get("tags").map(String::as_str), Some("a,b,c"));
                assert_eq!(調用.params.get("expr").map(String::as_str), Some("k=v"));
                assert_eq!(調用.params.get("prefix").map(String::as_str), Some(""));
                assert_eq!(
                    調用.params.get("title").map(String::as_str),
                    Some("我的 方案")
                );
                assert_eq!(
                    調用.params.get("目標方案").map(String::as_str),
                    Some("朙月拼音")
                );
            }
            other => panic!("預期調用配方, 實際得到: {:?}", other),
        }

        // 2. 多配方混合安裝, 各參數精準歸屬前一個配方; 帶 `=` 的本地路徑不被誤判爲參數
        let 混合 = assert_ok!(解析安裝參數(
            &轉列表(&[
                "prelude",
                "emoji:customize",
                "schema=luna_pinyin",
                ":octagram",
                "schema=luna_pinyin",
                "variant=hans",
                "./dir=1",
            ]),
            None
        ));
        assert_eq!(混合.len(), 4);
        assert_eq!(混合[0], 處方步驟::簡寫配方("prelude".into()));
        assert_eq!(
            混合[1],
            處方步驟::調用配方(配方調用 {
                recipe: "emoji:customize".into(),
                params: BTreeMap::from([("schema".into(), "luna_pinyin".into())]),
            })
        );
        assert_eq!(
            混合[2],
            處方步驟::調用配方(配方調用 {
                recipe: ":octagram".into(),
                params: BTreeMap::from([
                    ("schema".into(), "luna_pinyin".into()),
                    ("variant".into(), "hans".into()),
                ]),
            })
        );
        assert_eq!(混合[3], 處方步驟::簡寫配方("./dir=1".into()));

        // 3. 當前目錄有 recipe.toml 時, 零參數與全參數模式均自動歸屬 `.`
        let tmp = tempfile::tempdir().unwrap();
        let 空目錄 = tmp.path().join("empty");
        fs::create_dir_all(&空目錄).unwrap();
        let 配方目錄 = tmp.path().join("my-rime");
        fs::create_dir_all(&配方目錄).unwrap();
        fs::write(配方目錄.join("recipe.toml"), "[recipe]\nname = \"test\"\n").unwrap();

        assert_eq!(
            assert_ok!(解析安裝參數(&[], Some(&配方目錄))),
            vec![處方步驟::簡寫配方(".".into())]
        );
        assert_eq!(
            assert_ok!(解析安裝參數(
                &轉列表(&["variant=hans"]),
                Some(&配方目錄)
            )),
            vec![處方步驟::調用配方(配方調用 {
                recipe: ".".into(),
                params: BTreeMap::from([("variant".into(), "hans".into())]),
            })]
        );
        assert_err!(解析安裝參數(&[], Some(&空目錄)));
        assert_err!(解析安裝參數(
            &轉列表(&["variant=hans"]),
            Some(&空目錄)
        ));

        // 4. 防呆: 參數出現在目標配方之前 (即便當前目錄有 recipe.toml) 必須報錯; 重複賦值必須報錯
        let 順序錯 = assert_err!(解析安裝參數(
            &轉列表(&["schema=luna_pinyin", ":octagram"]),
            Some(&配方目錄)
        ))
        .to_string();
        assert!(順序錯.contains(":octagram schema=luna_pinyin"));

        assert_err!(解析安裝參數(
            &轉列表(&[":octagram", "schema=a", "schema=b"]),
            None
        ));
        assert_err!(解析安裝參數(
            &轉列表(&["variant=hant", "variant=hans"]),
            Some(&配方目錄)
        ));
        assert_err!(解析安裝參數(&轉列表(&[""]), None));
    }

    #[test]
    fn 測試內置名錄元配方與合併覆蓋() {
        let mut 名錄 = 配方名錄::內置默認();

        // preset, extra, all 均爲無 source 的純元配方條目
        let 預設 = 名錄.recipes.get("preset").expect("內置名錄應包含 preset");
        assert!(預設.source.is_none());
        assert!(預設.dependencies.contains(&配方依賴::from("prelude")));
        assert!(預設.dependencies.contains(&配方依賴::from("luna-pinyin")));

        let 全部 = 名錄.recipes.get("all").expect("內置名錄應包含 all");
        assert!(全部.source.is_none());
        assert_eq!(
            全部.dependencies,
            vec![配方依賴::from(":preset"), 配方依賴::from(":extra")]
        );

        // 內置名錄中所有聲明了 source 的條目皆須爲完整的配方名片 (owner/repo)
        for (配方名, 條目) in &名錄.recipes {
            if let Some(ref 源) = 條目.source {
                assert_ok!(
                    源.parse::<crate::配方名片>(),
                    "內置名錄條目 [{}] 的 source [{}] 應爲完整配方名片",
                    配方名,
                    源
                );
            }
        }

        // 合併附加名錄應覆蓋同名條目並新增條目, 並支持結構化帶參依賴
        let 附加 = assert_ok!(配方名錄::從文本解析(
            r#"
[recipes.custom]
name = "自定義集合"
dependencies = [
  "prelude",
  { recipe = ":octagram", params = { schema = "luna_pinyin", variant = "hans" } },
]

[recipes.my-pkg]
name = "自定義包"
source = "lotem/rime-my-pkg"
"#
        ));
        名錄.合併(附加);
        let 自定義 = 名錄.recipes.get("custom").expect("合併後應包含 custom");
        assert_eq!(
            自定義.dependencies,
            vec![
                配方依賴::from("prelude"),
                配方依賴::調用(配方調用 {
                    recipe: ":octagram".into(),
                    params: BTreeMap::from([
                        ("schema".into(), "luna_pinyin".into()),
                        ("variant".into(), "hans".into()),
                    ]),
                }),
            ]
        );
        assert_eq!(
            名錄.recipes.get("my-pkg").and_then(|r| r.source.as_deref()),
            Some("lotem/rime-my-pkg")
        );
    }

    #[test]
    fn 測試配置檔套用與顯式覆蓋優先級() {
        let 基準 = 工作場地::從工作區(PathBuf::from("/base/rime"));
        let 配置檔 = 場地配置檔 {
            workspace: Some(PathBuf::from("/profile/ws")),
            download_dir: Some(PathBuf::from("custom_pkg")),
            target_dir: Some(PathBuf::from("/custom/target")),
            frontend: Some("squirrel".into()),
            ..Default::default()
        };
        let 結果 = 配置檔.套用至(
            &基準,
            &顯式場地標記 {
                工作區: false,
                下載場地: true,
                源碼場地: false,
                整備場地: false,
            },
        );
        // 顯式下載場地不受覆蓋; profile.workspace 聯動更新未顯式指定的源碼與整備場地
        assert_eq!(結果.工作區, PathBuf::from("/profile/ws"));
        assert_eq!(結果.下載場地, PathBuf::from("/base/rime/pkg"));
        assert_eq!(結果.源碼場地, PathBuf::from("/profile/ws/src"));
        assert_eq!(結果.整備場地, PathBuf::from("/profile/ws/stage"));
        assert_eq!(結果.目標場地, Some(PathBuf::from("/custom/target")));
        assert_eq!(結果.前端.as_deref(), Some("squirrel"));

        // 顯式指定 workspace 時不受 profile.workspace 覆蓋
        let 結果2 = 配置檔.套用至(
            &基準,
            &顯式場地標記 {
                工作區: true,
                下載場地: false,
                源碼場地: false,
                整備場地: false,
            },
        );
        assert_eq!(結果2.工作區, PathBuf::from("/base/rime"));
        assert_eq!(結果2.下載場地, PathBuf::from("custom_pkg"));
        assert_eq!(結果2.源碼場地, PathBuf::from("/base/rime/src"));
        assert_eq!(結果2.整備場地, PathBuf::from("/base/rime/stage"));
    }

    #[test]
    fn 測試創建配方模板_智能識別方案倉庫與個人配置並防止覆蓋() {
        let tmp = tempfile::tempdir().unwrap();

        // 1. 指定名稱新建子目錄: 無 *.schema.yaml -> 生成個人配置模板且可正確解析
        let 個人結果 = assert_ok!(創建配方模板(tmp.path(), Some("my-config")));
        assert_eq!(個人結果.模板類型, 配方模板類型::個人配置);
        assert!(個人結果.探測方案.is_empty());
        assert_eq!(個人結果.文件路徑, tmp.path().join("my-config/recipe.toml"));
        let 個人說明 = assert_ok!(配方說明::從文件讀取(&個人結果.文件路徑));
        assert_eq!(個人說明.recipe.id.as_deref(), Some("my-config"));
        assert_eq!(
            個人說明.recipe.dependencies,
            vec![配方依賴::from("prelude"), 配方依賴::from("luna-pinyin")]
        );
        assert_eq!(個人說明.全部步驟().len(), 2);

        // 2. 已存在 recipe.toml 時拒絕覆蓋並保留原內容
        let 原內容 = fs::read_to_string(&個人結果.文件路徑).unwrap();
        assert_err!(創建配方模板(tmp.path(), Some("my-config")));
        assert_eq!(fs::read_to_string(&個人結果.文件路徑).unwrap(), 原內容);

        // 3. 目錄中存在 *.schema.yaml 時 (無名稱參數即當前目錄) -> 生成方案倉庫模板
        let 方案目錄 = tmp.path().join("rime-wubi");
        fs::create_dir_all(&方案目錄).unwrap();
        fs::write(
            方案目錄.join("wubi86.schema.yaml"),
            "schema:\n  schema_id: wubi86\n",
        )
        .unwrap();
        fs::write(
            方案目錄.join("wubi98.schema.yaml"),
            "schema:\n  schema_id: wubi98\n",
        )
        .unwrap();

        let 方案結果 = assert_ok!(創建配方模板(&方案目錄, None));
        assert_eq!(方案結果.模板類型, 配方模板類型::方案倉庫);
        assert_eq!(
            方案結果.探測方案,
            vec!["wubi86".to_string(), "wubi98".to_string()]
        );
        assert_eq!(方案結果.文件路徑, 方案目錄.join("recipe.toml"));
        let 方案原文 = fs::read_to_string(&方案結果.文件路徑).unwrap();
        assert!(方案原文.contains("wubi86, wubi98"));
        let 方案說明 = assert_ok!(配方說明::從文件讀取(&方案結果.文件路徑));
        assert_eq!(方案說明.recipe.id.as_deref(), Some("rime-wubi"));
        assert!(方案說明.recipe.dependencies.is_empty());

        // 4. 將模板中所有被註釋的示例代碼塊全部解除註釋後, 仍須爲合法 TOML (特別是 [[steps]] 不被歸入 [params])
        let 解除註釋文本: String = 方案原文
            .lines()
            .map(|行| {
                if let Some(去井) = 行.strip_prefix("# ") {
                    if 去井.starts_with('[')
                        || 去井.starts_with("source =")
                        || 去井.starts_with("assets =")
                        || 去井.starts_with("exclude =")
                        || 去井.starts_with("schema =")
                        || 去井.starts_with("add =")
                        || 去井.starts_with("patch =")
                    {
                        return 去井;
                    }
                }
                行
            })
            .collect::<Vec<_>>()
            .join("\n");
        let 完整說明 = assert_ok!(配方說明::從文本解析(&解除註釋文本));
        assert!(完整說明.install.is_some());
        assert!(完整說明.params.contains_key("schema"));
        assert_eq!(完整說明.全部步驟().len(), 2);
    }

    #[test]
    fn 測試按名錄創建配方模板_掃描依賴與回調確認與todo寫入() {
        struct 測試確認器;
        impl 依賴確認回調 for 測試確認器 {
            fn 確認依賴(
                &self, 請求: &待確認依賴請求
            ) -> anyhow::Result<依賴確認決定> {
                if 請求.資產.to_string() == "dict:custom_ext" {
                    Ok(依賴確認決定::選用配方(
                        "alice/rime-custom-ext".into(),
                    ))
                } else {
                    Ok(依賴確認決定::跳過)
                }
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let 方案目錄 = tmp.path().join("my-pinyin");
        fs::create_dir_all(&方案目錄).unwrap();
        fs::write(
            方案目錄.join("my_pinyin.schema.yaml"),
            r#"
schema:
  schema_id: my_pinyin
  dependencies:
    - stroke
    - unknown_helper

key_binder:
  __include: default:/key_binder

translator:
  dictionary: my_pinyin
"#,
        )
        .unwrap();
        fs::write(
            方案目錄.join("my_pinyin.dict.yaml"),
            "---\nname: my_pinyin\nuse_preset_vocabulary: true\nimport_tables:\n  - luna_pinyin\n  - custom_ext\n...\n字\tzi\t1\n",
        )
        .unwrap();

        let 名錄 = 配方名錄::內置默認();
        let 結果 = assert_ok!(按名錄創建配方模板(
            &方案目錄,
            None,
            &名錄,
            Some(&測試確認器)
        ));
        assert_eq!(結果.模板類型, 配方模板類型::方案倉庫);
        assert_eq!(結果.探測方案, vec!["my_pinyin"]);
        assert_eq!(結果.探測韻書, vec!["my_pinyin"]);
        assert!(結果.推斷依賴.contains(&"prelude".to_string()));
        assert!(結果.推斷依賴.contains(&"essay".to_string()));
        assert!(結果.推斷依賴.contains(&"luna-pinyin".to_string()));
        assert!(結果.推斷依賴.contains(&"stroke".to_string()));
        assert!(結果.推斷依賴.contains(&"alice/rime-custom-ext".to_string()));
        assert_eq!(結果.未決依賴.len(), 1);

        let 原文 = fs::read_to_string(&結果.文件路徑).unwrap();
        assert!(原文.contains("TODO:"));
        assert!(原文.contains("unknown_helper"));
        let 說明 = assert_ok!(配方說明::從文件讀取(&結果.文件路徑));
        assert!(說明
            .recipe
            .dependencies
            .contains(&配方依賴::from("alice/rime-custom-ext")));
        assert!(說明
            .recipe
            .dependencies
            .contains(&配方依賴::from("prelude")));
    }

    #[test]
    fn 測試名錄配方項容忍未來未知欄位且頂層仍禁止profile() {
        let 含未來欄位 = assert_ok!(配方名錄::從文本解析(
            r#"
[recipes.demo]
name = "示例方案"
source = "acme/rime-demo"
provides = ["schema:demo"]
homepage = "https://example.com"
license = "MIT"
tags = ["pinyin", "community"]
"#
        ));
        assert_eq!(
            含未來欄位.recipes["demo"].source.as_deref(),
            Some("acme/rime-demo")
        );

        // 頂層夾帶本機 [profile.*] 依然被嚴格拒絕
        assert_err!(配方名錄::從文本解析(
            r#"
[profile.default]
frontend = "auto"

[recipes.demo]
source = "acme/rime-demo"
"#
        ));
    }
}
