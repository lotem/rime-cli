# rime-plum

新一代 Rime [東風破] 配方管理與離線構建部署庫 (Rust Library), 供命令行工具 (`rime-cli`) 與圖形化 Rime 配置程序共用.

## 核心能力

- **配方名錄與解析** (`manifest`, `recipe`, `catalog`): 解析 `recipe.toml`, `<name>.recipe.toml`, `catalog.toml` 與本機 `config.toml`; 保留 TOML 源文件書寫順序, 支持詞法作用域名錄, 子目錄子配方與參數校驗.
- **依賴圖展開與執行** (`prescription`): 進程內展開傳遞依賴, 去重, 循環檢測, 白跑預覽與分步執行.
- **安全下載與分流安裝** (`download`, `install`, `package`): 防呆式 Git 倉庫同步與安全檢出, 按四場地管線 (`pkg/` -> `src/` + `stage/` -> `target/`) 分流編譯期源碼與運行時資源.
- **引擎構建, 補丁與驗證** (`rime_levers`): 調用 `librime` 生成補丁 (`*.custom.yaml`), 離線編譯二進制詞典 (`stage/build/`) 與模擬按鍵測試.
- **跨平台前端探測與部署** (`frontend`, `deploy`): 自動探測鼠須管 (`squirrel`), 小狼毫 (`weasel`), `ibus-rime`, `fcitx-rime`, `fcitx5-rime` 與 `emacs-rime` 用戶目錄並安全同步部署.

完整架構與命令行用法請見倉庫主文檔: <https://github.com/lotem/rime-cli>.
