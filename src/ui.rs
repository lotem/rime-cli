use anyhow::{anyhow, bail};
use console::{measure_text_width, style, truncate_str, Key, Term};
use std::collections::{BTreeMap, HashSet};
use std::io::{self, BufRead, IsTerminal, Write};

use crate::manifest::{
    名錄配方項, 處方步驟, 解析參數賦值, 配方依賴, 配方名錄, 配方調用
};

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

/// 經分類與排序後的名錄候選條目, 供 `rime list` 與 `--select` 交互選單共用
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 名錄候選項 {
    pub 標識: String,
    pub 調用引用: String,
    pub 分類: 配方分類,
    pub 條目: 名錄配方項,
    /// 命令行緊隨候選配方附帶的預填參數 (如 `rime install -s :octagram schema=luna_pinyin`)
    pub 預填參數: BTreeMap<String, String>,
}

impl 名錄候選項 {
    fn 從名錄條目(
        標識: &str, 條目: &名錄配方項, 預填參數: BTreeMap<String, String>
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

    fn 中文名(&self) -> &str {
        self.條目.name.as_deref().unwrap_or("")
    }

    fn 簡短摘要(&self) -> &str {
        if let Some(ref 描述) = self.條目.description {
            描述.as_str()
        } else if let Some(ref 源) = self.條目.source {
            源.as_str()
        } else {
            ""
        }
    }

    fn 預填摘要(&self) -> String {
        self.預填參數
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn 仍有待填參數(&self) -> bool {
        self.條目
            .params
            .keys()
            .any(|紐| !self.預填參數.contains_key(紐))
    }

    fn 匹配關鍵字(&self, 小寫關鍵字: &str) -> bool {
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

fn 右補空格(文本: &str, 目標寬度: usize) -> String {
    let 寬度 = measure_text_width(文本);
    if 寬度 >= 目標寬度 {
        文本.to_string()
    } else {
        format!("{}{}", 文本, " ".repeat(目標寬度 - 寬度))
    }
}

fn 格式化參數概要(條目: &名錄配方項) -> String {
    條目
        .params
        .iter()
        .map(|(紐, 定義)| {
            let mut 片段 = String::new();
            片段.push_str(紐);
            if 定義.required {
                片段.push('*');
            } else if let Some(ref 默認) = 定義.default {
                片段.push('=');
                片段.push_str(默認);
            }
            if !定義.values.is_empty() {
                片段.push_str(&format!(" [{}]", 定義.values.join("|")));
            }
            if let Some(ref 描述) = 定義.description {
                片段.push_str(&format!(" ({})", 描述));
            }
            片段
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn 格式化依賴項(依賴: &配方依賴) -> String {
    match 依賴 {
        配方依賴::簡寫(s) => s.clone(),
        配方依賴::調用(調用) => {
            if 調用.params.is_empty() {
                調用.recipe.clone()
            } else {
                let 參數段 = 調用
                    .params
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("{} {}", 調用.recipe, 參數段)
            }
        }
    }
}

/// 格式化名錄條目列表, 供 `rime list` 與 `rime list --long` 輸出
/// (`按分類分組` 爲 true 時印出 `[配方集]` 等分組標題; 爲 false 時嚴格按列表原序平鋪展示)
pub fn 格式化名錄列表(
    候選列表: &[名錄候選項], 詳情模式: bool, 按分類分組: bool
) -> String {
    if 候選列表.is_empty() {
        return "當前名錄中未找到匹配的配方\n".to_string();
    }

    let 引用欄寬 = 候選列表
        .iter()
        .map(|項| measure_text_width(&項.調用引用))
        .max()
        .unwrap_or(10)
        .clamp(10, 24);
    let 名稱欄寬 = 候選列表
        .iter()
        .map(|項| measure_text_width(項.中文名()))
        .max()
        .unwrap_or(10)
        .clamp(10, 22);

    let mut 輸出 = String::new();
    let mut 上一分類: Option<配方分類> = None;

    for 項 in 候選列表 {
        if 按分類分組 && 上一分類 != Some(項.分類) {
            if 上一分類.is_some() {
                輸出.push('\n');
            }
            輸出.push_str(&format!("[{}]\n", 項.分類.標題()));
            上一分類 = Some(項.分類);
        }

        if 詳情模式 {
            let 引用列 = 右補空格(&項.調用引用, 引用欄寬);
            if 項.中文名().is_empty() {
                輸出.push_str(&format!("  {}\n", 項.調用引用));
            } else {
                輸出.push_str(&format!("  {}  {}\n", 引用列, 項.中文名()));
            }
            if let Some(ref 描述) = 項.條目.description {
                輸出.push_str(&format!("    說明: {}\n", 描述));
            }
            if let Some(ref 源) = 項.條目.source {
                輸出.push_str(&format!("    倉庫: {}\n", 源));
            }
            if !項.條目.dependencies.is_empty() {
                let 依賴列表: Vec<String> = 項.條目.dependencies.iter().map(格式化依賴項).collect();
                輸出.push_str(&format!("    依賴: {}\n", 依賴列表.join(", ")));
            }
            if !項.條目.params.is_empty() {
                輸出.push_str("    參數:\n");
                for (紐, 定義) in &項.條目.params {
                    let mut 屬性 = Vec::new();
                    if 定義.required {
                        屬性.push("必填".to_string());
                    }
                    if let Some(ref 默認) = 定義.default {
                        屬性.push(format!("默認: {默認}"));
                    }
                    if !定義.values.is_empty() {
                        屬性.push(format!("可選: {}", 定義.values.join(", ")));
                    }
                    let 屬性文本 = if 屬性.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", 屬性.join("; "))
                    };
                    let 描述文本 = 定義
                        .description
                        .as_deref()
                        .map(|d| format!(": {d}"))
                        .unwrap_or_default();
                    輸出.push_str(&format!("      - {紐}{屬性文本}{描述文本}\n"));
                }
            }
        } else {
            let 引用列 = 右補空格(&項.調用引用, 引用欄寬);
            let 名稱列 = 右補空格(項.中文名(), 名稱欄寬);
            let 摘要 = 項.簡短摘要();
            if 摘要.is_empty() {
                輸出.push_str(&format!("  {}  {}\n", 引用列, 項.中文名()));
            } else {
                輸出.push_str(&format!("  {}  {}  {}\n", 引用列, 名稱列, 摘要));
            }
            if !項.條目.params.is_empty() {
                let 縮進 = " ".repeat(引用欄寬 + 4);
                輸出.push_str(&format!("{}參數: {}\n", 縮進, 格式化參數概要(&項.條目)));
            }
        }
    }

    輸出
}

/// 解析非 TTY 文本交互輸入的編號, 區間 (`1-3`) 或配方標識 (空格/逗號分隔)
pub fn 解析編號選擇(
    輸入: &str, 候選列表: &[名錄候選項]
) -> anyhow::Result<Vec<usize>> {
    let mut 結果 = Vec::new();
    let mut 已收錄 = HashSet::new();
    let 總數 = 候選列表.len();

    for 詞 in 輸入
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
    {
        if let Some((左, 右)) = 詞.split_once('-') {
            if let (Ok(起), Ok(止)) = (左.parse::<usize>(), 右.parse::<usize>()) {
                if 起 == 0 || 止 == 0 || 起 > 止 || 止 > 總數 {
                    bail!("無效的編號區間 [{}] (有效範圍: 1-{})", 詞, 總數);
                }
                for 編號 in 起..=止 {
                    if 已收錄.insert(編號 - 1) {
                        結果.push(編號 - 1);
                    }
                }
                continue;
            }
        }

        if let Ok(編號) = 詞.parse::<usize>() {
            if 編號 == 0 || 編號 > 總數 {
                bail!("無效的編號 [{}] (有效範圍: 1-{})", 詞, 總數);
            }
            if 已收錄.insert(編號 - 1) {
                結果.push(編號 - 1);
            }
            continue;
        }

        if let Some(位置) = 候選列表
            .iter()
            .position(|項| 項.標識.eq_ignore_ascii_case(詞) || 項.調用引用.eq_ignore_ascii_case(詞))
        {
            if 已收錄.insert(位置) {
                結果.push(位置);
            }
            continue;
        }

        bail!(
            "無法識別的選擇項 [{}] (請輸入編號 1-{} 或配方名稱)",
            詞,
            總數
        );
    }

    Ok(結果)
}

/// RAII 光標恢復守衛: 確保無論正常退出, 取消或報錯均恢復終端光標顯示
struct 光標守衛<'a>(&'a Term);

impl<'a> 光標守衛<'a> {
    fn 隱藏(term: &'a Term) -> Self {
        let _ = term.hide_cursor();
        Self(term)
    }
}

impl Drop for 光標守衛<'_> {
    fn drop(&mut self) {
        let _ = self.0.show_cursor();
    }
}

fn 是中斷錯誤(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::Interrupted
}

fn 終端多選菜單(
    term: &Term,
    動作說明: &str,
    候選列表: &[名錄候選項],
) -> anyhow::Result<Option<Vec<usize>>> {
    let _守衛 = 光標守衛::隱藏(term);

    let 引用欄寬 = 候選列表
        .iter()
        .map(|項| measure_text_width(&項.調用引用))
        .max()
        .unwrap_or(10)
        .clamp(10, 22);
    let 名稱欄寬 = 候選列表
        .iter()
        .map(|項| measure_text_width(項.中文名()))
        .max()
        .unwrap_or(10)
        .clamp(10, 20);

    let mut 已選 = vec![false; 候選列表.len()];
    let mut 篩選詞 = String::new();
    let mut 篩選模式 = false;
    let mut 光標 = 0usize;
    let mut 捲動偏移 = 0usize;
    let mut 上次行數 = 0usize;

    loop {
        let 小寫篩選 = 篩選詞.to_lowercase();
        let 可見索引: Vec<usize> = 候選列表
            .iter()
            .enumerate()
            .filter(|(_, 項)| 小寫篩選.is_empty() || 項.匹配關鍵字(&小寫篩選))
            .map(|(i, _)| i)
            .collect();

        let (終端行, 終端列) = term.size();
        let 最大寬度 = (終端列 as usize).saturating_sub(1).max(24);
        let 視口高度 = (終端行 as usize).saturating_sub(5).clamp(5, 18);

        if 可見索引.is_empty() {
            光標 = 0;
            捲動偏移 = 0;
        } else {
            if 光標 >= 可見索引.len() {
                光標 = 可見索引.len() - 1;
            }
            if 光標 < 捲動偏移 {
                捲動偏移 = 光標;
            } else if 光標 >= 捲動偏移 + 視口高度 {
                捲動偏移 = 光標 + 1 - 視口高度;
            }
        }

        if 上次行數 > 0 {
            term.clear_last_lines(上次行數)?;
        }

        let mut 渲染行: Vec<String> = Vec::new();
        let 頁尾 = (捲動偏移 + 視口高度).min(可見索引.len());
        let 範圍文本 = if 可見索引.is_empty() {
            "0 / 0 項".to_string()
        } else {
            format!("顯示 {}-{} / 共 {} 項", 捲動偏移 + 1, 頁尾, 可見索引.len())
        };
        let 標題 = format!(
            "{} [{}]",
            style(format!("請選擇要{動作說明}的配方")).cyan().bold(),
            範圍文本
        );
        渲染行.push(truncate_str(&標題, 最大寬度, "...").into_owned());

        let 提示行 = if 篩選模式 {
            format!(
                "{} {}_  {}",
                style("篩選>").yellow().bold(),
                篩選詞,
                style("(輸入關鍵字即時篩選, 回車/Esc 返回瀏覽, ↑/↓ 移動)").dim()
            )
        } else if !篩選詞.is_empty() {
            format!(
                "{} {}  {}",
                style("篩選:").yellow(),
                篩選詞,
                style("(↑/↓ 移動, 空格 勾選, / 繼續篩選, Esc 清空, 回車 確認)").dim()
            )
        } else {
            style("操作: ↑/↓ 移動, 空格 勾選, / 篩選, a 全選/反選, 回車 確認, q/Esc 取消")
                .dim()
                .to_string()
        };
        渲染行.push(truncate_str(&提示行, 最大寬度, "...").into_owned());

        if 可見索引.is_empty() {
            渲染行.push(style("  (沒有符合篩選條件的配方)").dim().to_string());
        } else {
            for (相對位, &原位) in 可見索引[捲動偏移..頁尾].iter().enumerate() {
                let 實際可見位 = 捲動偏移 + 相對位;
                let 項 = &候選列表[原位];
                let 是當前 = 實際可見位 == 光標;
                let 是已選 = 已選[原位];

                let 游標符 = if 是當前 {
                    style(">").cyan().bold().to_string()
                } else {
                    " ".to_string()
                };
                let 勾選符 = if 是已選 {
                    style("[x]").green().bold().to_string()
                } else {
                    style("[ ]").dim().to_string()
                };
                let 引用列 = 右補空格(&項.調用引用, 引用欄寬);
                let 名稱列 = 右補空格(項.中文名(), 名稱欄寬);
                let 預填徽章 = if !項.預填參數.is_empty() {
                    format!("{} ", style(format!("[已填: {}]", 項.預填摘要())).green())
                } else {
                    String::new()
                };
                let 參數徽章 = if 項.仍有待填參數() {
                    format!("{} ", style("[需參數]").yellow())
                } else {
                    String::new()
                };
                let 分類徽章 = if 項.分類 == 配方分類::配方集 {
                    format!("{} ", style("[集合]").magenta())
                } else {
                    String::new()
                };
                let 行文本 = format!(
                    "{} {} {}  {}  {}{}{}{}",
                    游標符,
                    勾選符,
                    if 是當前 {
                        style(引用列).bold().to_string()
                    } else {
                        引用列
                    },
                    名稱列,
                    分類徽章,
                    預填徽章,
                    參數徽章,
                    style(項.簡短摘要()).dim()
                );
                渲染行.push(truncate_str(&行文本, 最大寬度, "...").into_owned());
            }
        }

        let 已選引用: Vec<String> = 候選列表
            .iter()
            .enumerate()
            .filter(|(i, _)| 已選[*i])
            .map(|(_, 項)| {
                if 項.預填參數.is_empty() {
                    項.調用引用.clone()
                } else {
                    format!("{} ({})", 項.調用引用, 項.預填摘要())
                }
            })
            .collect();
        let 狀態欄 = if 已選引用.is_empty() {
            style("已選 0 項 (按空格勾選配方, Esc/q 取消)")
                .dim()
                .to_string()
        } else {
            format!(
                "{} {}",
                style(format!("已選 {} 項:", 已選引用.len())).green().bold(),
                已選引用.join(", ")
            )
        };
        渲染行.push(truncate_str(&狀態欄, 最大寬度, "...").into_owned());

        for 行 in &渲染行 {
            term.write_line(行)?;
        }
        上次行數 = 渲染行.len();

        let 按鍵 = match term.read_key() {
            Ok(k) => k,
            Err(e) if 是中斷錯誤(&e) => {
                if 上次行數 > 0 {
                    let _ = term.clear_last_lines(上次行數);
                }
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };

        if 篩選模式 {
            match 按鍵 {
                Key::Enter | Key::Escape => {
                    篩選模式 = false;
                }
                Key::Backspace => {
                    篩選詞.pop();
                    光標 = 0;
                    捲動偏移 = 0;
                }
                Key::ArrowUp if !可見索引.is_empty() => {
                    光標 = if 光標 == 0 {
                        可見索引.len() - 1
                    } else {
                        光標 - 1
                    };
                }
                Key::ArrowDown if !可見索引.is_empty() => {
                    光標 = (光標 + 1) % 可見索引.len();
                }
                Key::Char(c) if !c.is_control() => {
                    篩選詞.push(c);
                    光標 = 0;
                    捲動偏移 = 0;
                }
                _ => {}
            }
            continue;
        }

        match 按鍵 {
            Key::ArrowUp | Key::Char('k') if !可見索引.is_empty() => {
                光標 = if 光標 == 0 {
                    可見索引.len() - 1
                } else {
                    光標 - 1
                };
            }
            Key::ArrowDown | Key::Char('j') if !可見索引.is_empty() => {
                光標 = (光標 + 1) % 可見索引.len();
            }
            Key::PageUp if !可見索引.is_empty() => {
                光標 = 光標.saturating_sub(視口高度);
            }
            Key::PageDown if !可見索引.is_empty() => {
                光標 = (光標 + 視口高度).min(可見索引.len() - 1);
            }
            Key::Home => {
                光標 = 0;
            }
            Key::End if !可見索引.is_empty() => {
                光標 = 可見索引.len() - 1;
            }
            Key::Char(' ') if !可見索引.is_empty() => {
                let 目標 = 可見索引[光標];
                已選[目標] = !已選[目標];
            }
            Key::Char('a') if !可見索引.is_empty() => {
                let 全已選 = 可見索引.iter().all(|&i| 已選[i]);
                for &i in &可見索引 {
                    已選[i] = !全已選;
                }
            }
            Key::Char('/') => {
                篩選模式 = true;
            }
            Key::Backspace if !篩選詞.is_empty() => {
                篩選詞.pop();
                光標 = 0;
                捲動偏移 = 0;
            }
            Key::Enter => {
                if 上次行數 > 0 {
                    term.clear_last_lines(上次行數)?;
                }
                let 結果: Vec<usize> = 已選
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &v)| v.then_some(i))
                    .collect();
                return Ok(Some(結果));
            }
            Key::Escape => {
                if !篩選詞.is_empty() {
                    篩選詞.clear();
                    光標 = 0;
                    捲動偏移 = 0;
                } else {
                    if 上次行數 > 0 {
                        term.clear_last_lines(上次行數)?;
                    }
                    return Ok(None);
                }
            }
            Key::Char('q') => {
                if 上次行數 > 0 {
                    term.clear_last_lines(上次行數)?;
                }
                return Ok(None);
            }
            _ => {}
        }
    }
}

fn 終端單選枚舉(
    term: &Term,
    標題: &str,
    可選值: &[String],
    默認值: Option<&str>,
) -> anyhow::Result<Option<String>> {
    let _守衛 = 光標守衛::隱藏(term);
    let mut 光標 = 默認值
        .and_then(|d| 可選值.iter().position(|v| v == d))
        .unwrap_or(0);
    let mut 上次行數 = 0usize;

    loop {
        if 上次行數 > 0 {
            term.clear_last_lines(上次行數)?;
        }
        let (_, 終端列) = term.size();
        let 最大寬度 = (終端列 as usize).saturating_sub(1).max(24);
        let mut 渲染行 = Vec::with_capacity(可選值.len() + 1);
        let 頭 = format!(
            "{} {}",
            style(標題).cyan().bold(),
            style("(↑/↓ 選擇, 回車 確認, Esc 取消)").dim()
        );
        渲染行.push(truncate_str(&頭, 最大寬度, "...").into_owned());

        for (i, 值) in 可選值.iter().enumerate() {
            let 是當前 = i == 光標;
            let 游標 = if 是當前 {
                style(">").cyan().bold().to_string()
            } else {
                " ".to_string()
            };
            let 默認標記 = if 默認值 == Some(值.as_str()) {
                style(" (默認)").dim().to_string()
            } else {
                String::new()
            };
            let 行 = format!(
                "  {} {}{}",
                游標,
                if 是當前 {
                    style(值).green().bold().to_string()
                } else {
                    值.clone()
                },
                默認標記
            );
            渲染行.push(truncate_str(&行, 最大寬度, "...").into_owned());
        }

        for 行 in &渲染行 {
            term.write_line(行)?;
        }
        上次行數 = 渲染行.len();

        let 按鍵 = match term.read_key() {
            Ok(k) => k,
            Err(e) if 是中斷錯誤(&e) => {
                if 上次行數 > 0 {
                    let _ = term.clear_last_lines(上次行數);
                }
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };

        match 按鍵 {
            Key::ArrowUp | Key::Char('k') => {
                光標 = if 光標 == 0 {
                    可選值.len() - 1
                } else {
                    光標 - 1
                };
            }
            Key::ArrowDown | Key::Char('j') => {
                光標 = (光標 + 1) % 可選值.len();
            }
            Key::Enter => {
                if 上次行數 > 0 {
                    term.clear_last_lines(上次行數)?;
                }
                return Ok(Some(可選值[光標].clone()));
            }
            Key::Escape | Key::Char('q') => {
                if 上次行數 > 0 {
                    term.clear_last_lines(上次行數)?;
                }
                return Ok(None);
            }
            _ => {}
        }
    }
}

fn 終端收集參數(
    term: &Term,
    候選: &名錄候選項,
) -> anyhow::Result<Option<BTreeMap<String, String>>> {
    if 候選.條目.params.is_empty() {
        return Ok(Some(BTreeMap::new()));
    }

    if !候選.仍有待填參數() {
        return Ok(Some(候選.預填參數.clone()));
    }

    let 標題名 = if 候選.中文名().is_empty() {
        候選.調用引用.clone()
    } else {
        format!("{} ({})", 候選.調用引用, 候選.中文名())
    };
    term.write_line(&format!(
        "{}",
        style(format!("配置配方 [{}] 的參數:", 標題名))
            .cyan()
            .bold()
    ))?;

    let mut 參數表 = BTreeMap::new();
    for (紐, 定義) in &候選.條目.params {
        let 描述片段 = 定義
            .description
            .as_deref()
            .map(|d| format!(" ({d})"))
            .unwrap_or_default();

        if let Some(預填值) = 候選.預填參數.get(紐) {
            term.write_line(&format!(
                "  {}{} = {} {}",
                紐,
                style(&描述片段).dim(),
                style(預填值).green(),
                style("(命令行預填)").dim()
            ))?;
            參數表.insert(紐.clone(), 預填值.clone());
            continue;
        }

        if !定義.values.is_empty() {
            let 標題 = format!("  {紐}{描述片段}");
            let Some(選定值) =
                終端單選枚舉(term, &標題, &定義.values, 定義.default.as_deref())?
            else {
                return Ok(None);
            };
            term.write_line(&format!(
                "  {}{} = {}",
                紐,
                style(&描述片段).dim(),
                style(&選定值).green()
            ))?;
            參數表.insert(紐.clone(), 選定值);
            continue;
        }

        let 標記 = if let Some(ref 默認) = 定義.default {
            format!(" [默認: {默認}]")
        } else if 定義.required {
            " [必填]".to_string()
        } else {
            " [可選]".to_string()
        };

        loop {
            let _ = term.show_cursor();
            term.write_str(&format!("  {紐}{描述片段}{標記}: "))?;
            term.flush()?;
            let 原始行 = match term.read_line() {
                Ok(line) => line,
                Err(e) if 是中斷錯誤(&e) => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            let 值 = 原始行.trim();
            if 值.is_empty() {
                if let Some(ref 默認) = 定義.default {
                    參數表.insert(紐.clone(), 默認.clone());
                    break;
                } else if 定義.required {
                    term.write_line(
                        &style(format!("  參數 [{紐}] 爲必填項, 請輸入有效值"))
                            .red()
                            .to_string(),
                    )?;
                    continue;
                } else {
                    break;
                }
            }
            參數表.insert(紐.clone(), 值.to_string());
            break;
        }
    }

    Ok(Some(參數表))
}

fn 構建處方步驟(
    候選: &名錄候選項, 參數表: BTreeMap<String, String>
) -> 處方步驟 {
    if 參數表.is_empty() {
        處方步驟::簡寫配方(候選.調用引用.clone())
    } else {
        處方步驟::調用配方(配方調用 {
            recipe: 候選.調用引用.clone(),
            params: 參數表,
        })
    }
}

/// 非 TTY 純文本編號交互降級實現 (便於管道調用與單元測試覆蓋)
pub fn 文本選擇配方<R: BufRead, W: Write>(
    輸入: &mut R,
    輸出: &mut W,
    動作說明: &str,
    候選列表: &[名錄候選項],
) -> anyhow::Result<Vec<處方步驟>> {
    if 候選列表.is_empty() {
        writeln!(輸出, "當前名錄中未找到可{動作說明}的配方")?;
        return Ok(Vec::new());
    }

    let 引用欄寬 = 候選列表
        .iter()
        .map(|項| measure_text_width(&項.調用引用))
        .max()
        .unwrap_or(10)
        .clamp(10, 24);
    let 名稱欄寬 = 候選列表
        .iter()
        .map(|項| measure_text_width(項.中文名()))
        .max()
        .unwrap_or(10)
        .clamp(10, 22);

    let 按分類分組 = 候選列表.windows(2).all(|w| w[0].分類 <= w[1].分類);

    writeln!(輸出, "請選擇要{動作說明}的配方:")?;
    let mut 上一分類: Option<配方分類> = None;
    for (索引, 項) in 候選列表.iter().enumerate() {
        if 按分類分組 && 上一分類 != Some(項.分類) {
            writeln!(輸出, "[{}]", 項.分類.標題())?;
            上一分類 = Some(項.分類);
        }
        let 引用列 = 右補空格(&項.調用引用, 引用欄寬);
        let 名稱列 = 右補空格(項.中文名(), 名稱欄寬);
        let 預填後綴 = if !項.預填參數.is_empty() {
            format!("  [已填: {}]", 項.預填摘要())
        } else {
            String::new()
        };
        let 參數後綴 = if 項.仍有待填參數() {
            format!("  [參數: {}]", 格式化參數概要(&項.條目))
        } else {
            String::new()
        };
        writeln!(
            輸出,
            "  {:>2}. {}  {}  {}{}{}",
            索引 + 1,
            引用列,
            名稱列,
            項.簡短摘要(),
            預填後綴,
            參數後綴
        )?;
    }

    let 已選索引 = loop {
        write!(
            輸出,
            "請輸入編號 (支持區間如 1-3, 空格或逗號分隔) 或配方名, 留空取消: "
        )?;
        輸出.flush()?;
        let mut 行 = String::new();
        let 讀取字節 = 輸入.read_line(&mut 行)?;
        if 讀取字節 == 0 {
            return Ok(Vec::new());
        }
        let 文本 = 行.trim();
        if 文本.is_empty() || 文本.eq_ignore_ascii_case("q") {
            return Ok(Vec::new());
        }
        match 解析編號選擇(文本, 候選列表) {
            Ok(索引列表) => break 索引列表,
            Err(e) => {
                writeln!(輸出, "輸入無效: {e}")?;
            }
        }
    };

    let mut 結果 = Vec::with_capacity(已選索引.len());
    for 索引 in 已選索引 {
        let 候選 = &候選列表[索引];
        let mut 參數表 = BTreeMap::new();
        if !候選.條目.params.is_empty() && !候選.仍有待填參數() {
            參數表 = 候選.預填參數.clone();
        } else if !候選.條目.params.is_empty() {
            writeln!(輸出, "配置配方 [{}] 的參數:", 候選.調用引用)?;
            for (紐, 定義) in &候選.條目.params {
                if let Some(預填值) = 候選.預填參數.get(紐) {
                    writeln!(輸出, "  {紐} = {預填值} (命令行預填)")?;
                    參數表.insert(紐.clone(), 預填值.clone());
                    continue;
                }
                let mut 提示項 = Vec::new();
                if let Some(ref 描述) = 定義.description {
                    提示項.push(描述.clone());
                }
                if !定義.values.is_empty() {
                    提示項.push(format!("可選: {}", 定義.values.join("|")));
                }
                if let Some(ref 默認) = 定義.default {
                    提示項.push(format!("默認: {默認}"));
                } else if 定義.required {
                    提示項.push("必填".to_string());
                }
                let 提示文本 = if 提示項.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", 提示項.join("; "))
                };

                loop {
                    write!(輸出, "  {紐}{提示文本}: ")?;
                    輸出.flush()?;
                    let mut 行 = String::new();
                    let 讀取字節 = 輸入.read_line(&mut 行)?;
                    if 讀取字節 == 0 {
                        if let Some(ref 默認) = 定義.default {
                            參數表.insert(紐.clone(), 默認.clone());
                            break;
                        }
                        if 定義.required {
                            return Err(anyhow!(
                                "交互輸入提前結束, 配方 [{}] 缺少必填參數: {}",
                                候選.調用引用,
                                紐
                            ));
                        }
                        break;
                    }
                    let 值 = 行.trim();
                    if 值.is_empty() {
                        if let Some(ref 默認) = 定義.default {
                            參數表.insert(紐.clone(), 默認.clone());
                            break;
                        } else if 定義.required {
                            writeln!(輸出, "  參數 [{紐}] 爲必填項, 請重新輸入")?;
                            continue;
                        } else {
                            break;
                        }
                    }
                    if !定義.values.is_empty() && !定義.values.iter().any(|v| v == 值) {
                        writeln!(
                            輸出,
                            "  參數 [{紐}] 值無效: {} (可選: {})",
                            值,
                            定義.values.join(", ")
                        )?;
                        continue;
                    }
                    參數表.insert(紐.clone(), 值.to_string());
                    break;
                }
            }
        }
        結果.push(構建處方步驟(候選, 參數表));
    }

    Ok(結果)
}

/// 打開交互式配方選單 (真實終端使用方向鍵多選 + `/` 篩選; 非終端自動降級爲編號文本交互)
pub fn 交互選擇配方(
    名錄: &配方名錄,
    動作說明: &str,
    篩選詞: &[String],
) -> anyhow::Result<Vec<處方步驟>> {
    let 候選列表 = 整理名錄條目(名錄, 篩選詞)?;
    if 候選列表.is_empty() {
        bail!("當前名錄中未找到匹配的配方, 無法打開選單");
    }

    let term = Term::stderr();
    if !io::stdin().is_terminal() || !term.is_term() {
        let stdin = io::stdin();
        let mut reader = stdin.lock();
        let mut stderr = io::stderr();
        return 文本選擇配方(&mut reader, &mut stderr, 動作說明, &候選列表);
    }

    let Some(已選索引) = 終端多選菜單(&term, 動作說明, &候選列表)? else {
        return Ok(Vec::new());
    };
    if 已選索引.is_empty() {
        return Ok(Vec::new());
    }

    let mut 結果 = Vec::with_capacity(已選索引.len());
    for 索引 in 已選索引 {
        let 候選 = &候選列表[索引];
        let Some(參數表) = 終端收集參數(&term, 候選)? else {
            return Ok(Vec::new());
        };
        結果.push(構建處方步驟(候選, 參數表));
    }

    Ok(結果)
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};
    use std::io::Cursor;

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
    fn 測試名錄列表格式化_簡明與詳情模式() {
        let 名錄 = 配方名錄::內置默認();
        let 候選 = assert_ok!(整理名錄條目(
            &名錄,
            &[":octagram".into(), "luna-pinyin".into()]
        ));

        let 簡明分組 = 格式化名錄列表(&候選, false, true);
        assert!(簡明分組.contains("[可定製配方]"));
        assert!(簡明分組.contains(":octagram"));
        assert!(簡明分組.contains("schema*"));
        assert!(簡明分組.contains("variant=hant [hant|hans]"));
        assert!(簡明分組.contains("[配方包]"));
        assert!(簡明分組.contains("luna-pinyin"));
        assert!(簡明分組.contains("rime/rime-luna-pinyin"));

        let 簡明平鋪 = 格式化名錄列表(&候選, false, false);
        assert!(!簡明平鋪.contains("[可定製配方]"));
        assert!(!簡明平鋪.contains("[配方包]"));
        assert!(簡明平鋪.find(":octagram").unwrap() < 簡明平鋪.find("luna-pinyin").unwrap());

        let 詳情 = 格式化名錄列表(&候選, true, false);
        assert!(詳情.contains("倉庫: rime/rime-luna-pinyin"));
        assert!(詳情.contains("依賴: prelude, essay"));
        assert!(詳情.contains("- schema (必填): 目標輸入方案標識"));
        assert!(詳情.contains("- variant (默認: hant; 可選: hant, hans): 字形變體"));
    }

    #[test]
    fn 測試編號與區間與名稱選擇解析() {
        let 名錄 = 配方名錄::內置默認();
        let 候選 = assert_ok!(整理名錄條目(&名錄, &[":preset".into()]));

        // 支持單編號, 區間, 逗號, 名稱並自動保序去重
        let 選中 = assert_ok!(解析編號選擇("1, 2-3, :preset, luna-pinyin", &候選));
        assert_eq!(選中[0], 0);
        assert_eq!(選中[1], 1);
        assert_eq!(選中[2], 2);
        let 朙月位 = 候選.iter().position(|x| x.標識 == "luna-pinyin").unwrap();
        assert!(選中.contains(&朙月位));
        assert_eq!(選中.iter().filter(|&&i| i == 0).count(), 1);

        // 越界, 倒序區間與未知項報錯
        assert_err!(解析編號選擇("0", &候選));
        assert_err!(解析編號選擇("999", &候選));
        assert_err!(解析編號選擇("3-1", &候選));
        assert_err!(解析編號選擇("nonexistent", &候選));
    }

    #[test]
    fn 測試非終端文本選擇配方_多選與參數校驗重試與預填跳過() {
        let 名錄 = 配方名錄::內置默認();
        let 候選 = assert_ok!(整理名錄條目(
            &名錄,
            &["octagram".into(), "prelude".into()]
        ));
        // 按命令行順序: 1. :octagram, 2. prelude
        assert_eq!(候選[0].調用引用, ":octagram");
        assert_eq!(候選[1].調用引用, "prelude");

        // 模擬用戶輸入:
        // 第 1 次選號輸入非法編號 -> 重試輸入 "2 1"
        // :octagram 的 schema 第一次留空 (觸發必填重試) -> 輸入 "luna_pinyin"
        // :octagram 的 variant 第一次輸非法值 "jp" (觸發可選值重試) -> 輸入 "hans"
        let 模擬輸入 = "99\n2 1\n\nluna_pinyin\njp\nhans\n";
        let mut reader = Cursor::new(模擬輸入.as_bytes());
        let mut 輸出緩衝 = Vec::new();

        let 步驟 = assert_ok!(文本選擇配方(
            &mut reader,
            &mut 輸出緩衝,
            "安裝",
            &候選
        ));
        assert_eq!(步驟.len(), 2);
        assert_eq!(步驟[0], 處方步驟::簡寫配方("prelude".into()));
        assert_eq!(
            步驟[1],
            處方步驟::調用配方(配方調用 {
                recipe: ":octagram".into(),
                params: BTreeMap::from([
                    ("schema".into(), "luna_pinyin".into()),
                    ("variant".into(), "hans".into()),
                ]),
            })
        );

        let 輸出文本 = String::from_utf8(輸出緩衝).unwrap();
        assert!(輸出文本.contains("輸入無效"));
        assert!(輸出文本.contains("必填項"));
        assert!(輸出文本.contains("值無效"));

        // 留空回車應靜默取消, 返回空列表
        let mut 空輸入 = Cursor::new(b"\n".as_slice());
        let mut 緩衝2 = Vec::new();
        let 取消結果 = assert_ok!(文本選擇配方(&mut 空輸入, &mut 緩衝2, "安裝", &候選));
        assert!(取消結果.is_empty());

        // 直接回車採納默認值 (variant=hant)
        let mut 默認輸入 = Cursor::new(b"1\nluna_pinyin\n\n".as_slice());
        let mut 緩衝3 = Vec::new();
        let 默認結果 = assert_ok!(文本選擇配方(&mut 默認輸入, &mut 緩衝3, "安裝", &候選));
        assert_eq!(
            默認結果,
            vec![處方步驟::調用配方(配方調用 {
                recipe: ":octagram".into(),
                params: BTreeMap::from([
                    ("schema".into(), "luna_pinyin".into()),
                    ("variant".into(), "hant".into()),
                ]),
            })]
        );

        // 命令行預填了部分參數 (schema=luna_pinyin) 與全部參數時, 自動沿用預填且只詢問未填項
        let 預填候選 = assert_ok!(整理名錄條目(
            &名錄,
            &[
                ":octagram".into(),
                "schema=luna_pinyin".into(),
                ":octagram".into(),
                "schema=double_pinyin".into(),
                "variant=hans".into(),
            ]
        ));
        // 選中 "1 2": 第 1 項只需填 variant (直接回車用 hant), 第 2 項零提問直接完成
        let mut 預填輸入 = Cursor::new(b"1 2\n\n".as_slice());
        let mut 緩衝4 = Vec::new();
        let 預填結果 = assert_ok!(文本選擇配方(
            &mut 預填輸入,
            &mut 緩衝4,
            "安裝",
            &預填候選
        ));
        assert_eq!(
            預填結果,
            vec![
                處方步驟::調用配方(配方調用 {
                    recipe: ":octagram".into(),
                    params: BTreeMap::from([
                        ("schema".into(), "luna_pinyin".into()),
                        ("variant".into(), "hant".into()),
                    ]),
                }),
                處方步驟::調用配方(配方調用 {
                    recipe: ":octagram".into(),
                    params: BTreeMap::from([
                        ("schema".into(), "double_pinyin".into()),
                        ("variant".into(), "hans".into()),
                    ]),
                }),
            ]
        );
    }
}
