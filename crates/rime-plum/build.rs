use std::path::Path;

fn main() {
    let librime_lib_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../librime/dist/lib");
    if !librime_lib_dir.is_dir() {
        return;
    }
    let resolved = std::fs::canonicalize(&librime_lib_dir).unwrap_or(librime_lib_dir);
    let Some(dir_str) = resolved.to_str() else {
        return;
    };
    // 僅在本地開發倉庫存在 librime/dist/lib 時注入動態庫搜索路徑, 方便 cargo test 運行
    if cfg!(target_os = "macos") {
        println!("cargo:rustc-env=DYLD_FALLBACK_LIBRARY_PATH={dir_str}");
    } else if cfg!(unix) {
        println!("cargo:rustc-env=LD_LIBRARY_PATH={dir_str}");
    } else if cfg!(windows) {
        match std::env::var("PATH") {
            Ok(path) if !path.is_empty() => {
                println!("cargo:rustc-env=PATH={dir_str};{path}");
            }
            _ => {
                println!("cargo:rustc-env=PATH={dir_str}");
            }
        }
    }
}
