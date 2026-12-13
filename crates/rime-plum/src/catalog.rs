use anyhow::{bail, Context};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use toml_edit::{Array, DocumentMut, Item, Table, Value};

use crate::analyze::{
    按緩存與已提供資產分析目錄依賴, 掃描目錄資產, 探測目錄方案名稱, 格式化未決依賴摘要,
};
use crate::download::{下載參數, 下載配方包, 檢出倉庫分支};
use crate::manifest::{
    名錄配方項, 是本地路徑引用, 解析參數賦值, 配方依賴, 配方名錄
};
use crate::package::配方包;
use crate::recipe::配方名片;

/// 名錄候選項的分組分類 (按展示先後排序)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum 配方分類 {
    配方集,
    可定製配方,
    配方包,
}

impl 配方分類 {
    pub fn 標題(self) -> &'static str {
        match self {
            Self::配方集 => "配方集",
            Self::可定製配方 => "可定製配方",
            Self::配方包 => "配方包",
        }
    }
}

/// 經分類與排序後的名錄候選條目, 供命令行列表, 終端選單與圖形前端共用
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 名錄候選項 {
    pub 標識: String,
    pub 調用引用: String,
    pub 分類: 配方分類,
    pub 條目: 名錄配方項,
    /// 附帶的預填參數 (如命令行 `rime install -s :octagram schema=luna_pinyin`)
    pub 預填參數: BTreeMap<String, String>,
}

impl 名錄候選項 {
    pub fn 從名錄條目(
        標識: &str,
        條目: &名錄配方項,
        預填參數: BTreeMap<String, String>,
    ) -> Self {
        let 分類 = if !條目.params.is_empty() {
            配方分類::可定製配方
        } else if 條目.source.is_none() {
            配方分類::配方集
        } else {
            配方分類::配方包
        };
        let 調用引用 = if 條目.source.is_none() {
            format!(":{標識}")
        } else {
            標識.to_string()
        };
        Self {
            標識: 標識.to_string(),
            調用引用,
            分類,
            條目: 條目.clone(),
            預填參數,
        }
    }

    pub fn 中文名(&self) -> &str {
        self.條目.name.as_deref().unwrap_or("")
    }

    pub fn 簡短摘要(&self) -> &str {
        if let Some(ref 描述) = self.條目.description {
            描述.as_str()
        } else if let Some(ref 源) = self.條目.source {
            源.as_str()
        } else {
            ""
        }
    }

    pub fn 預填摘要(&self) -> String {
        self.預填參數
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn 仍有待填參數(&self) -> bool {
        self.條目
            .params
            .keys()
            .any(|紐| !self.預填參數.contains_key(紐))
    }

    pub fn 匹配關鍵字(&self, 小寫關鍵字: &str) -> bool {
        if self.標識.to_lowercase().contains(小寫關鍵字)
            || self.調用引用.to_lowercase().contains(小寫關鍵字)
        {
            return true;
        }
        if self
            .條目
            .name
            .as_deref()
            .is_some_and(|s| s.to_lowercase().contains(小寫關鍵字))
        {
            return true;
        }
        if self
            .條目
            .description
            .as_deref()
            .is_some_and(|s| s.to_lowercase().contains(小寫關鍵字))
        {
            return true;
        }
        if self
            .條目
            .source
            .as_deref()
            .is_some_and(|s| s.to_lowercase().contains(小寫關鍵字))
        {
            return true;
        }
        self.條目.params.iter().any(|(紐, 定義)| {
            紐.to_lowercase().contains(小寫關鍵字)
                || 定義
                    .description
                    .as_deref()
                    .is_some_and(|s| s.to_lowercase().contains(小寫關鍵字))
        })
    }
}

fn 校驗預填參數(
    調用引用: &str,
    條目: &名錄配方項,
    預填參數: &BTreeMap<String, String>,
) -> anyhow::Result<()> {
    for (紐, 值) in 預填參數 {
        let Some(定義) = 條目.params.get(紐) else {
            if 條目.params.is_empty() {
                bail!(
                    "配方 [{}] 不接受未知參數 [{}] (該配方不接受任何參數)",
                    調用引用,
                    紐
                );
            }
            let 可接受: Vec<&str> = 條目.params.keys().map(String::as_str).collect();
            bail!(
                "配方 [{}] 不接受未知參數 [{}] (支持參數: {})",
                調用引用,
                紐,
                可接受.join(", ")
            );
        };
        if !定義.values.is_empty() && !定義.values.contains(值) {
            bail!(
                "配方 [{}] 的參數 {} 值無效: {} (可選: {})",
                調用引用,
                紐,
                值,
                定義.values.join(", ")
            );
        }
    }
    Ok(())
}

fn 收集匹配全局參數(
    條目: &名錄配方項,
    全局預填: &BTreeMap<String, String>,
    顯式預填: &BTreeMap<String, String>,
) -> anyhow::Result<BTreeMap<String, String>> {
    let mut 結果 = BTreeMap::new();
    for (紐, 值) in 全局預填 {
        if let Some(定義) = 條目.params.get(紐) {
            if !定義.values.is_empty() && !定義.values.contains(值) {
                bail!(
                    "參數 {} 的值無效: {} (可選: {})",
                    紐,
                    值,
                    定義.values.join(", ")
                );
            }
            結果.insert(紐.clone(), 值.clone());
        }
    }
    for (紐, 值) in 顯式預填 {
        結果.insert(紐.clone(), 值.clone());
    }
    Ok(結果)
}

fn 收集元配方成員(
    名錄: &配方名錄,
    根標識: &str,
    有序結果: &mut Vec<String>,
    已訪問: &mut HashSet<String>,
) {
    if !已訪問.insert(根標識.to_string()) {
        return;
    }
    有序結果.push(根標識.to_string());
    let Some(條目) = 名錄.recipes.get(根標識) else {
        return;
    };
    // 僅展開元配方集 (source 爲空) 的成員列表, 不把具體配方包的內部傳遞依賴插隊到選單前部
    if 條目.source.is_some() {
        return;
    }
    for 依賴 in &條目.dependencies {
        let 原始引用 = match 依賴 {
            配方依賴::簡寫(s) => s.as_str(),
            配方依賴::調用(調用) => 調用.recipe.as_str(),
        };
        let 候選名 = 原始引用.strip_prefix(':').unwrap_or(原始引用);
        if 名錄.recipes.contains_key(候選名) {
            收集元配方成員(名錄, 候選名, 有序結果, 已訪問);
        }
    }
}

/// 將配方名錄整理爲候選列表:
/// - 不帶篩選詞時按分類穩定分組, 組內嚴格保持 TOML 源文件書寫順序;
/// - 傳入命令行參數時嚴格遵循命令行參數順序 (元配方按其 `dependencies` 順序展開), 並支持附帶 `紐=值` 預填參數.
pub fn 整理名錄條目(
    名錄: &配方名錄,
    篩選詞: &[String],
) -> anyhow::Result<Vec<名錄候選項>> {
    let mut 全局預填 = BTreeMap::new();
    let mut 請求列表: Vec<(String, BTreeMap<String, String>)> = Vec::new();

    for 原始詞 in 篩選詞 {
        let 詞 = 原始詞.trim();
        if 詞.is_empty() {
            continue;
        }
        if let Some((紐, 值)) = 解析參數賦值(詞) {
            if let Some((目標詞, 參數表)) = 請求列表.last_mut() {
                if 參數表.contains_key(紐) {
                    bail!("候選 [{}] 重複指定了參數: {}", 目標詞, 紐);
                }
                參數表.insert(紐.to_string(), 值.to_string());
            } else {
                if 全局預填.contains_key(紐) {
                    bail!("重複指定了參數: {}", 紐);
                }
                全局預填.insert(紐.to_string(), 值.to_string());
            }
        } else {
            請求列表.push((詞.to_string(), BTreeMap::new()));
        }
    }

    let mut 全部默認: Vec<名錄候選項> = 名錄
        .recipes
        .iter()
        .map(|(標識, 條目)| 名錄候選項::從名錄條目(標識, 條目, BTreeMap::new()))
        .collect();
    // 穩定按分類分組: 各分組內部嚴格保留 TOML 源文件定義順序
    全部默認.sort_by_key(|項| 項.分類);

    if 請求列表.is_empty() {
        for 項 in &mut 全部默認 {
            項.預填參數 = 收集匹配全局參數(&項.條目, &全局預填, &BTreeMap::new())?;
        }
        return Ok(全部默認);
    }

    let mut 結果: Vec<名錄候選項> = Vec::new();
    let mut 已收錄無參: HashSet<String> = HashSet::new();
    let mut 已收錄帶參: HashSet<(String, BTreeMap<String, String>)> = HashSet::new();

    let 加入候選 = |結果: &mut Vec<名錄候選項>,
                    已收錄無參: &mut HashSet<String>,
                    已收錄帶參: &mut HashSet<(String, BTreeMap<String, String>)>,
                    項: 名錄候選項| {
        if 項.預填參數.is_empty() {
            if 已收錄無參.insert(項.標識.clone()) {
                結果.push(項);
            }
        } else if 已收錄帶參.insert((項.標識.clone(), 項.預填參數.clone())) {
            結果.push(項);
        }
    };

    for (詞, 顯式預填) in 請求列表 {
        let 去冒號 = 詞.strip_prefix(':').unwrap_or(&詞);
        if let Some(條目) = 名錄.recipes.get(去冒號) {
            let 基準 = 名錄候選項::從名錄條目(去冒號, 條目, BTreeMap::new());
            校驗預填參數(&基準.調用引用, 條目, &顯式預填)?;
            if 條目.source.is_none()
                && 條目.params.is_empty()
                && !條目.dependencies.is_empty()
                && 顯式預填.is_empty()
            {
                let mut 有序成員 = Vec::new();
                let mut 已訪問 = HashSet::new();
                收集元配方成員(名錄, 去冒號, &mut 有序成員, &mut 已訪問);
                for 成員名 in 有序成員 {
                    if let Some(成員條目) = 名錄.recipes.get(&成員名) {
                        let 預填 = 收集匹配全局參數(成員條目, &全局預填, &BTreeMap::new())?;
                        加入候選(
                            &mut 結果,
                            &mut 已收錄無參,
                            &mut 已收錄帶參,
                            名錄候選項::從名錄條目(&成員名, 成員條目, 預填),
                        );
                    }
                }
            } else {
                let 預填 = 收集匹配全局參數(條目, &全局預填, &顯式預填)?;
                加入候選(
                    &mut 結果,
                    &mut 已收錄無參,
                    &mut 已收錄帶參,
                    名錄候選項::從名錄條目(去冒號, 條目, 預填),
                );
            }
            continue;
        }

        let 小寫詞 = 詞.to_lowercase();
        let 命中項列表: Vec<&名錄候選項> = 全部默認
            .iter()
            .filter(|項| 項.匹配關鍵字(&小寫詞))
            .collect();
        if !顯式預填.is_empty() && !命中項列表.is_empty() {
            let 有接受者 = 命中項列表
                .iter()
                .any(|項| 顯式預填.keys().all(|紐| 項.條目.params.contains_key(紐)));
            if !有接受者 {
                let 紐列表: Vec<&str> = 顯式預填.keys().map(String::as_str).collect();
                bail!(
                    "篩選詞 [{}] 命中的配方均不接受參數: {}",
                    詞,
                    紐列表.join(", ")
                );
            }
        }
        for 項 in 命中項列表 {
            let 預填 = if 顯式預填.is_empty() {
                收集匹配全局參數(&項.條目, &全局預填, &BTreeMap::new())?
            } else if 顯式預填.keys().all(|紐| 項.條目.params.contains_key(紐)) {
                校驗預填參數(&項.調用引用, &項.條目, &顯式預填)?;
                收集匹配全局參數(&項.條目, &全局預填, &顯式預填)?
            } else {
                收集匹配全局參數(&項.條目, &全局預填, &BTreeMap::new())?
            };
            加入候選(
                &mut 結果,
                &mut 已收錄無參,
                &mut 已收錄帶參,
                名錄候選項::從名錄條目(&項.標識, &項.條目, 預填),
            );
        }
    }

    Ok(結果)
}

/// 同步或收錄 `catalog.toml` 時的選項
#[derive(Debug, Clone, Default)]
pub struct 同步名錄選項 {
    pub 不下載: bool,
    pub 白跑: bool,
    pub 僅檢查: bool,
    pub 下載參數: 下載參數,
}

/// `同步配方名錄` 的執行結果
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct 名錄同步結果 {
    pub 已掃描條目數: usize,
    pub 已變更條目: Vec<String>,
    pub 跳過條目: Vec<String>,
    pub 有變更: bool,
    pub 更新後原文: String,
}

/// `向名錄收錄配方` 的執行結果
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct 收錄配方結果 {
    pub 標識: String,
    pub 來源: String,
    pub 顯示名稱: Option<String>,
    pub 依賴列表: Vec<String>,
    pub 提供資產: Vec<String>,
    pub 未決依賴: Vec<String>,
    pub 更新後原文: String,
}

fn 構造美觀字符串數組(元素列: &[String]) -> Array {
    let mut arr = Array::new();
    if 元素列.len() <= 1 {
        for 項 in 元素列 {
            arr.push(項.as_str());
        }
        return arr;
    }
    for 項 in 元素列 {
        let mut val = Value::from(項.as_str());
        val.decor_mut().set_prefix("\n  ");
        arr.push_formatted(val);
    }
    arr.set_trailing(",\n");
    arr.set_trailing_comma(false);
    arr
}

fn 準備倉庫目錄用於名錄掃描(
    源文本: &str,
    基準目錄: Option<&Path>,
    下載場地: &Path,
    選項: &同步名錄選項,
    已同步倉庫: &mut HashSet<(String, String)>,
) -> anyhow::Result<Option<PathBuf>> {
    let 源 = 源文本.trim();
    if 源.is_empty() {
        return Ok(None);
    }
    if 是本地路徑引用(源) {
        let 展開 = crate::展開家目錄(Path::new(源));
        let 完整 = if 展開.is_relative() {
            match 基準目錄 {
                Some(基準) => 基準.join(&展開),
                None => 展開,
            }
        } else {
            展開
        };
        return Ok(if 完整.is_dir() { Some(完整) } else { None });
    }

    let 名片: 配方名片 = 源
        .parse()
        .with_context(|| format!("無效的配方名片: {}", 源))?;
    let 倉庫紐 = (名片.方家.clone(), 名片.名字.clone());
    if !選項.不下載 && !已同步倉庫.contains(&倉庫紐) {
        下載配方包(std::slice::from_ref(&名片), 下載場地, &選項.下載參數)?;
        已同步倉庫.insert(倉庫紐);
    }
    let 包 = 配方包 {
        配方: 名片,
        倉庫域名: 選項.下載參數.倉庫域名(),
    };
    let 本地倉庫 = 包.本地路徑(下載場地);
    if !本地倉庫.is_dir() {
        return Ok(None);
    }
    // 檢出對應分支屬於純本地 Git 操作 (帶髒工作區防呆), 確保 --no-download 下同倉多分支條目也能掃描各自資產
    檢出倉庫分支(&本地倉庫, 包.倉庫分支())?;
    Ok(Some(本地倉庫))
}

fn 讀取條目現有provides(表: &Table) -> Vec<String> {
    表.get("provides")
        .and_then(Item::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 無損刷新既有 `catalog.toml` 中各含 `source` 條目的 `provides` 資產列表:
/// - 使用 `toml_edit` 原地編輯, 完整保留文件中的所有手寫註釋, 空行與排版順序;
/// - 僅在 `provides` 內容實際發生變動時才改寫對應條目;
/// - 若 `白跑` 或 `僅檢查` 爲 true, 絕不改動磁盤文件.
pub fn 同步配方名錄(
    名錄路徑: &Path,
    下載場地: &Path,
    選項: &同步名錄選項,
) -> anyhow::Result<名錄同步結果> {
    let 原文 = fs::read_to_string(名錄路徑)
        .with_context(|| format!("無法讀取配方名錄文件: {}", 名錄路徑.display()))?;
    // 先以嚴格結構體校驗語法有效性
    let 名錄 = 配方名錄::從文本解析(&原文)
        .with_context(|| format!("解析配方名錄文件失敗: {}", 名錄路徑.display()))?;
    let mut 文檔: DocumentMut = 原文
        .parse()
        .with_context(|| format!("解析 TOML 文檔樹失敗: {}", 名錄路徑.display()))?;

    let 基準目錄 = 名錄路徑.parent();
    let mut 已同步倉庫 = HashSet::new();
    let mut 已掃描條目數 = 0usize;
    let mut 已變更條目 = Vec::new();
    let mut 跳過條目 = Vec::new();

    for (標識, 條目) in &名錄.recipes {
        let Some(ref 源文本) = 條目.source else {
            continue;
        };
        let 倉庫目錄 = match 準備倉庫目錄用於名錄掃描(
            源文本,
            基準目錄,
            下載場地,
            選項,
            &mut 已同步倉庫,
        )? {
            Some(dir) => dir,
            None => {
                log::warn!(
                    "名錄條目 [{}] ({}) 本地尚無緩存倉庫, 已跳過掃描",
                    標識,
                    源文本
                );
                跳過條目.push(標識.clone());
                continue;
            }
        };

        let 掃描 = 掃描目錄資產(&倉庫目錄)?;
        已掃描條目數 += 1;
        let 最新provides: Vec<String> = 掃描.自有資產.iter().map(ToString::to_string).collect();

        let Some(條目表) = 文檔
            .get_mut("recipes")
            .and_then(Item::as_table_like_mut)
            .and_then(|t| t.get_mut(標識))
            .and_then(Item::as_table_mut)
        else {
            continue;
        };

        let 舊provides = 讀取條目現有provides(條目表);
        if 舊provides == 最新provides {
            continue;
        }

        if 最新provides.is_empty() {
            條目表.remove("provides");
        } else {
            條目表.insert(
                "provides",
                Item::Value(Value::Array(構造美觀字符串數組(&最新provides))),
            );
        }
        已變更條目.push(標識.clone());
    }

    let 有變更 = !已變更條目.is_empty();
    let 更新後原文 = 文檔.to_string();

    if 有變更 && !選項.白跑 && !選項.僅檢查 {
        fs::write(名錄路徑, &更新後原文)
            .with_context(|| format!("寫回配方名錄文件失敗: {}", 名錄路徑.display()))?;
    }

    Ok(名錄同步結果 {
        已掃描條目數,
        已變更條目,
        跳過條目,
        有變更,
        更新後原文,
    })
}

fn 推導默認配方標識(倉庫來源: &str) -> anyhow::Result<String> {
    let 文本 = 倉庫來源.trim();
    if 是本地路徑引用(文本) {
        let 名 = Path::new(文本)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("local-recipe");
        return Ok(名
            .to_ascii_lowercase()
            .strip_prefix("rime-")
            .unwrap_or(&名.to_ascii_lowercase())
            .to_string());
    }
    let 名片: 配方名片 = 文本.parse()?;
    let 小寫 = 名片.名字.to_ascii_lowercase();
    let 去前綴 = 小寫.strip_prefix("rime-").unwrap_or(&小寫);
    if 去前綴.is_empty() {
        Ok(小寫)
    } else {
        Ok(去前綴.to_string())
    }
}

/// 向指定 `catalog.toml` 收錄新配方包 (自動掃描其 `provides`, 結合名錄推斷 `dependencies`,
/// 嘗試讀取首個方案的中文名, 並使用 `toml_edit` 無損追加條目以保留原有註釋)
pub fn 向名錄收錄配方(
    名錄路徑: &Path,
    倉庫來源: &str,
    自定標識: Option<&str>,
    自定名稱: Option<&str>,
    下載場地: &Path,
    選項: &同步名錄選項,
) -> anyhow::Result<收錄配方結果> {
    let 來源文本 = 倉庫來源.trim();
    if 來源文本.is_empty() {
        bail!("配方來源不能爲空");
    }

    let (mut 文檔, 既有目標名錄) = if 名錄路徑.is_file() {
        let 原文 = fs::read_to_string(名錄路徑)
            .with_context(|| format!("無法讀取配方名錄文件: {}", 名錄路徑.display()))?;
        let 名錄 = 配方名錄::從文本解析(&原文)
            .with_context(|| format!("解析配方名錄文件失敗: {}", 名錄路徑.display()))?;
        let doc: DocumentMut = 原文
            .parse()
            .with_context(|| format!("解析 TOML 文檔樹失敗: {}", 名錄路徑.display()))?;
        (doc, 名錄)
    } else {
        let mut doc = DocumentMut::new();
        doc.decor_mut()
            .set_prefix("# Rime 配方名錄 (由 `rime catalog add` 創建)\n\n");
        (doc, 配方名錄::default())
    };

    let 標識 = match 自定標識.map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => id.to_string(),
        None => 推導默認配方標識(來源文本)?,
    };
    if 既有目標名錄.recipes.contains_key(&標識) {
        bail!(
            "名錄 {} 中已存在條目 [{}] (若要刷新其 provides 請使用 `rime catalog sync`, 或通過 --id 指定其他標識)",
            名錄路徑.display(),
            標識
        );
    }

    let 基準目錄 = 名錄路徑.parent();
    let mut 已同步倉庫 = HashSet::new();
    let 倉庫目錄 =
        準備倉庫目錄用於名錄掃描(來源文本, 基準目錄, 下載場地, 選項, &mut 已同步倉庫)?.ok_or_else(
            || {
                anyhow::anyhow!(
                    "找不到配方包本地倉庫 [{}] (請移除 --no-download 或先執行下載)",
                    來源文本
                )
            },
        )?;

    // 結合內置默認名錄 + 目標 catalog.toml + 本地 pkg/ 緩存進行依賴分析
    let mut 查詢名錄 = 配方名錄::內置默認();
    查詢名錄.合併(既有目標名錄);
    let 報告 = 按緩存與已提供資產分析目錄依賴(
        &倉庫目錄,
        &查詢名錄,
        Some(下載場地),
        &BTreeSet::new(),
    )?;

    let 顯示名稱 = 自定名稱
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| 探測目錄方案名稱(&倉庫目錄));
    let 依賴列表 = 報告.唯一命中配方列表();
    let 提供資產: Vec<String> = 報告.自有資產.iter().map(ToString::to_string).collect();
    let 未決依賴: Vec<String> = 報告
        .需確認項列表()
        .into_iter()
        .map(格式化未決依賴摘要)
        .collect();

    // 確保頂層 [recipes] 隱式父表存在
    if !文檔.contains_key("recipes") {
        let mut recipes_tbl = Table::new();
        recipes_tbl.set_implicit(true);
        文檔.insert("recipes", Item::Table(recipes_tbl));
    }

    let mut 新條目 = Table::new();
    if let Some(ref 名稱) = 顯示名稱 {
        新條目.insert("name", Item::Value(Value::from(名稱.as_str())));
    }
    新條目.insert("source", Item::Value(Value::from(來源文本)));
    if !依賴列表.is_empty() {
        新條目.insert(
            "dependencies",
            Item::Value(Value::Array(構造美觀字符串數組(&依賴列表))),
        );
    }
    if !提供資產.is_empty() {
        新條目.insert(
            "provides",
            Item::Value(Value::Array(構造美觀字符串數組(&提供資產))),
        );
    }

    if let Some(recipes_tbl) = 文檔.get_mut("recipes").and_then(Item::as_table_like_mut) {
        recipes_tbl.insert(&標識, Item::Table(新條目));
    }

    let 更新後原文 = 文檔.to_string();
    if !選項.白跑 {
        if let Some(父目錄) = 名錄路徑.parent() {
            if !父目錄.as_os_str().is_empty() {
                fs::create_dir_all(父目錄)?;
            }
        }
        fs::write(名錄路徑, &更新後原文)
            .with_context(|| format!("寫回配方名錄文件失敗: {}", 名錄路徑.display()))?;
    }

    Ok(收錄配方結果 {
        標識,
        來源: 來源文本.to_string(),
        顯示名稱,
        依賴列表,
        提供資產,
        未決依賴,
        更新後原文,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};

    #[test]
    fn 測試名錄整理分類與命令行保序與預填參數() {
        let 名錄 = 配方名錄::內置默認();

        // 1. 不帶參數運行時: 嚴格按 TOML 源文件順序 (組內不做字母重排)
        let 全部 = assert_ok!(整理名錄條目(&名錄, &[]));
        assert!(!全部.is_empty());
        assert_eq!(全部[0].調用引用, ":preset");
        assert_eq!(全部[1].調用引用, ":extra");
        assert_eq!(全部[2].調用引用, ":all");
        let 首個可定製 = 全部
            .iter()
            .position(|x| x.分類 == 配方分類::可定製配方)
            .expect("應包含可定製配方");
        let 首個配方包 = 全部
            .iter()
            .position(|x| x.分類 == 配方分類::配方包)
            .expect("應包含配方包");
        assert!(首個可定製 < 首個配方包);
        assert_eq!(全部[首個可定製].調用引用, ":octagram");
        // 配方包內同樣遵循 default_catalog.toml 定義順序 (prelude -> essay -> luna-pinyin)
        assert_eq!(全部[首個配方包].調用引用, "prelude");
        assert_eq!(全部[首個配方包 + 1].調用引用, "essay");
        assert_eq!(全部[首個配方包 + 2].調用引用, "luna-pinyin");

        // 自定義名錄與 [params] 同樣原樣保留非字母序書寫順序
        let 自定義名錄 = assert_ok!(配方名錄::從文本解析(
            r#"
[recipes.zeta-set]
name = "排頭集合"
dependencies = ["pkg-b"]

[recipes.alpha-set]
name = "排尾集合"
dependencies = ["pkg-a"]

[recipes.pkg-z]
name = "排頭包"
source = "acme/pkg-z"

[recipes.pkg-a]
name = "排尾包"
source = "acme/pkg-a"

[recipes.custom]
name = "自訂參"
[recipes.custom.params]
zeta = { required = true }
alpha = { default = "ok" }
"#
        ));
        let 自定義候選 = assert_ok!(整理名錄條目(&自定義名錄, &[]));
        let 自定義順序: Vec<&str> = 自定義候選.iter().map(|x| x.標識.as_str()).collect();
        assert_eq!(
            自定義順序,
            vec!["zeta-set", "alpha-set", "custom", "pkg-z", "pkg-a"]
        );
        let 參數順序: Vec<&str> = 自定義名錄.recipes["custom"]
            .params
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(參數順序, vec!["zeta", "alpha"]);

        // 2. 帶命令行參數時嚴格按命令行參數順序排列, 元配方按 dependencies 順序展開並去重
        let 保序 = assert_ok!(整理名錄條目(
            &名錄,
            &["luna-pinyin".into(), ":octagram".into(), ":preset".into()]
        ));
        let 保序標識: Vec<&str> = 保序.iter().map(|x| x.標識.as_str()).collect();
        assert_eq!(
            保序標識,
            vec![
                "luna-pinyin",
                "octagram",
                "preset",
                "prelude",
                "essay",
                "bopomofo",
                "cangjie",
                "quick",
                "stroke",
                "terra-pinyin",
            ]
        );

        // 3. 單獨傳入 :preset 應讓 :preset 置首, 後隨其 dependencies 定義順序
        let 預設列表 = assert_ok!(整理名錄條目(&名錄, &[":preset".into()]));
        let 預設標識: Vec<&str> = 預設列表.iter().map(|x| x.標識.as_str()).collect();
        assert_eq!(
            預設標識,
            vec![
                "preset",
                "prelude",
                "essay",
                "luna-pinyin",
                "bopomofo",
                "cangjie",
                "quick",
                "stroke",
                "terra-pinyin",
            ]
        );

        // 4. 關鍵字篩選同時匹配標識與中文名稱
        let 拼音列表 = assert_ok!(整理名錄條目(&名錄, &["拼音".into()]));
        let 標識集: Vec<&str> = 拼音列表.iter().map(|x| x.標識.as_str()).collect();
        assert!(標識集.contains(&"luna-pinyin"));
        assert!(標識集.contains(&"terra-pinyin"));
        assert!(標識集.contains(&"cantonese"));
        assert!(!標識集.contains(&"wubi"));

        // 5. 支持命令行附帶預填參數, 並支持對同一帶參配方給出多組不同預填項
        let 帶參候選 = assert_ok!(整理名錄條目(
            &名錄,
            &[
                ":octagram".into(),
                "schema=luna_pinyin".into(),
                ":octagram".into(),
                "schema=double_pinyin".into(),
                "variant=hans".into(),
                "prelude".into(),
            ]
        ));
        assert_eq!(帶參候選.len(), 3);
        assert_eq!(帶參候選[0].調用引用, ":octagram");
        assert_eq!(
            帶參候選[0].預填參數,
            BTreeMap::from([("schema".into(), "luna_pinyin".into())])
        );
        assert!(帶參候選[0].仍有待填參數());
        assert_eq!(帶參候選[1].調用引用, ":octagram");
        assert_eq!(
            帶參候選[1].預填參數,
            BTreeMap::from([
                ("schema".into(), "double_pinyin".into()),
                ("variant".into(), "hans".into()),
            ])
        );
        assert!(!帶參候選[1].仍有待填參數());
        assert_eq!(帶參候選[2].調用引用, "prelude");

        // 未知預填參數與非法枚舉值即時報錯防呆
        assert_err!(整理名錄條目(
            &名錄,
            &[":octagram".into(), "scheam=luna_pinyin".into()]
        ));
        assert_err!(整理名錄條目(
            &名錄,
            &[":octagram".into(), "variant=jp".into()]
        ));
        assert_err!(整理名錄條目(
            &名錄,
            &["prelude".into(), "schema=luna_pinyin".into()]
        ));
    }

    #[test]
    fn 測試同步配方名錄_保留手寫註釋並刷新provides() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let 倉庫目錄 = 下載場地.join("acme").join("rime-demo");
        fs::create_dir_all(倉庫目錄.join("opencc")).unwrap();
        fs::write(
            倉庫目錄.join("demo.schema.yaml"),
            "schema:\n  schema_id: demo\n  name: 示例方案\n",
        )
        .unwrap();
        fs::write(倉庫目錄.join("demo.dict.yaml"), "---\nname: demo\n...\n").unwrap();
        fs::write(倉庫目錄.join("opencc/demo.json"), "{}").unwrap();

        let 名錄路徑 = tmp.path().join("catalog.toml");
        let 原文 = r#"# 頂部手寫註釋必須保留

[recipes.preset]
# 元配方集不應被觸動
name = "預設集合"
dependencies = ["demo"]

[recipes.demo]
name = "示例方案" # 行內註釋保留
source = "acme/rime-demo"
provides = ["schema:old_demo"]
"#;
        fs::write(&名錄路徑, 原文).unwrap();

        // 1. --check 模式應檢測到過時且不改寫文件
        let 檢查結果 = assert_ok!(同步配方名錄(
            &名錄路徑,
            &下載場地,
            &同步名錄選項 {
                不下載: true,
                白跑: false,
                僅檢查: true,
                ..Default::default()
            }
        ));
        assert!(檢查結果.有變更);
        assert_eq!(檢查結果.已變更條目, vec!["demo"]);
        assert_eq!(fs::read_to_string(&名錄路徑).unwrap(), 原文);

        // 2. 實際同步寫回: 保留所有手寫註釋並精準更新 provides
        let 同步結果 = assert_ok!(同步配方名錄(
            &名錄路徑,
            &下載場地,
            &同步名錄選項 {
                不下載: true,
                白跑: false,
                僅檢查: false,
                ..Default::default()
            }
        ));
        assert!(同步結果.有變更);
        let 新原文 = fs::read_to_string(&名錄路徑).unwrap();
        assert!(新原文.contains("# 頂部手寫註釋必須保留"));
        assert!(新原文.contains("# 元配方集不應被觸動"));
        assert!(新原文.contains("# 行內註釋保留"));
        assert!(新原文.contains("schema:demo"));
        assert!(新原文.contains("dict:demo"));
        assert!(新原文.contains("opencc:demo.json"));
        assert!(!新原文.contains("schema:old_demo"));

        // 3. 再次同步應冪等無變更
        let 二次結果 = assert_ok!(同步配方名錄(
            &名錄路徑,
            &下載場地,
            &同步名錄選項 {
                不下載: true,
                白跑: false,
                僅檢查: true,
                ..Default::default()
            }
        ));
        assert!(!二次結果.有變更);
    }

    #[test]
    fn 測試向名錄收錄配方_自動推導標識名稱依賴與provides並保留註釋() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let 倉庫目錄 = 下載場地.join("lotem").join("rime-combo-jyutping");
        fs::create_dir_all(&倉庫目錄).unwrap();
        fs::write(
            倉庫目錄.join("combo_jyutping.schema.yaml"),
            r#"
schema:
  schema_id: combo_jyutping
  name: 宮保粵拼
  dependencies:
    - jyut6ping3
key_binder:
  __include: default:/key_binder
__patch:
  - combo_jyutping.custom:/patch?
"#,
        )
        .unwrap();

        let 名錄路徑 = tmp.path().join("catalog.toml");
        fs::write(
            &名錄路徑,
            "# 原有手寫註釋\n\n[recipes.prelude]\nsource = \"rime/rime-prelude\"\n",
        )
        .unwrap();

        let 結果 = assert_ok!(向名錄收錄配方(
            &名錄路徑,
            "lotem/rime-combo-jyutping",
            None,
            None,
            &下載場地,
            &同步名錄選項 {
                不下載: true,
                白跑: false,
                僅檢查: false,
                ..Default::default()
            }
        ));
        assert_eq!(結果.標識, "combo-jyutping");
        assert_eq!(結果.顯示名稱.as_deref(), Some("宮保粵拼"));
        assert!(結果.依賴列表.contains(&"prelude".to_string()));
        assert!(結果.依賴列表.contains(&"cantonese".to_string()));
        assert_eq!(結果.提供資產, vec!["schema:combo_jyutping"]);
        assert!(結果.未決依賴.is_empty());

        let 新原文 = fs::read_to_string(&名錄路徑).unwrap();
        assert!(新原文.contains("# 原有手寫註釋"));
        let 解析名錄 = assert_ok!(配方名錄::從文件讀取(&名錄路徑));
        let 條目 = &解析名錄.recipes["combo-jyutping"];
        assert_eq!(條目.name.as_deref(), Some("宮保粵拼"));
        assert_eq!(條目.source.as_deref(), Some("lotem/rime-combo-jyutping"));
        assert_eq!(條目.provides, vec!["schema:combo_jyutping"]);

        // 重複收錄同一標識應報錯防呆
        assert_err!(向名錄收錄配方(
            &名錄路徑,
            "lotem/rime-combo-jyutping",
            None,
            None,
            &下載場地,
            &同步名錄選項 {
                不下載: true,
                白跑: false,
                僅檢查: false,
                ..Default::default()
            }
        ));

        // 首次新建名錄文件時, 檔案頭註釋應位於頂部而非文件末尾
        let 新建名錄路徑 = tmp.path().join("fresh_catalog.toml");
        let 新建結果 = assert_ok!(向名錄收錄配方(
            &新建名錄路徑,
            "lotem/rime-combo-jyutping",
            None,
            None,
            &下載場地,
            &同步名錄選項 {
                不下載: true,
                白跑: false,
                僅檢查: false,
                ..Default::default()
            }
        ));
        assert!(
            新建結果.更新後原文.starts_with(
                "# Rime 配方名錄 (由 `rime catalog add` 創建)\n\n[recipes.combo-jyutping]\n"
            ),
            "新建名錄時頭註釋應位於最頂部, 實際內容:\n{}",
            新建結果.更新後原文
        );
    }
}
