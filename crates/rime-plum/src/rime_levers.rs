use anyhow::{anyhow, bail};
use librime_sys::{
    rime_api_call, rime_module_call, rime_struct_new, RimeConfig, RimeLeversApi, RimeSchemaList,
    RimeTraits,
};
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use yaml_rust2::{Yaml, YamlLoader};

#[cfg(test)]
pub fn 設置引擎啓動參數(工作場地: &Path) -> anyhow::Result<()> {
    設置引擎構建與整備參數(工作場地, 工作場地)
}

pub fn 設置引擎構建與整備參數(
    源碼場地: &Path, 整備場地: &Path
) -> anyhow::Result<()> {
    設置引擎共享與構建參數(源碼場地, 源碼場地, 整備場地)
}

/// 設置 `librime` 引擎的 `shared_data_dir`, `user_data_dir` 與 `staging_dir` (`<整備場地>/build`)
/// (在就地部署模式下將前端軟件的 `shared_data_dir` 作爲後備源碼目錄傳入引擎)
pub fn 設置引擎共享與構建參數(
    共享場地: &Path,
    源碼場地: &Path,
    整備場地: &Path,
) -> anyhow::Result<()> {
    let 編譯產物場地 = 整備場地.join("build");
    log::debug!(
        "設置引擎啓動參數. 共享場地: {}, 源碼場地: {}, 整備場地: {}, 編譯產物場地: {}",
        共享場地.display(),
        源碼場地.display(),
        整備場地.display(),
        編譯產物場地.display()
    );
    std::fs::create_dir_all(源碼場地)?;
    std::fs::create_dir_all(&編譯產物場地)?;
    let 共享場地〇 = CString::new(共享場地.to_str().ok_or(anyhow!("路徑編碼轉換錯誤"))?)?;
    let 源碼場地〇 = CString::new(源碼場地.to_str().ok_or(anyhow!("路徑編碼轉換錯誤"))?)?;
    let 編譯產物場地〇 = CString::new(編譯產物場地.to_str().ok_or(anyhow!("路徑編碼轉換錯誤"))?)?;
    let 品名〇 = CString::new(env!("CARGO_PKG_NAME"))?;
    let 版本〇 = CString::new(env!("CARGO_PKG_VERSION"))?;
    let mut 啓動參數: RimeTraits = rime_struct_new!();
    啓動參數.data_size = std::mem::size_of::<RimeTraits>() as std::ffi::c_int;
    啓動參數.shared_data_dir = 共享場地〇.as_ptr();
    啓動參數.user_data_dir = 源碼場地〇.as_ptr();
    啓動參數.prebuilt_data_dir = 編譯產物場地〇.as_ptr();
    啓動參數.staging_dir = 編譯產物場地〇.as_ptr();
    啓動參數.distribution_name = 品名〇.as_ptr();
    啓動參數.distribution_code_name = 品名〇.as_ptr();
    啓動參數.distribution_version = 版本〇.as_ptr();
    rime_api_call!(setup, &mut 啓動參數);
    Ok(())
}

pub fn 製備輸入法固件() -> anyhow::Result<()> {
    log::debug!("製備輸入法固件");
    rime_api_call!(deployer_initialize, std::ptr::null_mut());
    if rime_api_call!(deploy) == 0 {
        rime_api_call!(finalize);
        bail!("製備輸入法固件失敗");
    }
    rime_api_call!(finalize);
    Ok(())
}

pub fn 測試輸入法固件(整備場地: &Path, 衆方案: &[String]) -> anyhow::Result<()> {
    log::debug!(
        "測試輸入法固件. 整備場地: {}, 方案: {:?}",
        整備場地.display(),
        衆方案
    );
    let 編譯產物場地 = 整備場地.join("build");
    let 默認配置文件 = 編譯產物場地.join("default.yaml");
    if !默認配置文件.exists() {
        bail!("整備區尚未完成構建, 缺少文件: {}", 默認配置文件.display());
    }

    // 測試會話使用隔離的臨時 user_data_dir, 避免 librime 在 STAGING_DIR 中留下 *.userdb / user.yaml 等運行時狀態
    let 臨時用戶目錄 = tempfile::Builder::new().prefix("rime-test-").tempdir()?;
    let 臨時整備目錄 = 臨時用戶目錄.path().join("build");
    std::fs::create_dir_all(&臨時整備目錄)?;

    let 共享數據目錄〇 = CString::new(整備場地.to_str().ok_or(anyhow!("路徑編碼轉換錯誤"))?)?;
    let 編譯產物目錄〇 = CString::new(編譯產物場地.to_str().ok_or(anyhow!("路徑編碼轉換錯誤"))?)?;
    let 臨時用戶目錄〇 = CString::new(
        臨時用戶目錄
            .path()
            .to_str()
            .ok_or(anyhow!("路徑編碼轉換錯誤"))?,
    )?;
    let 臨時整備目錄〇 = CString::new(臨時整備目錄.to_str().ok_or(anyhow!("路徑編碼轉換錯誤"))?)?;
    let 品名〇 = CString::new(env!("CARGO_PKG_NAME"))?;
    let 版本〇 = CString::new(env!("CARGO_PKG_VERSION"))?;

    let mut 啓動參數: RimeTraits = rime_struct_new!();
    啓動參數.data_size = std::mem::size_of::<RimeTraits>() as std::ffi::c_int;
    啓動參數.shared_data_dir = 共享數據目錄〇.as_ptr();
    啓動參數.user_data_dir = 臨時用戶目錄〇.as_ptr();
    啓動參數.prebuilt_data_dir = 編譯產物目錄〇.as_ptr();
    啓動參數.staging_dir = 臨時整備目錄〇.as_ptr();
    啓動參數.distribution_name = 品名〇.as_ptr();
    啓動參數.distribution_code_name = 品名〇.as_ptr();
    啓動參數.distribution_version = 版本〇.as_ptr();
    rime_api_call!(setup, &mut 啓動參數);
    rime_api_call!(initialize, std::ptr::null_mut());

    let 會話 = rime_api_call!(create_session);
    if 會話 == 0 {
        rime_api_call!(finalize);
        bail!("無法創建 Rime 測試會話");
    }

    let 待測方案列表: Vec<String> = if 衆方案.is_empty() {
        let mut 方案清單: RimeSchemaList = unsafe { std::mem::zeroed() };
        let mut 列表 = Vec::new();
        if rime_api_call!(get_schema_list, &mut 方案清單) != 0 {
            for i in 0..方案清單.size {
                let 項 = unsafe { &*方案清單.list.add(i) };
                if !項.schema_id.is_null() {
                    if let Ok(id) = unsafe { CStr::from_ptr(項.schema_id) }.to_str() {
                        列表.push(id.to_owned());
                    }
                }
            }
            rime_api_call!(free_schema_list, &mut 方案清單);
        }
        列表
    } else {
        衆方案.to_vec()
    };

    let 測試按鍵〇 = CString::new("rime")?;
    let mut 測試錯誤 = None;
    for 方案 in &待測方案列表 {
        let 方案〇 = CString::new(方案.as_str())?;
        if rime_api_call!(select_schema, 會話, 方案〇.as_ptr()) == 0 {
            測試錯誤 = Some(anyhow!("無法選中輸入方案: {}", 方案));
            break;
        }
        if rime_api_call!(simulate_key_sequence, 會話, 測試按鍵〇.as_ptr()) == 0 {
            測試錯誤 = Some(anyhow!("輸入方案按鍵模擬失敗: {}", 方案));
            break;
        }
        rime_api_call!(clear_composition, 會話);
        log::info!("方案測試通過: {}", 方案);
    }

    rime_api_call!(destroy_session, 會話);
    rime_api_call!(finalize);
    // 顯式先關閉引擎再釋放臨時用戶目錄, 確保 Windows 下所有 userdb 文件句柄均已關閉
    drop(臨時用戶目錄);

    if let Some(err) = 測試錯誤 {
        return Err(err);
    }
    Ok(())
}

fn 獲取引擎用戶目錄() -> anyhow::Result<PathBuf> {
    let mut 緩衝 = vec![0u8; 4096];
    rime_api_call!(
        get_user_data_dir_s,
        緩衝.as_mut_ptr() as *mut std::ffi::c_char,
        緩衝.len()
    );
    let 路徑 = unsafe { CStr::from_ptr(緩衝.as_ptr() as *const std::ffi::c_char) }
        .to_str()
        .map_err(|e| anyhow!("用戶數據目錄路徑非有效 UTF-8: {}", e))?;
    if 路徑.is_empty() {
        bail!("引擎用戶數據目錄尚未初始化");
    }
    Ok(PathBuf::from(路徑))
}

struct 自定義補丁引用狀態 {
    內聯引用: Option<String>,
    頂層補丁引用列表: Vec<String>,
}

fn 讀取自定義補丁引用狀態(自定義文件: &Path) -> 自定義補丁引用狀態 {
    let mut 狀態 = 自定義補丁引用狀態 {
        內聯引用: None,
        頂層補丁引用列表: Vec::new(),
    };
    let Ok(文本) = std::fs::read_to_string(自定義文件) else {
        return 狀態;
    };
    let Ok(文檔列表) = YamlLoader::load_from_str(&文本) else {
        return 狀態;
    };
    let Some(Yaml::Hash(根映射)) = 文檔列表.first() else {
        return 狀態;
    };

    if let Some(Yaml::Hash(補丁映射)) = 根映射.get(&Yaml::String("patch".to_owned())) {
        if let Some(Yaml::String(引用)) = 補丁映射.get(&Yaml::String("__include".to_owned()))
        {
            狀態.內聯引用 = Some(引用.clone());
        }
    }

    if let Some(Yaml::Array(補丁列表)) = 根映射.get(&Yaml::String("__patch".to_owned())) {
        for 項 in 補丁列表 {
            if let Yaml::Hash(項映射) = 項 {
                if let Some(Yaml::Hash(追加映射)) = 項映射.get(&Yaml::String("patch/+".to_owned()))
                {
                    if let Some(Yaml::String(引用)) =
                        追加映射.get(&Yaml::String("__include".to_owned()))
                    {
                        狀態.頂層補丁引用列表.push(引用.clone());
                    }
                }
            }
        }
    }

    狀態
}

fn 構造追加補丁條目節點(引用: &str) -> anyhow::Result<RimeConfig> {
    let 轉義引用 = 引用.replace('\\', "\\\\").replace('"', "\\\"");
    let 條目文本 = format!("\"patch/+\": {{ __include: \"{}\" }}\n", 轉義引用);
    let 條目文本〇 = CString::new(條目文本)?;
    let mut 節點: RimeConfig = rime_struct_new!();
    if rime_api_call!(config_load_string, &mut 節點, 條目文本〇.as_ptr()) == 0 {
        bail!("無效的補丁引用 YAML: {}", 引用);
    }
    Ok(節點)
}

fn 追加頂層補丁引用(
    自定義配置名: &str,
    清理內聯引用: bool,
    待追加引用: &[&str],
) -> anyhow::Result<()> {
    rime_api_call!(deployer_initialize, std::ptr::null_mut());
    let 執行結果 = (|| -> anyhow::Result<()> {
        let mut 自定義配置: RimeConfig = rime_struct_new!();
        let 配置名〇 = CString::new(自定義配置名)?;
        if rime_api_call!(user_config_open, 配置名〇.as_ptr(), &mut 自定義配置) == 0 {
            bail!("無法打開用戶自定義配置: {}", 自定義配置名);
        }

        let 操作結果 = (|| -> anyhow::Result<()> {
            if 清理內聯引用 {
                let 內聯紐〇 = CString::new("patch/__include")?;
                rime_api_call!(config_clear, &mut 自定義配置, 內聯紐〇.as_ptr());
            }
            let 追加紐〇 = CString::new("__patch/@next")?;
            for 引用 in 待追加引用 {
                let mut 條目 = 構造追加補丁條目節點(引用)?;
                let 寫入結果 = rime_api_call!(
                    config_set_item,
                    &mut 自定義配置,
                    追加紐〇.as_ptr(),
                    &mut 條目
                );
                rime_api_call!(config_close, &mut 條目);
                if 寫入結果 == 0 {
                    bail!("無法向 {} 追加 __patch 條目: {}", 自定義配置名, 引用);
                }
            }
            Ok(())
        })();

        rime_api_call!(config_close, &mut 自定義配置);
        操作結果
    })();
    rime_api_call!(finalize);
    執行結果
}

/// 統一以頂層 `__patch:` 列表 (`- "patch/+": { __include: <引用> }`) 寫入外部補丁引用:
/// - 不修改用家的 `patch:` 映射, 避免 `patch/__include` 導致用家原有的 `/+` 追加語法被提前消耗而變成覆蓋;
/// - 天然支持多個外部補丁引用任意疊加, 重複寫入相同引用時冪等跳過;
/// - 若目標文件遺留了舊版 `patch/__include`, 一併無損遷移至頂層 `__patch:` 列表.
fn 寫入外部補丁引用(目標配置: &str, 值: &str) -> anyhow::Result<()> {
    let 新引用 = 值.trim();
    if 新引用.is_empty() {
        bail!("外部補丁引用不能爲空");
    }
    let 基名 = 目標配置.strip_suffix(".schema").unwrap_or(目標配置);
    let 自定義配置名 = format!("{基名}.custom");
    let 用戶目錄 = 獲取引擎用戶目錄()?;
    let 自定義文件 = 用戶目錄.join(format!("{自定義配置名}.yaml"));
    let 狀態 = 讀取自定義補丁引用狀態(&自定義文件);

    let mut 待追加: Vec<String> = Vec::new();
    let 清理內聯引用 = 狀態.內聯引用.is_some();
    if let Some(舊引用) = 狀態.內聯引用 {
        if !狀態.頂層補丁引用列表.iter().any(|項| 項 == &舊引用) {
            待追加.push(舊引用);
        }
    }
    if !狀態.頂層補丁引用列表.iter().any(|項| 項 == 新引用)
        && !待追加.iter().any(|項| 項 == 新引用)
    {
        待追加.push(新引用.to_string());
    }

    if !清理內聯引用 && 待追加.is_empty() {
        log::info!("補丁已存在, 跳過重複寫入. {目標配置}:/__patch += {新引用}");
        return Ok(());
    }

    let 引用切片: Vec<&str> = 待追加.iter().map(String::as_str).collect();
    追加頂層補丁引用(&自定義配置名, 清理內聯引用, &引用切片)?;
    log::info!("已追加補丁引用. {目標配置}:/__patch += {新引用}");
    Ok(())
}

pub fn 配置補丁(目標配置: &str, 紐: &str, 值: &str) -> anyhow::Result<()> {
    log::debug!("配置補丁: {目標配置}:/{紐} = {值}");

    if 紐 == "__include" {
        return 寫入外部補丁引用(目標配置, 值);
    }

    let 目標配置〇 = CString::new(目標配置)?;
    let 紐〇 = CString::new(紐)?;
    let 值〇 = CString::new(值)?;

    let mut 值解析爲節點樹: RimeConfig = rime_struct_new!();
    if rime_api_call!(config_load_string, &mut 值解析爲節點樹, 值〇.as_ptr()) == 0 {
        bail!("無效的 YAML 值: {}", 值);
    }

    let levers_模塊名〇 = CString::new("levers")?;
    let levers = rime_api_call!(find_module, levers_模塊名〇.as_ptr());
    if levers.is_null() {
        bail!("沒有 levers 模塊");
    }

    let 配置工具名稱〇 = CString::new("rime-cli")?;
    let 自定義配置 = rime_module_call!(
        levers => RimeLeversApi,
        custom_settings_init,
        目標配置〇.as_ptr(),
        配置工具名稱〇.as_ptr()
    );

    // 可能已有自定義配置, 先加載
    rime_module_call!(levers => RimeLeversApi, load_settings, 自定義配置);
    // 生成補丁
    if rime_module_call!(
        levers => RimeLeversApi,
        customize_item,
        自定義配置,
        紐〇.as_ptr(),
        &mut 值解析爲節點樹
    ) != 0
    {
        rime_module_call!(levers => RimeLeversApi, save_settings, 自定義配置);
        log::info!("補丁打好了. {目標配置}:/{紐}");
    }

    rime_module_call!(levers => RimeLeversApi, custom_settings_destroy, 自定義配置);
    rime_api_call!(config_close, &mut 值解析爲節點樹);

    Ok(())
}

pub fn 加入輸入方案列表(衆輸入方案: &[String]) -> anyhow::Result<()> {
    log::debug!("加入輸入方案列表: {:#?}", 衆輸入方案);
    rime_api_call!(deployer_initialize, std::ptr::null_mut());

    let mut 自定義配置: RimeConfig = rime_struct_new!();
    let 默認配置的自定義〇 = CString::new("default.custom")?;
    rime_api_call!(
        user_config_open,
        默認配置的自定義〇.as_ptr(),
        &mut 自定義配置
    );
    let mut 既有方案 = vec![];
    let 方案列表〇 = CString::new("patch/schema_list")?;
    let 既有方案數 = rime_api_call!(config_list_size, &mut 自定義配置, 方案列表〇.as_ptr()) as u64;
    for i in 0..既有方案數 {
        let 列表項〇 = CString::new(format!("patch/schema_list/@{}/schema", i))?;
        let 方案 = rime_api_call!(config_get_cstring, &mut 自定義配置, 列表項〇.as_ptr());
        if !方案.is_null() {
            既有方案.push(unsafe { CStr::from_ptr(方案) }.to_str()?.to_owned());
        }
    }
    let 新增方案 = 衆輸入方案.iter().filter(|方案| !既有方案.contains(方案));
    let 新增列表項〇 = CString::new("patch/schema_list/@next/schema")?;
    for 方案 in 新增方案 {
        let 方案〇 = CString::new(方案.to_owned())?;
        rime_api_call!(
            config_set_string,
            &mut 自定義配置,
            新增列表項〇.as_ptr(),
            方案〇.as_ptr()
        );
    }
    rime_api_call!(config_close, &mut 自定義配置);

    rime_api_call!(finalize);
    Ok(())
}

pub fn 選擇輸入方案(方案: &str) -> anyhow::Result<()> {
    log::debug!("選擇輸入方案: {方案}");
    rime_api_call!(deployer_initialize, std::ptr::null_mut());

    let mut 用戶配置: RimeConfig = rime_struct_new!();
    let 用戶配置〇 = CString::new("user")?;
    rime_api_call!(user_config_open, 用戶配置〇.as_ptr(), &mut 用戶配置);
    let 用家之選〇 = CString::new("var/previously_selected_schema")?;
    let 方案〇 = CString::new(方案.to_owned())?;
    rime_api_call!(
        config_set_string,
        &mut 用戶配置,
        用家之選〇.as_ptr(),
        方案〇.as_ptr()
    );
    rime_api_call!(config_close, &mut 用戶配置);

    rime_api_call!(finalize);
    Ok(())
}

/// 在部署目標目錄中就地讀寫 `user.yaml`, 更新 `var/previously_selected_schema`
/// 同時保留既有的用戶運行時配置紐, 且不污染 `src/` 或 `stage/` 目錄
pub fn 在目標目錄選擇輸入方案(目標目錄: &Path, 方案: &str) -> anyhow::Result<()> {
    log::debug!(
        "在目標目錄選擇輸入方案. 目標目錄: {}, 方案: {}",
        目標目錄.display(),
        方案
    );
    std::fs::create_dir_all(目標目錄)?;
    let 目標目錄〇 = CString::new(目標目錄.to_str().ok_or(anyhow!("路徑編碼轉換錯誤"))?)?;
    let 品名〇 = CString::new(env!("CARGO_PKG_NAME"))?;
    let 版本〇 = CString::new(env!("CARGO_PKG_VERSION"))?;
    let mut 啓動參數: RimeTraits = rime_struct_new!();
    啓動參數.data_size = std::mem::size_of::<RimeTraits>() as std::ffi::c_int;
    啓動參數.shared_data_dir = 目標目錄〇.as_ptr();
    啓動參數.user_data_dir = 目標目錄〇.as_ptr();
    啓動參數.prebuilt_data_dir = 目標目錄〇.as_ptr();
    啓動參數.staging_dir = 目標目錄〇.as_ptr();
    啓動參數.distribution_name = 品名〇.as_ptr();
    啓動參數.distribution_code_name = 品名〇.as_ptr();
    啓動參數.distribution_version = 版本〇.as_ptr();
    rime_api_call!(setup, &mut 啓動參數);
    選擇輸入方案(方案)
}

#[cfg(test)]
mod tests {
    use super::*;

    use claims::assert_ok;
    use lazy_static::lazy_static;
    use std::fs::{read_to_string, write};
    use std::path::PathBuf;
    use std::sync::{Once, RwLock};

    lazy_static! {
        static ref 公共測試場地: PathBuf = std::env::temp_dir().join("rime_levers_tests");
    }
    // 公共測試場地只需在各項測試開始之前清理一次.
    static 預備公共測試場地: Once = Once::new();
    // rime::Deployer 是個單例, 同一時刻只能服務一片場地.
    // 公共場地中的測試可以並發執行, 持讀鎖. 專用場地的測試持寫鎖.
    static 佔用引擎機位: RwLock<()> = RwLock::new(());

    fn 預備() {
        預備公共測試場地.call_once(|| {
            if 公共測試場地.exists() {
                assert_ok!(std::fs::remove_dir_all(&*公共測試場地));
            }
        });
        assert_ok!(設置引擎啓動參數(&公共測試場地));
    }

    #[test]
    fn 測試配置補丁_全局配置() {
        let _佔 = 佔用引擎機位.read().unwrap_or_else(|e| e.into_inner());
        預備();
        assert_ok!(配置補丁("default", "menu/page_size", "5"));

        let 結果文件 = 公共測試場地.join("default.custom.yaml");
        let 補丁文件內容 = assert_ok!(read_to_string(&結果文件));
        assert!(補丁文件內容.contains(
            r#"
patch:
  "menu/page_size": 5"#
        ));
    }

    #[test]
    fn 測試配置補丁_輸入方案() {
        let _佔 = 佔用引擎機位.read().unwrap_or_else(|e| e.into_inner());
        預備();
        assert_ok!(配置補丁("ohmyrime.schema", "menu/page_size", "9"));

        let 結果文件 = 公共測試場地.join("ohmyrime.custom.yaml");
        let 補丁文件內容 = assert_ok!(read_to_string(&結果文件));
        assert!(補丁文件內容.contains(
            r#"
patch:
  "menu/page_size": 9"#
        ));
    }

    #[test]
    fn 測試配置補丁_列表值() {
        let _佔 = 佔用引擎機位.read().unwrap_or_else(|e| e.into_inner());
        預備();
        assert_ok!(配置補丁(
            "patch_list",
            "starcraft/races",
            r#"[protoss, terran, zerg]"#
        ));

        let 結果文件 = 公共測試場地.join("patch_list.custom.yaml");
        let 補丁文件內容 = assert_ok!(read_to_string(&結果文件));
        println!("補丁文件內容: {}", 補丁文件內容);
        assert!(補丁文件內容.contains(
            r#"
patch:
  "starcraft/races":
    - protoss
    - terran
    - zerg"#
        ));
    }

    #[test]
    fn 測試配置補丁_字典值() {
        let _佔 = 佔用引擎機位.read().unwrap_or_else(|e| e.into_inner());
        預備();
        assert_ok!(配置補丁(
            "patch_map",
            "starcraft/workers",
            r#"{protoss: probe, terran: scv, zerg: drone}"#
        ));

        let 結果文件 = 公共測試場地.join("patch_map.custom.yaml");
        let 補丁文件內容 = assert_ok!(read_to_string(&結果文件));
        assert!(補丁文件內容.contains(
            r#"
patch:
  "starcraft/workers":
    protoss: probe
    terran: scv
    zerg: drone"#
        ));
    }

    #[test]
    fn 測試製備輸入法固件() {
        let _佔 = 佔用引擎機位.write().unwrap_or_else(|e| e.into_inner());
        let 專用測試場地 = std::env::temp_dir().join("rime_levers_tests_build");
        if 專用測試場地.exists() {
            assert_ok!(std::fs::remove_dir_all(&專用測試場地));
        }
        assert_ok!(設置引擎啓動參數(&專用測試場地));
        assert_ok!(write(
            專用測試場地.join("default.yaml"),
            r#"
schema_list:
  - schema: ohmyrime
"#,
        ));
        assert_ok!(write(
            專用測試場地.join("ohmyrime.schema.yaml"),
            r#"
schema:
  schema_id: ohmyrime
"#,
        ));

        assert_ok!(製備輸入法固件());

        assert!(專用測試場地.join("installation.yaml").exists());
        assert!(專用測試場地.join("user.yaml").exists());
        let 整備區 = 專用測試場地.join("build");
        let 默認配置文件 = 整備區.join("default.yaml");
        let 默認配置內容 = assert_ok!(read_to_string(&默認配置文件));
        assert!(默認配置內容.contains(
            r#"
schema_list:
  - schema: ohmyrime"#
        ));
        let 輸入方案文件 = 整備區.join("ohmyrime.schema.yaml");
        let 輸入方案內容 = assert_ok!(read_to_string(&輸入方案文件));
        assert!(輸入方案內容.contains(
            r#"
schema:
  schema_id: ohmyrime"#
        ));
    }

    #[test]
    fn 測試加入輸入方案列表() {
        let _佔 = 佔用引擎機位.write().unwrap_or_else(|e| e.into_inner());
        let 專用測試場地 = std::env::temp_dir().join("rime_levers_tests_add");
        if 專用測試場地.exists() {
            assert_ok!(std::fs::remove_dir_all(&專用測試場地));
        }
        assert_ok!(設置引擎啓動參數(&專用測試場地));

        let 新增輸入方案 = vec!["protoss".to_owned(), "terran".to_owned()];
        assert_ok!(加入輸入方案列表(&新增輸入方案));

        let 自定義配置 = 專用測試場地.join("default.custom.yaml");
        assert!(自定義配置.exists());
        let 自定義配置內容 = assert_ok!(read_to_string(&自定義配置));
        assert!(自定義配置內容.contains(
            r#"patch:
  schema_list:
    - {schema: protoss}
    - {schema: terran}"#
        ));

        let 新增輸入方案 = vec!["terran".to_owned(), "zerg".to_owned()];
        assert_ok!(加入輸入方案列表(&新增輸入方案));
        let 自定義配置內容 = assert_ok!(read_to_string(&自定義配置));
        assert!(自定義配置內容.contains(
            r#"patch:
  schema_list:
    - {schema: protoss}
    - {schema: terran}
    - {schema: zerg}"#
        ));
    }

    #[test]
    fn 測試選擇輸入方案() {
        let _佔 = 佔用引擎機位.write().unwrap_or_else(|e| e.into_inner());
        let 專用測試場地 = std::env::temp_dir().join("rime_levers_tests_select");
        if 專用測試場地.exists() {
            assert_ok!(std::fs::remove_dir_all(&專用測試場地));
        }
        assert_ok!(設置引擎啓動參數(&專用測試場地));

        let grrrr_之選 = "protoss";
        assert_ok!(選擇輸入方案(grrrr_之選));

        let 用戶配置 = 專用測試場地.join("user.yaml");
        assert!(用戶配置.exists());
        let 用戶配置內容 = assert_ok!(read_to_string(&用戶配置));
        assert!(用戶配置內容.contains(
            r#"var:
  previously_selected_schema: protoss"#
        ));

        let boxer_之選 = "terran";
        assert_ok!(選擇輸入方案(boxer_之選));

        let 用戶配置內容 = assert_ok!(read_to_string(&用戶配置));
        assert!(用戶配置內容.contains(
            r#"var:
  previously_selected_schema: terran"#
        ));
    }

    #[test]
    fn 測試源碼與整備分離構建及測試() {
        let _佔 = 佔用引擎機位.write().unwrap_or_else(|e| e.into_inner());
        let 專用測試場地 = std::env::temp_dir().join("rime_levers_tests_src_stage");
        if 專用測試場地.exists() {
            assert_ok!(std::fs::remove_dir_all(&專用測試場地));
        }
        let 源碼場地 = 專用測試場地.join("src");
        let 整備場地 = 專用測試場地.join("stage");

        assert_ok!(設置引擎構建與整備參數(&源碼場地, &整備場地));
        assert_ok!(write(
            源碼場地.join("default.yaml"),
            r#"
schema_list:
  - schema: ohmyrime
menu:
  page_size: 5
"#,
        ));
        assert_ok!(write(
            源碼場地.join("ohmyrime.schema.yaml"),
            r#"
schema:
  schema_id: ohmyrime
  name: OhMyRime
engine:
  translators:
    - table_translator
translator:
  dictionary: ohmyrime
  enable_user_dict: true
"#,
        ));
        assert_ok!(write(
            源碼場地.join("ohmyrime.dict.yaml"),
            r#"---
name: ohmyrime
version: "0.1"
sort: by_weight
...
中州韻	rime	100
東風破	plum	90
鼠須管	squirrel	80
小狼毫	weasel	70
輸入法	ime	60
"#,
        ));

        assert_ok!(製備輸入法固件());

        // 編譯產物應位於 stage/build/ 而非 src/build/
        assert!(整備場地.join("build/default.yaml").exists());
        assert!(整備場地.join("build/ohmyrime.schema.yaml").exists());
        assert!(整備場地.join("build/ohmyrime.table.bin").exists());
        assert!(!源碼場地.join("build/ohmyrime.schema.yaml").exists());

        // 在 stage/ 場地驗證構建結果, 並確認測試期間不在 stage/ 遺留任何 userdb / user.yaml / installation.yaml
        assert_ok!(測試輸入法固件(&整備場地, &["ohmyrime".to_owned()]));
        assert!(!整備場地.join("user.yaml").exists());
        assert!(!整備場地.join("installation.yaml").exists());
        assert!(!整備場地.join("ohmyrime.userdb").exists());
        let 整備條目: Vec<String> = std::fs::read_dir(&整備場地)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        assert_eq!(整備條目, vec!["build".to_string()]);
    }

    #[test]
    fn 測試在目標目錄就地選擇輸入方案_保留既有配置且不建立build子目錄() {
        let _佔 = 佔用引擎機位.write().unwrap_or_else(|e| e.into_inner());
        let 臨時目錄 = tempfile::tempdir().unwrap();
        let 目標目錄 = 臨時目錄.path().join("target_user");
        std::fs::create_dir_all(&目標目錄).unwrap();

        let 用戶配置 = 目標目錄.join("user.yaml");
        assert_ok!(write(
            &用戶配置,
            r#"var:
  last_build_time: 1700000000
  option:
    ascii_mode: true
  previously_selected_schema: old_schema
"#,
        ));

        assert_ok!(在目標目錄選擇輸入方案(&目標目錄, "luna_pinyin"));

        let 更新後 = assert_ok!(read_to_string(&用戶配置));
        assert!(
            更新後.contains("previously_selected_schema: luna_pinyin"),
            "預期寫入新選中方案, 實際內容:\n{}",
            更新後
        );
        assert!(
            更新後.contains("last_build_time: 1700000000"),
            "預期保留既有的 last_build_time, 實際內容:\n{}",
            更新後
        );
        assert!(
            更新後.contains("ascii_mode: true"),
            "預期保留既有的 option/ascii_mode, 實際內容:\n{}",
            更新後
        );
        assert!(
            !目標目錄.join("build").exists(),
            "不應在部署目標目錄產生多餘的 build 子目錄"
        );
    }

    #[test]
    fn 測試後備共享數據目錄與用戶補丁合成構建() {
        let tmp = tempfile::tempdir().unwrap();
        let 共享目錄 = tmp.path().join("shared");
        let 用戶目錄 = tmp.path().join("user");
        let 整備目錄 = tmp.path().join("stage");
        std::fs::create_dir_all(&共享目錄).unwrap();
        std::fs::create_dir_all(&用戶目錄).unwrap();

        // 僅在 shared_data_dir 中放置基礎 default.yaml, 用戶目錄只放補丁 default.custom.yaml
        std::fs::write(
            共享目錄.join("default.yaml"),
            "config_version: '1.0'\nmenu:\n  page_size: 5\nschema_list: []\n",
        )
        .unwrap();
        std::fs::write(
            用戶目錄.join("default.custom.yaml"),
            "patch:\n  menu/page_size: 9\n",
        )
        .unwrap();

        assert_ok!(設置引擎共享與構建參數(
            &共享目錄,
            &用戶目錄,
            &整備目錄
        ));
        assert_ok!(製備輸入法固件());

        let 編譯結果 = assert_ok!(read_to_string(整備目錄.join("build/default.yaml")));
        assert!(
            編譯結果.contains("page_size: 9"),
            "應以 shared_data_dir 爲基礎並套用 user_data_dir 補丁, 實際內容:\n{}",
            編譯結果
        );
    }

    #[test]
    fn 測試八股文語法補丁展開無多餘嵌套() {
        let _佔用 = 佔用引擎機位.write().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let 源碼目錄 = tmp.path().join("src");
        let 整備目錄 = tmp.path().join("stage");
        std::fs::create_dir_all(&源碼目錄).unwrap();

        std::fs::write(
            源碼目錄.join("default.yaml"),
            "config_version: '1.0'\nschema_list:\n  - schema: demo\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("grammar.yaml"),
            r#"hant:
  grammar:
    language: zh-hant-t-essay-bgw
  translator/contextual_suggestions: true
  translator/max_homophones: 7
  translator/max_homographs: 7
"#,
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("demo.dict.yaml"),
            "---\nname: demo\nversion: '1.0'\nsort: by_weight\n...\n測\tce\t1\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("demo.schema.yaml"),
            r#"schema:
  schema_id: demo
  name: 測試方案
translator:
  dictionary: demo
"#,
        )
        .unwrap();

        assert_ok!(設置引擎共享與構建參數(
            &源碼目錄,
            &源碼目錄,
            &整備目錄
        ));
        assert_ok!(配置補丁("demo.schema", "__include", "grammar:/hant"));
        assert_ok!(製備輸入法固件());

        let 編譯結果 = assert_ok!(read_to_string(整備目錄.join("build/demo.schema.yaml")));
        assert!(
            編譯結果.contains("schema_id: demo"),
            "應保留既有 schema 節點, 實際內容:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("dictionary: demo"),
            "應保留既有 translator/dictionary, 實際內容:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("grammar:\n  language: \"zh-hant-t-essay-bgw\""),
            "應展開頂層 grammar/language, 實際內容:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("contextual_suggestions: true"),
            "應展開 translator/contextual_suggestions, 實際內容:\n{}",
            編譯結果
        );
        assert!(
            !編譯結果.contains("grammar:\n  grammar:"),
            "不應出現多餘的 grammar 嵌套, 實際內容:\n{}",
            編譯結果
        );
    }

    #[test]
    fn 測試外部補丁頂層列表疊加與冪等去重與舊版遷移() {
        let _佔用 = 佔用引擎機位.write().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let 源碼目錄 = tmp.path().join("src");
        let 整備目錄 = tmp.path().join("stage");
        std::fs::create_dir_all(&源碼目錄).unwrap();

        std::fs::write(
            源碼目錄.join("default.yaml"),
            "config_version: '1.0'\nschema_list:\n  - schema: demo\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("grammar.yaml"),
            "hant:\n  grammar:\n    language: zh-hant-t-essay-bgw\n  translator/contextual_suggestions: true\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("emoji_suggestion.yaml"),
            "patch:\n  switches/@next:\n    name: emoji_suggestion\n    reset: 1\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("extra_patch.yaml"),
            "patch:\n  speller/auto_select: true\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("demo.dict.yaml"),
            "---\nname: demo\nversion: '1.0'\nsort: by_weight\n...\n測\tce\t1\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("demo.schema.yaml"),
            "schema:\n  schema_id: demo\n  name: 測試\nswitches:\n  - name: ascii_mode\ntranslator:\n  dictionary: demo\n",
        )
        .unwrap();

        assert_ok!(設置引擎共享與構建參數(
            &源碼目錄,
            &源碼目錄,
            &整備目錄
        ));
        let 自定義路徑 = 源碼目錄.join("demo.custom.yaml");

        // 1. 首次寫入單個 __include: 直接寫入頂層 __patch 列表, 不污染 patch: 映射
        assert_ok!(配置補丁("demo.schema", "__include", "grammar:/hant"));
        let 首次內容 = assert_ok!(read_to_string(&自定義路徑));
        assert!(
            首次內容.contains("__patch:")
                && 首次內容.contains("patch/+")
                && 首次內容.contains("grammar:/hant"),
            "應直接寫入頂層 __patch 列表, 實際內容:\n{}",
            首次內容
        );

        // 2. 重複寫入同一引用: 冪等跳過
        assert_ok!(配置補丁("demo.schema", "__include", "grammar:/hant"));
        let 重複後內容 = assert_ok!(read_to_string(&自定義路徑));
        assert_eq!(
            重複後內容.matches("grammar:/hant").count(),
            1,
            "重複寫入不應重複追加 grammar:/hant:\n{}",
            重複後內容
        );

        // 3. 追加第二, 第三個不同引用, 並疊加普通單紐補丁 (測試與 levers 共存)
        assert_ok!(配置補丁(
            "demo.schema",
            "__include",
            "emoji_suggestion:/patch"
        ));
        assert_ok!(配置補丁(
            "demo.schema",
            "__include",
            "extra_patch:/patch"
        ));
        assert_ok!(配置補丁("demo.schema", "menu/page_size", "9"));
        let 最終自定義 = assert_ok!(read_to_string(&自定義路徑));
        assert!(
            最終自定義.contains("grammar:/hant")
                && 最終自定義.contains("emoji_suggestion:/patch")
                && 最終自定義.contains("extra_patch:/patch")
                && 最終自定義.contains("\"menu/page_size\": 9"),
            "三項外部補丁與普通單紐補丁應全部共存, 實際內容:\n{}",
            最終自定義
        );

        // 4. 交由真實 librime 編譯, 驗證所有補丁同時生效且原方案字段完整保留
        assert_ok!(製備輸入法固件());
        let 編譯結果 = assert_ok!(read_to_string(整備目錄.join("build/demo.schema.yaml")));
        assert!(
            編譯結果.contains("schema_id: demo"),
            "應保留 schema_id:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("dictionary: demo"),
            "應保留 translator/dictionary:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("grammar:\n  language: \"zh-hant-t-essay-bgw\""),
            "應展開 grammar/language:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("contextual_suggestions: true"),
            "應展開 translator/contextual_suggestions:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("name: emoji_suggestion"),
            "應展開 emoji_suggestion 開關:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("auto_select: true"),
            "應展開 extra_patch 的 speller/auto_select:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("page_size: 9"),
            "應展開普通單紐補丁 menu/page_size:\n{}",
            編譯結果
        );
    }

    #[test]
    fn 測試外部補丁不破壞用戶既有追加語法() {
        let _佔用 = 佔用引擎機位.write().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let 源碼目錄 = tmp.path().join("src");
        let 整備目錄 = tmp.path().join("stage");
        std::fs::create_dir_all(&源碼目錄).unwrap();

        std::fs::write(
            源碼目錄.join("default.yaml"),
            "config_version: '1.0'\nschema_list:\n  - schema: demo\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("demo.dict.yaml"),
            "---\nname: demo\nversion: '1.0'\nsort: by_weight\n...\n測\tce\t1\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("demo.schema.yaml"),
            "schema:\n  schema_id: demo\n  name: demo\n  version: \"1\"\nengine:\n  filters:\n    - uniquifier\ntranslator:\n  dictionary: demo\n",
        )
        .unwrap();
        std::fs::write(
            源碼目錄.join("demo.custom.yaml"),
            "patch:\n  engine/filters/+:\n    - simplifier\n",
        )
        .unwrap();
        std::fs::write(源碼目錄.join("extra.yaml"), "patch:\n  menu/page_size: 9\n").unwrap();

        assert_ok!(設置引擎共享與構建參數(
            &源碼目錄,
            &源碼目錄,
            &整備目錄
        ));
        assert_ok!(配置補丁("demo.schema", "__include", "extra:/patch"));
        assert_ok!(製備輸入法固件());

        let 編譯結果 = assert_ok!(read_to_string(整備目錄.join("build/demo.schema.yaml")));
        assert!(
            編譯結果.contains("filters:\n    - uniquifier\n    - simplifier"),
            "用戶既有的 engine/filters/+ 應保留追加語義 (同時包含 uniquifier 與 simplifier), 實際內容:\n{}",
            編譯結果
        );
        assert!(
            編譯結果.contains("page_size: 9"),
            "外部補丁 extra:/patch 應同時生效, 實際內容:\n{}",
            編譯結果
        );
    }
}
