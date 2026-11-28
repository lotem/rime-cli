# rime-plum

新一代 Rime [東風破] 配方管理與離線構建部署庫 (Rust Library), 供 `rime-cli` 與各平台圖形化 Rime 配置程序共用.

## 核心能力

- **解析配方, 配方名錄** (`manifest`, `recipe`, `catalog`): 解析 `recipe.toml`, `<name>.recipe.toml`, `catalog.toml` 與本機 `config.toml`; 支持詞法作用域名錄, 子目錄子配方, 參數校驗, 智能模板腳手架 (`創建配方模板`).
- **依賴圖展開執行** (`prescription`): 進程內展開遞歸依賴, 支持去重, 循環檢測, 白跑預覽與分步執行.
- **下載進度回調** (`download`, `install`, `package`): 防呆式 Git 倉庫同步/檢出, 提供可插拔的 `下載進度回調` (`下載參數::附帶進度回調`) 供終端或圖形進度條對接, 並按四場地管線 (`pkg/` -> `src/` + `stage/` -> `target/`) 分流編譯期源碼與運行時資源.
- **構建, 補丁與驗證** (`rime_levers`): 調用 `librime` 生成補丁 (`*.custom.yaml`), 離線編譯二進制詞典 (`stage/build/`), 模擬按鍵測試及就地更新目標目錄 `user.yaml` (`在目標目錄選擇輸入方案`).
- **跨平台前端探測與部署** (`frontend`, `deploy`): 自動探測鼠須管 (`squirrel`), 小狼毫 (`weasel`), `ibus-rime`, `fcitx-rime`, `fcitx5-rime` 與 `emacs-rime` 用戶目錄並安全同步部署.

## Cargo 特性

- `librime` (**默認開啓**): 啓用 `rime_levers` 模塊並鏈接 C++ `librime` (`librime-sys`).
- 關閉默認特性 (`default-features = false`): 零 C++ 依賴純 Rust 編譯, 保留名錄查詢, 依賴規劃, 配方腳手架, Git 下載, 文件分流安裝與前端探測部署能力 (亦用於 `docs.rs` 純 Rust 文檔構建):

```toml
[dependencies]
rime-plum = { version = "0.1", default-features = false }
```

完整架構與命令行用法請見倉庫主文檔: <https://github.com/lotem/rime-cli>.
