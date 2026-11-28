use std::fs;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use anyhow::{bail, Context};
use regex::Regex;

use crate::download::檢出倉庫分支;
use crate::manifest::安裝規則;
use crate::package::配方包;
use crate::recipe::配方名片;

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

    從目錄安裝配方(&本地倉庫, 源碼場地, 整備場地, 規則)
}

/// 直接從指定本地目錄按默認或自定義規則安裝配方文件 (不改動該目錄的 Git 狀態)
pub fn 從目錄安裝配方(
    倉庫目錄: &Path,
    源碼場地: &Path,
    整備場地: &Path,
    規則: Option<&安裝規則>,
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
        return 按自定義規則複製倉庫(倉庫目錄, 源碼場地, 整備場地, 自定義規則);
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
                統計 += 遞歸複製目錄(&源路徑, &目標子目錄)?;
            }
        } else if 文件類型.is_file() {
            if 是編譯期源文件(&文件名) {
                fs::create_dir_all(源碼場地)?;
                let 目標路徑 = 源碼場地.join(&文件名);
                統計 += 按需複製文件(&源路徑, &目標路徑)?;
            } else if 是運行時資源文件(&文件名) {
                fs::create_dir_all(整備場地)?;
                let 目標路徑 = 整備場地.join(&文件名);
                統計 += 按需複製文件(&源路徑, &目標路徑)?;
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
) -> anyhow::Result<()> {
    for 條目結果 in fs::read_dir(當前目錄)
        .with_context(|| format!("無法讀取目錄: {}", 當前目錄.display()))?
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
            *統計 += 按需複製文件(&路徑, &目標路徑)?;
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
            *統計 += 按需複製文件(&路徑, &目標路徑)?;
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

pub(crate) fn 按需複製文件(
    源路徑: &Path, 目標路徑: &Path
) -> anyhow::Result<安裝統計> {
    if !目標路徑.exists() {
        if let Some(父目錄) = 目標路徑.parent() {
            fs::create_dir_all(父目錄)?;
        }
        log::info!("新增文件: {} -> {}", 源路徑.display(), 目標路徑.display());
        fs::copy(源路徑, 目標路徑)?;
        Ok(安裝統計 { 更新文件數: 1 })
    } else if !文件內容相同(源路徑, 目標路徑)? {
        log::info!(
            "覆寫既存文件: {} -> {}",
            源路徑.display(),
            目標路徑.display()
        );
        fs::copy(源路徑, 目標路徑)?;
        Ok(安裝統計 { 更新文件數: 1 })
    } else {
        log::debug!("跳過未變動文件: {}", 目標路徑.display());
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

pub(crate) fn 遞歸複製目錄(
    源目錄: &Path, 目標目錄: &Path
) -> anyhow::Result<安裝統計> {
    fs::create_dir_all(目標目錄)?;
    let mut 統計 = 安裝統計::default();
    for 條目結果 in fs::read_dir(源目錄)? {
        let 條目 = 條目結果?;
        let 源路徑 = 條目.path();
        let 目標路徑 = 目標目錄.join(條目.file_name());
        let 文件類型 = 條目.file_type()?;
        if 文件類型.is_dir() {
            統計 += 遞歸複製目錄(&源路徑, &目標路徑)?;
        } else if 文件類型.is_file() {
            統計 += 按需複製文件(&源路徑, &目標路徑)?;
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
}
