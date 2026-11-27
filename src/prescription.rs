use anyhow::{anyhow, bail, Context};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

use crate::download::{下載參數, 下載配方包, 檢出倉庫分支};
use crate::install::{按規則安裝配方, 安裝統計};
use crate::manifest::{
    展開佔位符, 安裝規則, 用家處方, 補丁定義, 處方步驟, 配方引用, 配方目錄, 配方說明, 配方調用,
};
use crate::package::配方包;
use crate::recipe::配方名片;
use crate::rime_levers::{加入輸入方案列表, 設置引擎構建與整備參數, 選擇輸入方案, 配置補丁};
use crate::工作場地;

/// 執行用家處方時的選項
#[derive(Debug, Clone, Default)]
pub struct 處方執行選項 {
    pub 不下載: bool,
    pub 乾跑: bool,
    pub 下載參數: 下載參數,
}

/// 展開依賴與佔位符後的扁平有序執行計劃動作
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum 計劃動作 {
    安裝配方 {
        配方: 配方名片,
        安裝規則: Option<安裝規則>,
    },
    加入方案(Vec<String>),
    配置補丁(補丁定義),
    選擇方案(String),
}

impl fmt::Display for 計劃動作 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::安裝配方 { 配方, .. } => write!(f, "install {配方}"),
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

/// 加載內置默認目錄, 並依序合併處方聲明的外部目錄 (本地 `.toml` 或 Git 倉庫內的 `catalog.toml`)
pub fn 載入處方目錄(
    處方: &用家處方,
    處方所在目錄: Option<&Path>,
    下載場地: &Path,
    選項: &處方執行選項,
) -> anyhow::Result<配方目錄> {
    let mut 目錄 = 配方目錄::內置默認();

    for 來源 in &處方.catalogs {
        let 本地候選 = match 處方所在目錄 {
            Some(基準) if Path::new(來源).is_relative() => 基準.join(來源),
            _ => Path::new(來源).to_path_buf(),
        };
        if 來源.ends_with(".toml") || 本地候選.is_file() {
            let 外部目錄 = 配方目錄::從文件讀取(&本地候選)?;
            log::debug!("載入本地配方目錄: {}", 本地候選.display());
            目錄.合併(外部目錄);
            continue;
        }

        let 名片 = 解析倉庫名片(&目錄, 來源)?;
        let 包 = 配方包 {
            配方: 名片.clone(),
            倉庫域名: 選項.下載參數.倉庫域名(),
        };
        let 本地倉庫 = 包.本地路徑(下載場地);

        if !選項.不下載 && !選項.乾跑 {
            下載配方包(std::slice::from_ref(&名片), 下載場地, &選項.下載參數)?;
        }
        if !本地倉庫.exists() {
            if 選項.乾跑 {
                log::warn!(
                    "乾跑模式下目錄倉庫尚未緩存, 暫時跳過: {} ({})",
                    名片,
                    本地倉庫.display()
                );
                continue;
            }
            bail!(
                "找不到配方目錄倉庫: {} (請先下載或移除 --no-download)",
                本地倉庫.display()
            );
        }
        檢出倉庫分支(&本地倉庫, 包.倉庫分支())?;
        let 目錄路徑 = 本地倉庫.join("catalog.toml");
        let 外部目錄 = 配方目錄::從文件讀取(&目錄路徑)
            .with_context(|| format!("目錄倉庫 {} 缺少有效的 catalog.toml", 名片))?;
        log::debug!("載入倉庫配方目錄: {}", 目錄路徑.display());
        目錄.合併(外部目錄);
    }

    Ok(目錄)
}

/// 依據配方目錄與本地/遠端 `recipe.toml`, `<name>.recipe.toml` 或 `catalog.toml`,
/// 將有序 `steps` 展開爲扁平可執行的 `計劃動作` 列表 (依賴先於自身, 跨配方統一去重)
pub fn 展開處方計劃(
    步驟列表: &[處方步驟],
    目錄: &配方目錄,
    下載場地: &Path,
    選項: &處方執行選項,
) -> anyhow::Result<Vec<計劃動作>> {
    let mut 展開器 = 計劃展開器 {
        下載場地,
        選項,
        已同步倉庫: HashSet::new(),
        已計劃安裝包: HashSet::new(),
        正在展開棧: Vec::new(),
        計劃: Vec::new(),
    };
    for 步驟 in 步驟列表 {
        展開器.展開步驟(步驟, 目錄)?;
    }
    Ok(展開器.計劃)
}

/// 展開並執行整份用家處方 (全程進程內調用, 不啓動外部子進程)
pub fn 執行處方(
    處方: &用家處方,
    處方所在目錄: Option<&Path>,
    場地: &工作場地,
    選項: &處方執行選項,
) -> anyhow::Result<處方執行結果> {
    let 目錄 = 載入處方目錄(處方, 處方所在目錄, &場地.下載場地, 選項)?;
    let 計劃 = 展開處方計劃(&處方.steps, &目錄, &場地.下載場地, 選項)?;

    if 選項.乾跑 {
        return Ok(處方執行結果 {
            計劃,
            ..Default::default()
        });
    }

    let mut 結果 = 處方執行結果 {
        計劃: 計劃.clone(),
        ..Default::default()
    };

    for 動作 in &計劃 {
        match 動作 {
            計劃動作::安裝配方 { 配方, 安裝規則 } => {
                結果.安裝統計 += 按規則安裝配方(
                    配方,
                    &場地.下載場地,
                    &場地.源碼場地,
                    &場地.整備場地,
                    安裝規則.as_ref(),
                )?;
                結果.已安裝配方數 += 1;
            }
            計劃動作::加入方案(衆方案) => {
                設置引擎構建與整備參數(&場地.源碼場地, &場地.整備場地)?;
                加入輸入方案列表(衆方案)?;
            }
            計劃動作::配置補丁(補丁) => {
                設置引擎構建與整備參數(&場地.源碼場地, &場地.整備場地)?;
                配置補丁(&補丁.config, &補丁.key, &補丁.value)?;
                結果.已執行補丁數 += 1;
            }
            計劃動作::選擇方案(方案) => {
                設置引擎構建與整備參數(&場地.源碼場地, &場地.整備場地)?;
                選擇輸入方案(方案)?;
            }
        }
    }

    Ok(結果)
}

struct 已解析配方 {
    說明: 配方說明,
    安裝目標: Option<配方名片>,
    基礎標識: String,
    倉庫目錄: Option<配方目錄>,
}

fn 解析可選配方名片(配方名: &str, 源: Option<&str>) -> anyhow::Result<Option<配方名片>> {
    match 源.map(str::trim).filter(|s| !s.is_empty()) {
        Some(名片文本) => 名片文本
            .parse::<配方名片>()
            .with_context(|| format!("配方 [{}] 的 source 配方名片無效", 配方名))
            .map(Some),
        None => Ok(None),
    }
}

fn 解析直接配方名片(目標: &str) -> anyhow::Result<配方名片> {
    let 倉庫部分 = 目標.split_once('@').map_or(目標, |(前, _)| 前);
    if 倉庫部分.contains('/') {
        目標.parse()
    } else {
        bail!(
            "配方目錄中找不到簡寫 [{}] (若要直接指定遠端倉庫, 請使用 owner/repo[@branch] 格式)",
            目標
        );
    }
}

fn 解析倉庫名片(目錄: &配方目錄, 倉庫文本: &str) -> anyhow::Result<配方名片> {
    if let Some(條目) = 目錄.recipes.get(倉庫文本) {
        let 名片 = 解析可選配方名片(倉庫文本, 條目.source.as_deref())?.ok_or_else(|| {
            anyhow!(
                "目錄配方 [{}] 沒有關聯倉庫 (source), 無法作爲倉庫引用",
                倉庫文本
            )
        })?;
        return Ok(名片);
    }
    if let Some((基名, 版本)) = 倉庫文本.split_once('@') {
        if let Some(條目) = 目錄.recipes.get(基名) {
            let 版本 = 版本.trim();
            if 版本.is_empty() {
                bail!("無效的配方引用 [{}]: `@` 後缺少分支或版本名", 倉庫文本);
            }
            let mut 名片 = 解析可選配方名片(基名, 條目.source.as_deref())?.ok_or_else(|| {
                anyhow!(
                    "目錄配方 [{}] 沒有關聯倉庫 (source), 無法指定分支 [{}]",
                    基名,
                    版本
                )
            })?;
            名片.版本 = Some(版本.to_string());
            return Ok(名片);
        }
    }
    解析直接配方名片(倉庫文本)
}

struct 計劃展開器<'a> {
    下載場地: &'a Path,
    選項: &'a 處方執行選項,
    已同步倉庫: HashSet<(String, String)>,
    已計劃安裝包: HashSet<(配方名片, Option<安裝規則>)>,
    正在展開棧: Vec<String>,
    計劃: Vec<計劃動作>,
}

impl 計劃展開器<'_> {
    fn 確保倉庫就緒(&mut self, 名片: &配方名片) -> anyhow::Result<PathBuf> {
        let 倉庫鍵 = (名片.方家.clone(), 名片.名字.clone());
        if !self.選項.不下載 && !self.選項.乾跑 && !self.已同步倉庫.contains(&倉庫鍵) {
            下載配方包(
                std::slice::from_ref(名片),
                self.下載場地,
                &self.選項.下載參數,
            )?;
            self.已同步倉庫.insert(倉庫鍵);
        }

        let 包 = 配方包 {
            配方: 名片.clone(),
            倉庫域名: self.選項.下載參數.倉庫域名(),
        };
        let 本地倉庫 = 包.本地路徑(self.下載場地);
        if 本地倉庫.exists() && !self.選項.乾跑 {
            檢出倉庫分支(&本地倉庫, 包.倉庫分支())?;
        }
        Ok(本地倉庫)
    }

    fn 解析目標配方(&mut self, 原始引用: &str, 目錄: &配方目錄) -> anyhow::Result<已解析配方> {
        match 配方引用::解析(原始引用)? {
            配方引用::目錄配方(名稱) => {
                let 條目 = 目錄
                    .recipes
                    .get(&名稱)
                    .ok_or_else(|| anyhow!("配方目錄中找不到配方 [:{}]", 名稱))?;
                let mut 說明 = 條目.轉爲配方說明(&名稱);
                let 安裝目標 = 解析可選配方名片(&名稱, 條目.source.as_deref())?;

                if let Some(ref 名片) = 安裝目標 {
                    let 本地倉庫 = self.確保倉庫就緒(名片)?;
                    let 說明路徑 = 本地倉庫.join("recipe.toml");
                    if 說明路徑.is_file() {
                        說明 = 配方說明::從文件讀取(&說明路徑)?;
                    }
                }

                let 基礎標識 = 安裝目標
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!(":{名稱}"));
                Ok(已解析配方 {
                    說明,
                    安裝目標,
                    基礎標識,
                    倉庫目錄: None,
                })
            }
            配方引用::倉庫子配方 { 倉庫, 名稱 } => {
                let 宿主名片 = 解析倉庫名片(目錄, &倉庫)?;
                let 宿主倉庫 = self.確保倉庫就緒(&宿主名片)?;
                if !宿主倉庫.exists() {
                    bail!(
                        "找不到本地配方倉庫: {} (無法解析子配方 [{}], 請先下載或移除 --no-download / --dry-run)",
                        宿主倉庫.display(),
                        原始引用
                    );
                }

                let 倉庫目錄路徑 = 宿主倉庫.join("catalog.toml");
                let 倉庫目錄 = if 倉庫目錄路徑.is_file() {
                    Some(配方目錄::從文件讀取(&倉庫目錄路徑)?)
                } else {
                    None
                };

                // 按約定順序查找: 優先 <name>.recipe.toml, 其次倉庫內 catalog.toml [recipes.<name>]
                let 子說明路徑 = 宿主倉庫.join(format!("{名稱}.recipe.toml"));
                let (mut 說明, 來自倉庫目錄) = if 子說明路徑.is_file() {
                    (配方說明::從文件讀取(&子說明路徑)?, false)
                } else if let Some(條目) = 倉庫目錄.as_ref().and_then(|c| c.recipes.get(&名稱))
                {
                    (條目.轉爲配方說明(&名稱), true)
                } else {
                    bail!(
                        "倉庫 [{}] 中找不到子配方 [{}] (未發現 {}.recipe.toml, 且 catalog.toml 中無對應條目)",
                        宿主名片,
                        名稱,
                        名稱
                    );
                };

                let 安裝目標 =
                    if let Some(目標名片) = 解析可選配方名片(原始引用, 說明.recipe.source.as_deref())?
                    {
                        if 目標名片 != 宿主名片 {
                            let 目標倉庫 = self.確保倉庫就緒(&目標名片)?;
                            if 來自倉庫目錄 {
                                let 目標說明路徑 = 目標倉庫.join("recipe.toml");
                                if 目標說明路徑.is_file() {
                                    說明 = 配方說明::從文件讀取(&目標說明路徑)?;
                                }
                            }
                        }
                        Some(目標名片)
                    } else if 說明.install.is_some() {
                        Some(宿主名片.clone())
                    } else {
                        None
                    };

                Ok(已解析配方 {
                    說明,
                    安裝目標,
                    基礎標識: format!("{宿主名片}:{名稱}"),
                    倉庫目錄,
                })
            }
            配方引用::名稱或倉庫(目標) => {
                let (mut 說明, 安裝目標) = if let Some(條目) = 目錄.recipes.get(&目標) {
                    let 名片 = 解析可選配方名片(&目標, 條目.source.as_deref())?;
                    (條目.轉爲配方說明(&目標), 名片)
                } else if let Some((基名, 版本)) = 目標.split_once('@') {
                    if let Some(條目) = 目錄.recipes.get(基名) {
                        let 版本 = 版本.trim();
                        if 版本.is_empty() {
                            bail!("無效的配方引用 [{}]: `@` 後缺少分支或版本名", 目標);
                        }
                        let mut 名片 =
                            解析可選配方名片(基名, 條目.source.as_deref())?.ok_or_else(|| {
                                anyhow!(
                                    "目錄配方 [{}] 沒有關聯倉庫 (source), 無法指定分支 [{}]",
                                    基名,
                                    版本
                                )
                            })?;
                        名片.版本 = Some(版本.to_string());
                        (條目.轉爲配方說明(基名), Some(名片))
                    } else {
                        (配方說明::default(), Some(解析直接配方名片(&目標)?))
                    }
                } else {
                    (配方說明::default(), Some(解析直接配方名片(&目標)?))
                };

                if let Some(ref 名片) = 安裝目標 {
                    let 本地倉庫 = self.確保倉庫就緒(名片)?;
                    let 說明路徑 = 本地倉庫.join("recipe.toml");
                    if 說明路徑.is_file() {
                        說明 = 配方說明::從文件讀取(&說明路徑)?;
                    }
                }

                let 基礎標識 = 安裝目標
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!(":{目標}"));
                Ok(已解析配方 {
                    說明,
                    安裝目標,
                    基礎標識,
                    倉庫目錄: None,
                })
            }
        }
    }

    fn 展開步驟(&mut self, 步驟: &處方步驟, 目錄: &配方目錄) -> anyhow::Result<()> {
        match 步驟 {
            處方步驟::簡寫配方(目標) => self.展開配方調用(
                &配方調用 {
                    recipe: 目標.clone(),
                    params: BTreeMap::new(),
                },
                目錄,
            ),
            處方步驟::調用配方(調用) => self.展開配方調用(調用, 目錄),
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

    fn 展開配方調用(&mut self, 調用: &配方調用, 目錄: &配方目錄) -> anyhow::Result<()> {
        let 已解析 = self.解析目標配方(&調用.recipe, 目錄)?;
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

        // 若來源倉庫自身帶有 catalog.toml, 在展開此配方依賴與步驟時臨時疊加至作用域目錄
        let 作用域目錄: Cow<'_, 配方目錄> = match 已解析.倉庫目錄 {
            Some(倉庫目錄) => {
                let mut 合併目錄 = 目錄.clone();
                合併目錄.合併(倉庫目錄);
                Cow::Owned(合併目錄)
            }
            None => Cow::Borrowed(目錄),
        };

        // 4. 保序後序遍歷: 先展開全部依賴 (支持依賴字符串中的 {param} 佔位符)
        for 依賴模板 in &說明.recipe.dependencies {
            let 展開依賴 = 展開佔位符(依賴模板, &參數表)?;
            self.展開步驟(&處方步驟::簡寫配方(展開依賴), &作用域目錄)?;
        }

        // 5. 若此配方對應具體安裝目標且尚未排入計劃, 記錄安裝動作 (按 (名片, 規則) 自動去重)
        if let Some(名片) = 已解析.安裝目標 {
            if self
                .已計劃安裝包
                .insert((名片.clone(), 說明.install.clone()))
            {
                self.計劃.push(計劃動作::安裝配方 {
                    配方: 名片,
                    安裝規則: 說明.install.clone(),
                });
            }
        }

        // 6. 展開此配方自身的有序 steps (如參數化補丁)
        for 子步驟 in 說明.全部步驟() {
            let 已展開 = 子步驟.展開佔位符(&參數表)?;
            self.展開步驟(&已展開, &作用域目錄)?;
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

    #[test]
    fn 測試保序依賴展開與去重及參數化配方重複調用() {
        let tmp = tempfile::tempdir().unwrap();
        let 處方 = assert_ok!(用家處方::從文本解析(
            r#"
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
        let 目錄 = 配方目錄::內置默認();
        let 選項 = 處方執行選項 {
            不下載: true,
            乾跑: true,
            ..Default::default()
        };
        let 計劃 = assert_ok!(展開處方計劃(&處方.steps, &目錄, tmp.path(), &選項));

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
                "patch luna_pinyin grammar {__include: grammar:/hant}",
                "install lotem/rime-octagram-data@hans",
                "patch terra_pinyin grammar {__include: grammar:/hans}",
                "add luna_pinyin terra_pinyin",
                "patch default menu/page_size 9",
                "select luna_pinyin",
            ]
        );
    }

    #[test]
    fn 測試循環依賴檢測() {
        let tmp = tempfile::tempdir().unwrap();
        let 目錄 = assert_ok!(配方目錄::從文本解析(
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
            乾跑: true,
            ..Default::default()
        };
        let 處方1 = assert_ok!(用家處方::從文本解析(r#"steps = ["alpha"]"#));
        assert_err!(展開處方計劃(&處方1.steps, &目錄, tmp.path(), &選項));

        let 處方2 = assert_ok!(用家處方::從文本解析(r#"steps = [":meta-a"]"#));
        assert_err!(展開處方計劃(&處方2.steps, &目錄, tmp.path(), &選項));
    }

    #[test]
    fn 測試倉庫自帶_recipe_toml_優先覆蓋與自定義安裝規則及文件覆蓋順序() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let 源碼場地 = tmp.path().join("src");
        let 整備場地 = tmp.path().join("stage");

        // 1. 準備基礎包 pkg/rime/rime-base (無 recipe.toml, 按默認規則)
        let base_dir = 下載場地.join("rime/rime-base");
        fs::create_dir_all(&base_dir).unwrap();
        fs::write(base_dir.join("default.yaml"), "menu:\n  page_size: 5\n").unwrap();
        fs::write(base_dir.join("base.yaml"), "base: true\n").unwrap();

        // 2. 準備覆蓋包 pkg/lotem/rime-custom (自帶 recipe.toml: 聲明依賴 rime/rime-base 與自定義 [install] 規則)
        let custom_dir = 下載場地.join("lotem/rime-custom");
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

        let 處方 = assert_ok!(用家處方::從文本解析(
            r#"
steps = [
  "lotem/rime-custom",
]
"#
        ));
        let 場地 = 工作場地 {
            下載場地,
            源碼場地: 源碼場地.clone(),
            整備場地: 整備場地.clone(),
            ..Default::default()
        };
        let 選項 = 處方執行選項 {
            不下載: true,
            乾跑: false,
            ..Default::default()
        };

        let 結果 = assert_ok!(執行處方(&處方, Some(tmp.path()), &場地, &選項));
        assert_eq!(結果.已安裝配方數, 2);

        // base 先裝入, custom 後裝入並覆蓋 default.yaml
        assert!(源碼場地.join("base.yaml").exists());
        assert_eq!(
            fs::read_to_string(源碼場地.join("default.yaml")).unwrap(),
            "menu:\n  page_size: 8\n"
        );
        // 自定義 [install] 規則生效
        assert!(!源碼場地.join("ignored.yaml").exists());
        assert!(整備場地.join("data/model.bin").exists());
        assert!(!整備場地.join("data/ignore.txt").exists());
    }

    #[test]
    fn 測試元配方集合展開_依賴先於自身且跨配方統一去重() {
        let tmp = tempfile::tempdir().unwrap();
        let 目錄 = 配方目錄::內置默認();
        let 選項 = 處方執行選項 {
            不下載: true,
            乾跑: true,
            ..Default::default()
        };

        // 同時指定 :preset 與其中已含的 luna-pinyin, prelude, 結果應統一排序且絕無重複
        let 處方 = assert_ok!(用家處方::從文本解析(
            r#"
steps = [
  ":preset",
  "luna-pinyin",
  "prelude",
]
"#
        ));
        let 計劃 = assert_ok!(展開處方計劃(&處方.steps, &目錄, tmp.path(), &選項));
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
        let 全量 = assert_ok!(用家處方::從文本解析(r#"steps = [":all"]"#));
        let 全量計劃 = assert_ok!(展開處方計劃(&全量.steps, &目錄, tmp.path(), &選項));
        let 全量摘要: Vec<String> = 全量計劃.iter().map(ToString::to_string).collect();
        let 去重集合: HashSet<&String> = 全量摘要.iter().collect();
        assert_eq!(全量摘要.len(), 去重集合.len());
        assert!(全量摘要.len() > 摘要.len());
        assert!(全量摘要.contains(&"install rime/rime-wubi".to_string()));

        // 不存在的 :unknown 應報錯, 不得誤作倉庫名
        let 未知 = assert_ok!(用家處方::從文本解析(r#"steps = [":nonexistent"]"#));
        assert_err!(展開處方計劃(&未知.steps, &目錄, tmp.path(), &選項));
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

        let 處方 = assert_ok!(用家處方::從文本解析(
            r#"
steps = [
  { recipe = "emoji:customize", params = { schema = "luna_pinyin" } },
  { recipe = "rime/rime-emoji:customize", params = { schema = "terra_pinyin" } },
]
"#
        ));
        let 目錄 = 配方目錄::內置默認();
        let 選項 = 處方執行選項 {
            不下載: true,
            乾跑: true,
            ..Default::default()
        };
        let 計劃 = assert_ok!(展開處方計劃(&處方.steps, &目錄, &下載場地, &選項));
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

        let 處方 = assert_ok!(用家處方::從文本解析(r#"steps = ["rime/plum:extra"]"#));
        let 目錄 = 配方目錄::內置默認();
        let 選項 = 處方執行選項 {
            不下載: true,
            乾跑: true,
            ..Default::default()
        };
        let 計劃 = assert_ok!(展開處方計劃(&處方.steps, &目錄, &下載場地, &選項));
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
    fn 測試倉庫子配方_帶自定義安裝規則從宿主倉庫按需提取() {
        let tmp = tempfile::tempdir().unwrap();
        let 下載場地 = tmp.path().join("pkg");
        let 源碼場地 = tmp.path().join("src");
        let 整備場地 = tmp.path().join("stage");

        let repo_dir = 下載場地.join("lotem/rime-multi");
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

        let 處方 = assert_ok!(用家處方::從文本解析(
            r#"steps = ["lotem/rime-multi:hans"]"#
        ));
        let 場地 = 工作場地 {
            下載場地,
            源碼場地: 源碼場地.clone(),
            整備場地,
            ..Default::default()
        };
        let 選項 = 處方執行選項 {
            不下載: true,
            乾跑: false,
            ..Default::default()
        };
        let 結果 = assert_ok!(執行處方(&處方, Some(tmp.path()), &場地, &選項));
        assert_eq!(結果.已安裝配方數, 2);
        assert!(源碼場地.join("base.yaml").exists());
        assert!(源碼場地.join("extra/hans.yaml").exists());
        // *.recipe.toml 不應被誤複製到源碼場地
        assert!(!源碼場地.join("hans.recipe.toml").exists());
    }

    #[test]
    fn 測試目錄簡寫打破_rime_前綴限制_並拒絕未收錄裸名() {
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

        // 在自定義目錄中映射任意方家與任意倉庫名 (無 rime/rime-* 限制)
        let mut 目錄 = 配方目錄::內置默認();
        目錄.合併(assert_ok!(配方目錄::從文本解析(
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
            乾跑: true,
            ..Default::default()
        };

        let 處方 = assert_ok!(用家處方::從文本解析(
            r#"
steps = [
  "plum:demo",
  "ice",
  "ice@dev",
  "steno",
]
"#
        ));
        let 計劃 = assert_ok!(展開處方計劃(&處方.steps, &目錄, &下載場地, &選項));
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
        let 拼錯 = assert_ok!(用家處方::從文本解析(r#"steps = ["luna-pinyn"]"#));
        assert_err!(展開處方計劃(&拼錯.steps, &目錄, &下載場地, &選項));

        let 未收錄分支 = assert_ok!(用家處方::從文本解析(r#"steps = ["unknown@dev"]"#));
        assert_err!(展開處方計劃(&未收錄分支.steps, &目錄, &下載場地, &選項));

        let 未收錄子倉 = assert_ok!(用家處方::從文本解析(r#"steps = ["unknown:sub"]"#));
        assert_err!(展開處方計劃(&未收錄子倉.steps, &目錄, &下載場地, &選項));
    }
}
