# rime-cli 開發規範

本倉庫遵循 R²ime 計劃的代碼與行文規範.

## 語文與格式規範

- **字形**: 統一使用遵循 OpenCC 用字規範的傳統漢字 (如: 爲, 衆, 文件, 默認, 構建, 數據, 軟件, 用家).
- **標點**: 一律使用西文半角標點 (`,` `.` `:` `;` `()` `?` `!` `--`), **代碼註釋, 技術文檔不使用全角標點符號**.
- **引述與書名**: 引述特定名詞以 `[]` 代替中文引號; 引用規範名或篇名以 `<>` 代替書名號.
- **中文編程**: 業務領域的類型名, 函數名, 變量名, 測試名及日誌優先使用清晰精煉的中文; 標準庫, 第三方庫符號及貼近底層綁定的內部模塊沿用原有英文寫法.
- **統一術語**:
  - 區分 [鍵] 與 [紐]: [鍵] 指代鍵盤按鍵開關; [紐] 指代計算機中用於檢索與排序的 key (如紐-值對).
  - 區分 [名錄] 與 [目錄]: [名錄] 指代配方清單索引 (`catalog.toml`, 即 `配方名錄`); [目錄] 專指文件系統目錄 (directory).
  - [配方]: 輸入法程序及數據的分發單位.
  - [配方名片]: 具體配方倉庫的完整標識 (`方家/名字[@版本]`, 如 `rime/rime-prelude`, `lotem/rime-octagram-data@hant`).
  - [配方引用]: 用家在命令行或配方中書寫的配方表達式, 支持名錄簡寫 (`prelude`, `:preset`), 倉庫子配方 (`rime/plum:extra`, `emoji:customize`) 及完整配方名片.
  - [輸入方案]: 呈現給用家的輸入法及其配置.
  - [韻書]: 定義字詞與輸入碼的文件 (詞典).
  - [用家]: 使用軟件的用戶.

## 項目架構約定

- **Cargo Workspace 雙包結構**:
  - `crates/rime-plum` (`rime-plum` crate): 純 Rust 庫 (不依賴命令行, 終端 TUI 與 HTTP 客戶端庫; `librime` 綁定爲默認開啓的可選特性, 下載進度通過 `下載進度回調` 向上報告), 負責配方名錄, 依賴規劃, 下載安裝, 補丁構建與前端部署, 供 `rime-cli` 與圖形前端共用.
  - 根目錄 (`rime-cli` crate, `[[bin]] name = "rime"`): 薄殼命令行入口 (`src/main.rs`), 終端交互界面 (`src/ui.rs`) 與引擎庫下載子命令 (`src/get_rime.rs`).
- **工作區與四場地管線** (`src/main.rs` 全局場地參數):
  - `RIME_WORKSPACE` (`--workspace`, 默認 `~/.rime`): 全局工作區根路徑, 下設本機配置文件 `<RIME_WORKSPACE>/config.toml` (存儲本機 `[profile.*]` 與默認 `catalogs`, 搭配全局 `--profile`) 及以下四個場地.
  - `DOWNLOAD_DIR` (`--download-dir`, 默認 `<RIME_WORKSPACE>/pkg`): 配方包 Git 倉庫本地緩存.
  - `SOURCE_DIR` (`--source-dir`, 默認 `<RIME_WORKSPACE>/src`): 編譯期源文件 (`*.yaml`, 非文檔 `*.txt`).
  - `STAGING_DIR` (`--staging-dir`, 默認 `<RIME_WORKSPACE>/stage`): 運行時資產與構建整備目錄 (`build/`, `*.gram`, `rime.lua`, `opencc/`, `lua/`).
  - `TARGET_DIR` (`--target-dir`, 默認 `<RIME_WORKSPACE>/target`): 最終部署目標目錄 (或由 `--frontend` 指向前端 Rime 用戶文件夾).
- **防呆原則**: 操作 `pkg/` 下的本地 Git 倉庫時, 不得靜默覆蓋用家的未提交修改, 同名未追蹤文件或分叉的本地提交; 優先先做工作區校驗與 `CheckoutBuilder::safe()` 檢出, 再更新分支引用與 `HEAD`.
- **日誌輸出**: 業務代碼避免隨意使用 `println!`, 統一通過 `log::debug!` / `log::info!` / `log::warn!` 輸出 (文本交互界面除外).

## 構建與測試指引

- **推薦方式 (`cargo-make`, 詳見 `Makefile.toml`)**:
  - 直接運行 `cargo make build`, `cargo make test` (自動附帶 `--test-threads=1`), `cargo make clippy` (自動附帶 `--all-targets -- -D warnings`) 與 `cargo make run <子命令>`, 自動注入各平台 `librime` 環境變量且統一在工作區根目錄執行.
- **手動 `cargo` 環境變量**:
  - macOS / Windows 手動編譯與測試需指定 `LIBRIME_INCLUDE_DIR="${PWD}/librime/dist/include"` 與 `LIBRIME_LIB_DIR="${PWD}/librime/dist/lib"`.
  - macOS 需附帶 `RUSTFLAGS="-C link-arg=-Wl,-rpath,@executable_path"`; 直接運行 `./target/debug/rime` 需設置 `DYLD_FALLBACK_LIBRARY_PATH="${PWD}/librime/dist/lib"`.
  - 由於 `librime` 存在全局單例狀態, 手動運行單元測試須附帶 `-- --test-threads=1`.
- **跨平台 CI**: 修改 `Cargo.toml` 依賴與特性時, 須同時兼顧 `ubuntu-latest`, `macos-latest` 與 `windows-latest` (MSVC `+crt-static`) 三平台構建與打包.
