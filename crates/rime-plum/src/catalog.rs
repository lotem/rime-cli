use anyhow::bail;
use std::collections::{BTreeMap, HashSet};

use crate::manifest::{名錄配方項, 解析參數賦值, 配方依賴, 配方名錄};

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
            if 條目.source.is_none() && !條目.dependencies.is_empty() && 顯式預填.is_empty()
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
}
