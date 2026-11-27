use anyhow::{anyhow, bail, Context};
use lazy_static::lazy_static;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{展開家目錄, 工作場地};

const 內置名錄原文: &str = include_str!("default_catalog.toml");

lazy_static! {
    /// 僅匹配單純標識符佔位符 `{param}`, 不干擾 YAML 行內映射 `{k: v}`
    static ref 佔位符正則: Regex =
        Regex::new(r"\{([A-Za-z0-9_\-\u{4E00}-\u{9FFF}]+)\}").expect("佔位符正則表達式有效");
}

fn 跳過盤符前綴偏移(文本: &str) -> usize {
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

/// 解析後的配方引用 (`[repo]:<name>` 統一語法)
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum 配方引用 {
    /// 僅查當前生效名錄或本地配方文件 `<name>.recipe.toml` (如 `:preset`, `:extra`, `:customize`)
    名錄配方(String),
    /// 指定倉庫或本地目錄內的命名子配方/名錄條目 (如 `rime/plum:extra`, `emoji:customize`, `.:extra`, `../plum:extra`)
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
            if 名稱.contains(':')
                || 名稱.contains('/')
                || 名稱.contains('\\')
                || 名稱.contains("..")
            {
                bail!(
                    "無效的子配方名稱 [{}]: 不得包含路徑分隔符, 父目錄引用或額外冒號",
                    原始
                );
            }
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
            Self::調用配方(調用) => {
                let mut 展開參數 = BTreeMap::new();
                for (紐, 值) in &調用.params {
                    展開參數.insert(紐.clone(), 展開佔位符(值, 參數表)?);
                }
                Ok(Self::調用配方(配方調用 {
                    recipe: 展開佔位符(&調用.recipe, 參數表)?,
                    params: 展開參數,
                }))
            }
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
    /// 傳遞依賴列表 (支持簡稱, owner/repo@branch 與 `{param}` 佔位符)
    #[serde(default)]
    pub dependencies: Vec<String>,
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
    pub params: BTreeMap<String, 參數定義>,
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
        Self::從文本解析(&原文)
            .with_context(|| format!("解析配方說明文件失敗: {}", 路徑.display()))
    }

    /// 校驗傳入參數並補全默認值, 返回完整的參數映射表
    pub fn 解析參數(
        &self,
        配方名: &str,
        傳入參數: &BTreeMap<String, String>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        for 紐 in 傳入參數.keys() {
            if !self.params.contains_key(紐) {
                bail!("配方 [{}] 不接受未知參數: {}", 配方名, 紐);
            }
        }

        let mut 結果 = BTreeMap::new();
        for (紐, 定義) in &self.params {
            let 值 = 傳入參數
                .get(紐)
                .cloned()
                .or_else(|| 定義.default.clone());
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
                    bail!("配方 [{}] 缺少必填參數: {}", 配方名, 紐);
                }
                None => {}
            }
        }
        Ok(結果)
    }
}

/// 配方名錄中的單條配方條目
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub install: Option<安裝規則>,
    #[serde(default)]
    pub params: BTreeMap<String, 參數定義>,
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
    #[serde(default)]
    pub recipes: BTreeMap<String, 名錄配方項>,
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
        Self::從文本解析(&原文)
            .with_context(|| format!("解析配方名錄文件失敗: {}", 路徑.display()))
    }

    /// 合併附加名錄, 同名配方條目由新名錄覆蓋
    pub fn 合併(&mut self, 其他: 配方名錄) {
        for (配方名, 條目) in 其他.recipes {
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
    pub fn 套用至(&self, 基準: &工作場地, 顯式覆蓋: &顯式場地標記) -> 工作場地 {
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
    pub profile: BTreeMap<String, 場地配置檔>,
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
    pub fn 選取配置檔(&self, 配置檔名: Option<&str>) -> anyhow::Result<Option<&場地配置檔>> {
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
pub fn 展開佔位符(模板: &str, 參數表: &BTreeMap<String, String>) -> anyhow::Result<String> {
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
        assert_err!(配方說明::從文本解析("[profile.default]\nfrontend = \"squirrel\"\n"));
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
            assert_ok!(配置.選取配置檔(None))
                .and_then(|p| p.frontend.as_deref()),
            Some("auto")
        );
        assert_eq!(
            assert_ok!(配置.選取配置檔(Some("emacs-rime")))
                .and_then(|p| p.target_dir.as_deref()),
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

        // 缺少必填參數應報錯
        assert_err!(說明.解析參數("octagram", &BTreeMap::new()));

        // 傳入非法枚舉值應報錯
        let mut 非法參數 = BTreeMap::new();
        非法參數.insert("schema".into(), "luna_pinyin".into());
        非法參數.insert("variant".into(), "jp".into());
        assert_err!(說明.解析參數("octagram", &非法參數));

        // 傳入未知參數應報錯
        let mut 未知參數 = BTreeMap::new();
        未知參數.insert("schema".into(), "luna_pinyin".into());
        未知參數.insert("scheam".into(), "typo".into());
        assert_err!(說明.解析參數("octagram", &未知參數));

        // 正常補全默認值並正確展開 YAML 行內映射中的佔位符
        let mut 合法參數 = BTreeMap::new();
        合法參數.insert("schema".into(), "luna_pinyin".into());
        let 已解析 = assert_ok!(說明.解析參數("octagram", &合法參數));
        assert_eq!(已解析.get("variant").map(String::as_str), Some("hant"));

        let 展開依賴 = assert_ok!(展開佔位符(&說明.recipe.dependencies[0], &已解析));
        assert_eq!(展開依賴, "lotem/rime-octagram-data@hant");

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

        // 非法輸入應報錯
        assert_err!(配方引用::解析(""));
        assert_err!(配方引用::解析(":"));
        assert_err!(配方引用::解析("rime/plum:"));
        assert_err!(配方引用::解析("rime/plum:../secret"));
        assert_err!(配方引用::解析("rime/plum:sub/name"));
        assert_err!(配方引用::解析("rime/plum:a:b"));
    }

    #[test]
    fn 測試內置名錄元配方與合併覆蓋() {
        let mut 名錄 = 配方名錄::內置默認();

        // preset, extra, all 均爲無 source 的純元配方條目
        let 預設 = 名錄.recipes.get("preset").expect("內置名錄應包含 preset");
        assert!(預設.source.is_none());
        assert!(預設.dependencies.contains(&"prelude".to_string()));
        assert!(預設.dependencies.contains(&"luna-pinyin".to_string()));

        let 全部 = 名錄.recipes.get("all").expect("內置名錄應包含 all");
        assert!(全部.source.is_none());
        assert_eq!(全部.dependencies, vec![":preset", ":extra"]);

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

        // 合併附加名錄應覆蓋同名條目並新增條目
        let 附加 = assert_ok!(配方名錄::從文本解析(
            r#"
[recipes.custom]
name = "自定義集合"
dependencies = ["prelude", "my-pkg"]

[recipes.my-pkg]
name = "自定義包"
source = "lotem/rime-my-pkg"
"#
        ));
        名錄.合併(附加);
        let 自定義 = 名錄.recipes.get("custom").expect("合併後應包含 custom");
        assert_eq!(自定義.dependencies, vec!["prelude", "my-pkg"]);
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
}
