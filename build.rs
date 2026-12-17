use std::path::Path;

fn main() {
    // Windows MSVC 下對 rime.dll 啓用原生延遲加載, 避免 rime get 等無須引擎的子命令
    // 在進程啓動期即鎖定 rime.dll (或因缺少 rime.dll 而無法啓動).
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        println!("cargo:rustc-link-arg=/DELAYLOAD:rime.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }

    let librime_lib_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("librime/dist/lib");
    if !librime_lib_dir.is_dir() {
        return;
    }
    let Some(librime_lib_dir) = librime_lib_dir.to_str() else {
        return;
    };
    // 僅在本地開發倉庫存在 librime/dist/lib 時注入動態庫搜索路徑, 方便 cargo run / cargo test 運行
    if cfg!(target_os = "macos") {
        println!("cargo:rustc-env=DYLD_FALLBACK_LIBRARY_PATH={librime_lib_dir}");
    } else if cfg!(unix) {
        println!("cargo:rustc-env=LD_LIBRARY_PATH={librime_lib_dir}");
    } else if cfg!(windows) {
        match std::env::var("PATH") {
            Ok(path) if !path.is_empty() => {
                println!("cargo:rustc-env=PATH={librime_lib_dir};{path}");
            }
            _ => {
                println!("cargo:rustc-env=PATH={librime_lib_dir}");
            }
        }
    }
}
