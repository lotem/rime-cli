use std::fs;
use std::path::Path;

use anyhow::{bail, Context};

use crate::install::{安裝統計, 按需複製文件};

/// 整備區頂層屬於用戶運行時狀態的文件或目錄, 部署時絕不得覆寫目標目錄
fn 是頂層運行時狀態(名稱: &str) -> bool {
    matches!(名稱, "user.yaml" | "installation.yaml" | "sync")
}

/// 屬於 Rime 用戶詞典的目錄或文件 (`*.userdb`, `*.userdb.kct`, `*.userdb.txt` 等)
fn 是用戶詞典產物(名稱: &str) -> bool {
    名稱.ends_with(".userdb") || 名稱.contains(".userdb.")
}

fn 部署複製目錄(
    源目錄: &Path,
    目標目錄: &Path,
    是頂層: bool,
) -> anyhow::Result<安裝統計> {
    let mut 統計 = 安裝統計::default();
    for 條目結果 in
        fs::read_dir(源目錄).with_context(|| format!("無法讀取整備區目錄: {}", 源目錄.display()))?
    {
        let 條目 = 條目結果?;
        let 源路徑 = 條目.path();
        let 名稱 = match 條目.file_name().into_string() {
            Ok(name) => name,
            Err(_) => continue,
        };
        if 名稱.starts_with('.') {
            continue;
        }
        if 是用戶詞典產物(&名稱) || (是頂層 && 是頂層運行時狀態(&名稱)) {
            log::warn!(
                "跳過整備區中的用戶運行時數據 (不覆寫目標): {}",
                源路徑.display()
            );
            continue;
        }

        let 目標路徑 = 目標目錄.join(&名稱);
        let 文件類型 = 條目.file_type()?;
        if 文件類型.is_dir() {
            統計 += 部署複製目錄(&源路徑, &目標路徑, false)?;
        } else if 文件類型.is_file() {
            統計 += 按需複製文件(&源路徑, &目標路徑)?;
        }
    }
    Ok(統計)
}

/// 將 STAGING_DIR (stage/) 中的可重現運行時資源與 build/ 產物部署至 TARGET_DIR
/// (自動跳過任何 `*.userdb`, `user.yaml`, `installation.yaml`, `sync/`, 防止覆寫用家個人數據)
pub fn 部署輸入法固件(整備場地: &Path, 目標場地: &Path) -> anyhow::Result<()> {
    log::debug!(
        "部署輸入法固件: {} -> {}",
        整備場地.display(),
        目標場地.display()
    );

    if !整備場地.exists() {
        bail!(
            "找不到整備區目錄: {} (請先執行 rime build)",
            整備場地.display()
        );
    }

    let 整備規範 = fs::canonicalize(整備場地).unwrap_or_else(|_| 整備場地.to_path_buf());
    let 目標規範 = fs::canonicalize(目標場地).unwrap_or_else(|_| 目標場地.to_path_buf());
    if 整備規範 == 目標規範 {
        log::info!(
            "整備區與部署目標爲同一目錄 ({}), 無需複製文件; 若使用桌面輸入法前端, 請在前端觸發重新部署以生效",
            目標場地.display()
        );
        return Ok(());
    }

    let 統計 = 部署複製目錄(整備場地, 目標場地, true)?;
    if 統計.更新文件數 == 0 {
        log::info!("部署目標已是最新, 未動任何文件: {}", 目標場地.display());
    } else {
        log::info!(
            "已部署至目標位置: {} (共更新 {} 卷文件)",
            目標場地.display(),
            統計.更新文件數
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::assert_ok;

    #[test]
    fn 測試部署輸入法固件() {
        let 臨時場地 = tempfile::tempdir().unwrap();
        let 整備場地 = 臨時場地.path().join("stage");
        let 目標場地 = 臨時場地.path().join("target");

        fs::create_dir_all(整備場地.join("build")).unwrap();
        fs::create_dir_all(整備場地.join("opencc")).unwrap();
        fs::create_dir_all(整備場地.join("lua/sync")).unwrap();
        fs::write(整備場地.join("build/default.yaml"), "schema_list: []\n").unwrap();
        fs::write(整備場地.join("build/luna_pinyin.table.bin"), b"BIN").unwrap();
        fs::write(整備場地.join("opencc/t2s.json"), "{}").unwrap();
        fs::write(整備場地.join("lua/sync/helper.lua"), "return {}\n").unwrap();
        fs::write(整備場地.join("zh-hant-t-essay-bgw.gram"), b"GRAM").unwrap();

        // 即使整備區中殘留用戶詞典或用戶運行時狀態文件, 部署時亦絕不得覆寫目標目錄
        fs::create_dir_all(整備場地.join("luna_pinyin.userdb")).unwrap();
        fs::write(整備場地.join("luna_pinyin.userdb/CURRENT"), "STALE-STAGE\n").unwrap();
        fs::write(整備場地.join("luna_pinyin.userdb.kct"), b"STALE-KCT").unwrap();
        fs::write(
            整備場地.join("user.yaml"),
            "var:\n  previously_selected_schema: stale\n",
        )
        .unwrap();
        fs::write(
            整備場地.join("installation.yaml"),
            "installation_id: stage-stale\n",
        )
        .unwrap();
        fs::create_dir_all(整備場地.join("sync")).unwrap();
        fs::write(整備場地.join("sync/dump.txt"), "stale-sync\n").unwrap();

        // 在目標目錄預置用家既有個人詞庫與運行時配置
        fs::create_dir_all(目標場地.join("luna_pinyin.userdb")).unwrap();
        fs::write(
            目標場地.join("luna_pinyin.userdb/CURRENT"),
            "USER-REAL-DB\n",
        )
        .unwrap();
        fs::write(
            目標場地.join("user.yaml"),
            "var:\n  previously_selected_schema: my_schema\n",
        )
        .unwrap();
        fs::write(
            目標場地.join("installation.yaml"),
            "installation_id: real-user-id\n",
        )
        .unwrap();

        assert_ok!(部署輸入法固件(&整備場地, &目標場地));

        // 可重現產物與運行時資源正確部署 (含嵌套 lua/sync/)
        assert!(目標場地.join("build/default.yaml").exists());
        assert!(目標場地.join("build/luna_pinyin.table.bin").exists());
        assert!(目標場地.join("opencc/t2s.json").exists());
        assert!(目標場地.join("lua/sync/helper.lua").exists());
        assert!(目標場地.join("zh-hant-t-essay-bgw.gram").exists());

        // 用家既有的 userdb, user.yaml, installation.yaml 與 sync 絲毫不受覆寫或污染
        assert_eq!(
            fs::read_to_string(目標場地.join("luna_pinyin.userdb/CURRENT")).unwrap(),
            "USER-REAL-DB\n"
        );
        assert!(!目標場地.join("luna_pinyin.userdb.kct").exists());
        assert_eq!(
            fs::read_to_string(目標場地.join("user.yaml")).unwrap(),
            "var:\n  previously_selected_schema: my_schema\n"
        );
        assert_eq!(
            fs::read_to_string(目標場地.join("installation.yaml")).unwrap(),
            "installation_id: real-user-id\n"
        );
        assert!(!目標場地.join("sync").exists());
    }

    #[test]
    fn 測試部署輸入法固件_整備與目標同目錄安全退讓() {
        let 臨時場地 = tempfile::tempdir().unwrap();
        let 前端目錄 = 臨時場地.path().join("Rime");
        fs::create_dir_all(&前端目錄).unwrap();
        fs::write(前端目錄.join("default.custom.yaml"), "patch: {}\n").unwrap();

        assert_ok!(部署輸入法固件(&前端目錄, &前端目錄));
        assert_eq!(
            fs::read_to_string(前端目錄.join("default.custom.yaml")).unwrap(),
            "patch: {}\n"
        );
    }
}
