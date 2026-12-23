# rime-cli 架構設計文檔

`rime-cli` 是新一代 Rime 輸入法配方管理器與數據構建工具, 整合了早期 `rime-make` 原型的四場地管線思想與 `librime` 引擎調用能力, 旨在取代傳統 `/plum/` (`rime-install`) 腳本, 提供跨平台, 可重現, 支持離線構建與測試的配方管理體系.

本倉庫以 Cargo Workspace 同時提供純庫接口 (`rime-plum` crate) 與命令行入口 (`rime-cli` crate, 二進制名 `rime`), 既可用於終端日常管理與 CI 自動化構建, 也可作爲圖形配置程序的後端. 其中 `rime-plum` 不依賴任何終端界面或 HTTP 框架, 提供可插拔的下載進度回調 (`下載進度回調`), 且將 C++ `librime` 綁定置於默認開啓的可選特性 (`librime`) 之下, 關閉默認特性時可純 Rust 零 C++ 依賴編譯並與未來的 R²ime 純 Rust 引擎無衝突並存.

---

## 一. 設計背景與核心目標

傳統 `/plum/` 腳本及客戶端內嵌部署流程存在以下痛點:

1. **源碼與產物混雜**: 傳統 `librime` 將編譯期源文件, 運行時資源與用戶運行時數據全部混放於單一用戶目錄 (`RimeUserDataDir`), 僅將編譯生成的二進制詞典與合成方案緩存於 `build/` 子目錄.
2. **運行期干擾風險**: 當輸入法客戶端正在運行並通過內存映射 (`mmap`) 讀取 `build/*.bin` 時, 直接在用戶目錄內重新部署容易引發數據不一致或程序崩潰.
3. **缺乏離線構建與分發能力**: 移動端輸入法或輕量級客戶端不宜在設備上執行繁重的詞典編譯, 需要支持在桌面端或服務器上按用家配方預先完成編譯與驗證 ([離線部署]), 再將可重現產物整體同步至目標設備.
4. **腳本維護受限**: 依賴傳遞, 參數化補丁, 本地開發目錄聯調與跨平台路徑處理難以僅靠 Shell 腳本可靠維護.

爲此, `rime-cli` 確立了以下設計目標:

- **隔離式四場地管線**: 在獨立工作區內完成下載緩存, 源碼組裝, 固件編譯與自動化測試, 驗證無誤後再同步至目標位置.
- **明確區分編譯期源碼與運行時產物**: 所有運行時所需文件 (含二進制詞典與資源文件) 均在 `stage/` 目錄中完整重現, 與 `src/` 中的編譯期源文件徹底解耦.
- **可分享配方與本機環境嚴格分離**: `recipe.toml` / `catalog.toml` 純粹描述配方依賴與定製步驟, 可安全分享與跨機複用; 本機路徑與前端偏好嚴格隔離在 `~/.rime/config.toml`.
- **進程內一體化調度**: 無需外部腳本運行時或 `cargo-make`, 單一二進制即可完成從名錄查詢, 交互選單, 依賴展開到構建部署的全流程.

---

## 二. 工作區與四場地架構

默認全局工作區 (`RIME_WORKSPACE` / `--workspace`) 位於 `~/.rime` (Windows 爲 `%USERPROFILE%\.rime`), 下設本機配置文件 `config.toml` 與四個場地目錄:

```mermaid
flowchart LR
    subgraph Config["本機配置 (不隨配方分享)"]
        LocalCfg["~/.rime/config.toml\n([profile.*], 默認 catalogs)"]
    end

    subgraph Workspace["調製配方工作區 (RIME_WORKSPACE, 默認 ~/.rime)"]
        Pkg["pkg/ (DOWNLOAD_DIR)\n配方包 Git 倉庫緩存"]
        Src["src/ (SOURCE_DIR)\n編譯期源文件與補丁"]
        subgraph Stage["stage/ (STAGING_DIR) -- 100% 可重現"]
            Assets["運行時資源\n(*.gram, opencc/, lua/, rime.lua)"]
            Build["stage/build/\n(*.bin, 編譯後 *.schema.yaml)"]
        end
    end

    subgraph Target["部署目標 (TARGET_DIR)"]
        Client["target/ 或前端用戶目錄\n(squirrel / weasel / ibus / fcitx / emacs-rime)"]
    end

    LocalCfg -.->|"套用場地配置檔"| Workspace
    Pkg -->|"rime install\n(分流源碼)"| Src
    Pkg -->|"rime install\n(分流資源)"| Assets
    Src -->|"rime build"| Build
    Stage -->|"rime test (驗證)\nrime deploy (同步)"| Client
```

### 1. 四個場地的職責劃分

- **`pkg/` (`DOWNLOAD_DIR`, `--download-dir`)**: 遠端配方包 Git 倉庫的本地緩存, 按 `<方家>/<名字>` 組織. 多個前端配置檔可共享同一份 `pkg/`, 避免重複拉取.
- **`src/` (`SOURCE_DIR`, `--source-dir`)**: 編譯期源文件目錄. 存放由 `rime install` 解包出的方案與韻書源碼 (`*.yaml`, `essay.txt`, 詞典 `*.txt`), 以及由 `rime add` / `rime patch` 生成的補丁文件 (`*.custom.yaml`). 運行中的輸入法前端不直接讀取 `src/`.
- **`stage/` (`STAGING_DIR`, `--staging-dir`)**: 運行時資產與構建整備目錄, 匯集輸入法運行所需的**全部可重現文件**:
  1. 運行時資源文件 (`*.gram`, `opencc/**`, `lua/**`, `rime.lua`).
  2. 編譯後二進制數據 (`stage/build/*.bin`, 合成後的 `stage/build/*.schema.yaml` 與 `default.yaml`).
  - `stage/` 內所有文件均可由 `pkg/` 與 `src/` 完整重建.
- **`target/` (`TARGET_DIR`, `--target-dir`)**: 最終部署目標目錄.

### 2. 部署目標與本地前端探測

部署目標按以下優先級解析 (命令行參數優先於環境變量, 顯式指定優先於 `config.toml` 中的 `[profile.*]`):

```
顯式 TARGET_DIR (--target-dir) > RIME_FRONTEND (--frontend) > <RIME_WORKSPACE>/target
```

當未顯式指定 `TARGET_DIR` 且啓用了 `--frontend` / `RIME_FRONTEND` (或配置檔中的 `frontend`) 時, 系統進入 **[就地部署]** 模式, 與現有桌面輸入法前端自身的部署流程與手寫補丁 (`*.custom.yaml`) 無縫兼容:
- 未顯式指定的 `SOURCE_DIR` 與 `STAGING_DIR` 一併聯動至前端 [用戶文件夾] (`DOWNLOAD_DIR` 仍保留在 `<RIME_WORKSPACE>/pkg` 供跨前端共享); 同時自動探測前端軟件的共享數據目錄 (`SHARED_DATA_DIR`, 如鼠須管 `SharedSupport`, 小狼毫 `WeaselRoot\data`, Linux `/usr/share/rime-data`), 在調用 `librime` (`build` / `add` / `patch`) 時作爲 `RimeTraits.shared_data_dir` 後備源碼目錄.
- `rime install --frontend <name>` 直接將配方源碼 (排除 `*.custom.yaml`) 與運行時資源 (`opencc/`, `lua/`, `rime.lua`, `*.gram`) 裝入前端 [用戶文件夾].
- `rime deploy --frontend <name>` 與 `rime install --frontend <name> --deploy` 在 [就地部署] 下自動喚起前端自身的重新部署程序 (如 `Squirrel --reload`, `WeaselDeployer.exe /deploy`, `fcitx5-remote -r`, `fcitx-remote -r`; 無通用 CLI 的前端則輸出手動部署提示), 避免與運行中的前端爭搶 `build/*.bin` 文件鎖.
- 若需 [離線部署] (四場地完全隔離構建, 如移動端或 CI 打包), 不指定 `--frontend` 或顯式指定 `--target-dir` / `--source-dir` / `--staging-dir` 即可.

支持自動探測 (`--frontend auto`) 或顯式指定 6 種本地輸入法前端:
- `squirrel`: macOS 鼠須管 (`~/Library/Rime`)
- `weasel`: Windows 小狼毫 (讀取註冊表 `RimeUserDir`, 回退 `%APPDATA%\Rime`)
- `ibus-rime`: Linux IBus (`~/.config/ibus/rime`)
- `fcitx-rime`: Linux Fcitx 4 (`~/.config/fcitx/rime`)
- `fcitx5-rime`: Linux Fcitx 5 (`~/.local/share/fcitx5/rime`)
- `emacs-rime`: 通過 `emacs --quick --batch` 或常見配置路徑定位 `user-emacs-directory/rime`

可通過 `rime env` 隨時檢視當前生效的全部場地變量與已探測前端.

---

## 三. 數據類型與配方構建轉換規則

通過嚴格區分編譯期源碼 (`src/`) 與運行時產物 (`stage/`), 不同類型的配方遵循統一的數據流轉規則:

| 配方數據類型 | 典型示例 | `pkg/` -> `src/` (源碼準備) | `src/` -> `stage/` (構建與組裝) |
| :--- | :--- | :--- | :--- |
| **純源碼配方** | `prelude`, `luna-pinyin`, `cangjie`, `lotem/rime-octagram-data` | `rime install` 分流 `*.yaml` (排除 `*.custom.yaml`, `*.recipe.yaml`), `essay.txt` 與詞典 `*.txt` 至 `src/`; `rime patch` / `add` 寫入 `src/*.custom.yaml` | `rime build` 編譯生成 `stage/build/*.bin` 與 `stage/build/*.schema.yaml` |
| **預編譯資源配方** | `lotem/rime-octagram-data@hant` (`*.gram`), `emoji` (`opencc/`), Lua 插件 (`lua/`, `rime.lua`) | 無編譯期源碼 (或僅分流其附帶的 `*.yaml` 配置) | `rime install` 直接將運行時資源複製至 `stage/` |
| **自定義規則配方** | 含 `[install]` 段落的 `recipe.toml` 或子目錄子配方 (如 `others/recipes/cn_dicts.recipe.toml`) | 按 `[install].source` 精確白名單通配分流至 `src/` (受 `[install].exclude` 過濾) | 按 `[install].assets` 分流至 `stage/`; 預留 `[recipe].build` 供未來自定義語料編譯工具擴展 |

---

## 四. 配方模型與作用域設計

### 1. 可分享配方與本機環境隔離

系統嚴格區分兩種 TOML 文件, 防止引用他人配方時誤改本機環境:

- **配方文件 (`recipe.toml`, `<name>.recipe.toml`) 與配方名錄 (`catalog.toml`)**:
  - 100% 可分享, 可版本控制, 可跨機重現.
  - 使用 `#[serde(deny_unknown_fields)]` 嚴格禁止夾帶 `[profile.*]` 或本機路徑偏好.
  - 保留 TOML 源文件書寫順序 (`IndexMap`), 名錄展示與參數提問順序完全遵循作者編排.
- **本機工作區配置 (`<RIME_WORKSPACE>/config.toml`, 默認 `~/.rime/config.toml`)**:
  - 僅存本機 `[profile.<name>]` (場地路徑與前端配置檔) 以及本機默認疊加的 `catalogs`.
  - 不接受 `steps`, 與配方職責徹底解耦.

示例 -- 本機 `~/.rime/config.toml`:

```toml
[profile.default]
frontend = "auto"

[profile.emacs-rime]
frontend = "emacs-rime"
target_dir = "~/.config/emacs-rime"
```

示例 -- 可分享的個人配方倉庫 `my-rime/recipe.toml` (一鍵安裝: `cd my-rime && rime install --deploy` 或遠端 `rime install alice/my-rime --deploy`):

```toml
[recipe]
id = "my-rime"
name = "我的主力配置"
dependencies = [
  "prelude",
  "luna-pinyin",
  { recipe = ":octagram", params = { schema = "luna_pinyin", variant = "hant" } },
]

steps = [
  { add = ["luna_pinyin"] },
  { patch = { config = "default", key = "menu/page_size", value = "9" } },
]
```

### 2. 術語與引用語法

區分以下核心概念:
- **[名錄] 與 [目錄]**: [名錄] 指代配方清單索引 (`catalog.toml`, 即 `配方名錄`); [目錄] 專指文件系統目錄 (directory).
- **[配方名片]**: 具體遠端 Git 倉庫的完整標識, 嚴格採用 `方家/名字[@版本]` 格式 (如 `rime/rime-prelude`, `lotem/rime-octagram-data@hant`), 代碼中不做任何隱式 `rime/rime-*` 前綴猜測.
- **[配方引用]**: 用家在命令行或配方中書寫的目標定位表達式, 支持:
  - 名錄簡寫與版本覆寫: `prelude`, `luna-pinyin`, `octagram@hans`
  - 完整配方名片: `rime/rime-prelude`, `lotem/rime-octagram-data@hant`
  - 名錄或同倉子配方: `:preset`, `:octagram`, `:user`, `:others/recipes/full`
  - 指定倉庫子配方 (支持倉庫內安全相對子路徑): `rime/plum:extra`, `emoji:customize`, `iDvel/rime-ice:others/recipes/full`
  - 本地目錄與單文件配方: `.`, `./my-rime`, `.:user`, `../plum:extra`, `my.recipe.toml` (本地目錄直接讀取, 絕不觸動其 Git 狀態)

子配方 `[repo]:<name>` 與 `:<name>` 統一遵循約定優先級: **優先查找 `<倉庫根>/<name>.recipe.toml`, 其次回退至倉庫內 `catalog.toml` 的 `[recipes.<name>]`**.

### 3. 詞法作用域名錄與倉庫上下文

- **離線優先基礎名錄**: 啓動時按順序疊加 **內置 `default_catalog.toml` -> `<RIME_WORKSPACE>/config.toml` 的 `catalogs` -> 當前目錄 `./catalog.toml` (若存在)**. 默認開箱即可完全離線查表與白跑; 若需跟隨遠端動態更新的官方名錄, 用家可在 `~/.rime/config.toml` 中主動加入 `catalogs = ["rime/plum"]`.
- 當展開某個具體配方時, 若其聲明了 `[recipe].catalogs` 或所屬倉庫根目錄存在 `catalog.toml`, 系統以 RAII 詞法作用域臨時疊加一份局部名錄, **僅在展開該配方的 `dependencies` 與 `steps` 期間生效**, 返回後自動釋放, 絕不污染調用方或兄弟配方.
- 每個展開步驟均攜帶 [倉庫上下文] (`所屬倉庫`), 確保遠端配方內部的 `:<name>` 始終在自身所屬倉庫內查找, 不會被用家當前工作目錄中的同名文件劫持.

### 4. 參數化配方與空格傳參

爲避免冒號過載, 逗號轉義及 Windows PowerShell 劈分逗號等坑, 系統徹底不採用冒號+逗號行內拼串, 讓命令行與 TOML 各自使用最清澈的原生表達:

- **命令行**: 獨立詞元 `紐=值` 緊跟在目標配方之後, 支持一條命令同時爲多個配方傳入各自參數; 零配方名且全爲 `紐=值` 時自動歸屬當前目錄 `./recipe.toml`:
  ```bash
  rime install :octagram schema=luna_pinyin variant=hans
  rime install prelude emoji:customize schema=luna_pinyin :octagram schema=luna_pinyin variant=hans
  cd my-rime && rime install variant=hans
  ```
- **TOML (`dependencies` 與 `steps`)**: 統一支持字符串簡寫或結構化表 `{ recipe = "...", params = { ... } }`, 並在展開時替換 `{param}` 佔位符 (兼容 YAML 行內映射 `{__include: grammar:/{variant}}`). 完整 TOML 格式與選項詳見 [docs/formats.md](docs/formats.md).

### 5. YAML 靜態依賴分析與免 `recipe.toml` 安裝

爲降低社區方案倉庫的維護門檻 (`rime new` 腳手架與未知包安裝複用同一套純 Rust 分析引擎 `rime-plum::analyze`):

- **靜態掃描與自有資產扣除**: 掃描目錄中的 `*.schema.yaml` (`schema.dependencies`, `*_translator.dictionary`, `reverse_lookup.dictionary`, `__include`/`__patch` 跨文件引用, `grammar.language`, `opencc_config` 並自動排除 OpenCC 內置標準簡繁配置), `*.dict.yaml` (流式頭部截斷至 `...` 解析 `import_tables` 與 `use_preset_vocabulary`, 不解析正文詞條) 與頂層 `*.yaml`, 扣除本目錄自有資產與同一命令已顯式提供的資產, 得出外部缺失資產及引用出處.
- **名錄可信資產索引 (`provides`) 與本地緩存實時刷新**:
  - `catalog.toml` 條目支持以 `provides = ["schema:...", "dict:...", "config:...", "opencc:...", "gram:...", "essay"]` 顯式聲明提供的資產 (亦支持無前綴簡寫). 生效詞法作用域名錄 (內置快照 + `config.toml` + 配方 `catalogs`) 構成可信數據源.
  - 構建資產反向索引時, 凡已在本地 `pkg/` 緩存的名錄倉庫均優先以實時掃描結果刷新其資產表; 同批安裝中前序展開的配方 (如 `:preset`) 也會將其本地實際資產即時併入 `已提供資產`, 既保證全新離線環境開箱可用, 又能及時反映上游新增或未登記的資產改動.
- **腳本友好的四態決策邊界**:
  - **唯一可信命中 (`唯一命中`)**: 生效名錄顯式 `provides` 中恰好唯一命中一個無必填參數的配方 -> **自動納入依賴圖, 不停下確認**, 保障腳本無人值守自主運行.
  - **重名歧義 / 約定猜測 / 未找到**: 不可靠或信息不足 -> 在交互終端下通過 `依賴確認回調` 詢問用家選擇或輸入來源; 在非交互/腳本模式下默認**嚴格報錯中止**並列出候選與引用出處 (可按需以 `--ignore-unresolved` 顯式忽略, 或以 `--dry-run` 白跑檢視告警).
- **觸發範圍**:
  - `rime new`: 掃描目標目錄分析依賴, 自動將 `唯一命中` 寫入 `dependencies`, 交互詢問未決項 (非交互模式自動生成 `# TODO` 註釋).
  - `rime install` / `rime download`: 僅對「不在生效名錄中且無 `recipe.toml`」的未知配方包自動觸發分析與遞歸展開; 既有 `recipe.toml` 或名錄條目始終嚴格遵循其顯式聲明.

---

## 五. 命令行子命令與執行管線

### 1. 進程內一體化管線

```mermaid
sequenceDiagram
    autonumber
    actor User as 用家
    participant CLI as rime-cli (進程內調度)
    participant FS as 工作區 (pkg / src / stage / target)

    User->>CLI: rime install [--select] [--dry-run] [--deploy] [配方 紐=值 ...]
    CLI->>FS: 1. 載入 config.toml 與生效名錄 (含詞法作用域名錄)
    CLI->>FS: 2. 展開依賴圖 (去重 + 循環檢測) 並同步遠端倉庫 -> pkg/
    CLI->>FS: 3. 分流編譯期源碼 -> src/, 運行時資源 -> stage/
    CLI->>FS: 4. 執行步驟 (add / patch -> src/*.custom.yaml, select -> target/user.yaml)
    Note over CLI,FS: 若指定 --dry-run (白跑), 僅輸出展開計劃後結束, 不落盤
    CLI->>FS: 5. (--build / --deploy) RimeDeploy(src -> stage/build)
    CLI->>FS: 6. (--deploy) RimeInitialize(stage) 驗證方案會話
    CLI->>FS: 7. (--deploy) 同步 stage/ -> target/ 或前端用戶目錄
```

### 2. 子命令與場地映射規約

| 子命令 | 輸入場地 | 輸出場地 | `librime` `RimeTraits` 映射 | 職責說明 |
| :--- | :--- | :--- | :--- | :--- |
| `rime new [name]` | 目標目錄現有 YAML 與生效名錄 | `<目錄>/recipe.toml` | *(不調用 `librime`)* | 智能腳手架: 掃描目錄內 YAML 資產並分析依賴, 自動填入名錄唯一命中依賴並交互確認未決項 (無方案/韻書時生成個人配置模板), 既有文件絕不覆蓋. |
| `rime catalog sync / add` | 遠端或 `DOWNLOAD_DIR` 倉庫與 `catalog.toml` | `catalog.toml` (無損編輯) | *(不調用 `librime`)* | 維護配方名錄: `sync` 掃描倉庫無損刷新 `provides` (支持 `--dry-run` / `--check` 供 CI 校驗); `add` 收錄新包並自動推導標識, 中文名, `dependencies` 與 `provides`, 全程保留手寫註釋. |
| `rime list [-l] [keywords...]` | 生效名錄 | *(標準輸出)* | *(不調用 `librime`)* | 只讀列出當前生效名錄 (保留 TOML 原序; 帶參數時按命令行順序展開). |
| `rime env [vars...]` | 工作區與系統環境 | *(標準輸出)* | *(不調用 `librime`)* | 查詢 `RIME_WORKSPACE`, 四場地路徑, `RIME_FRONTEND` 與已探測前端. |
| `rime download [-s] [--ignore-unresolved] [recipes...]` | 遠端 Git 倉庫 | `DOWNLOAD_DIR/<方家>/<名字>` | *(不調用 `librime`)* | 下載目標配方及其傳遞依賴至 `pkg/` (未知包自動分析依賴), 支持 `-s/--select` 選單. |
| `rime install [-s] [--no-download] [--dry-run] [--ignore-unresolved] [--build] [--deploy] [recipes...]` | `DOWNLOAD_DIR` / 本地目錄 | `SOURCE_DIR` 及 `STAGING_DIR` (可串聯構建與部署) | 執行 `add`/`patch`/`select`/`build`/`test` 時按需調用 | 展開配方依賴與步驟並分流安裝 (無 `recipe.toml` 未知包自動分析依賴); `--dry-run` 爲白跑預覽; `-s/--select` 啓動終端多選菜單. |
| `rime add <schemata...>` | `SOURCE_DIR` | `SOURCE_DIR/default.custom.yaml` | `shared/user = SOURCE_DIR`, `staging = STAGING_DIR/build` | 向 `default.custom.yaml` 的 `patch/schema_list` 追加輸入方案. |
| `rime patch <cfg> <k> <v>` | `SOURCE_DIR` | `SOURCE_DIR/<cfg>.custom.yaml` | `shared/user = SOURCE_DIR`, `staging = STAGING_DIR/build` | 調用 `RimeLeversApi` 生成與手寫格式一致的配置補丁. |
| `rime select <schema>` | `TARGET_DIR/user.yaml` | `TARGET_DIR/user.yaml` | `shared/user/prebuilt/staging = TARGET_DIR` | 就地讀寫目標目錄 `user.yaml` 的 `var/previously_selected_schema`, 保留既有運行時紐且不污染 `src/` 與 `stage/`. |
| `rime build` | `SOURCE_DIR` | `STAGING_DIR/build` | `shared/user = SOURCE_DIR`, `prebuilt/staging = STAGING_DIR/build` | 編譯方案與詞典二進制至 `stage/build/`. |
| `rime test [schemata...]` | `STAGING_DIR` | *(測試結果)* | `shared = STAGING_DIR`, `prebuilt = STAGING_DIR/build`, `user = 臨時目錄` | 使用隔離的臨時用戶目錄對 `stage/` 啓動會話並模擬按鍵驗證方案可用性, 不在 `stage/` 遺留 `*.userdb` 或 `user.yaml`. |
| `rime deploy` | `STAGING_DIR` | `TARGET_DIR` | *(不調用 `librime`)* | 遞歸同步 `stage/` 可重現內容至部署目標, 主動跳過任何 `*.userdb`, `user.yaml`, `installation.yaml` 與 `sync/`, 絕不覆寫用家個人數據. |
| `rime get [tag] [--frontend <name>]` | GitHub Releases | `rime` 所在目錄或前端程序目錄 | *(不調用 `librime`)* | 下載並校驗 `librime` 引擎動態庫更新: 默認更新 `rime` 程序所在目錄 (Windows / macOS), 顯式指定 `--frontend` 且前端支持時更新前端目錄 (如 Windows 小狼毫). |

---

## 六. 防呆原則與安全邊界

- **本地 Git 倉庫防呆**: 同步 `pkg/` 下的本地 Git 倉庫時, 絕不靜默覆蓋用家未提交修改, 同名未追蹤文件或分叉的本地提交; 先校驗工作區狀態並以 `CheckoutBuilder::safe()` 安全檢出, 再更新分支引用與 `HEAD`.
- **本地目錄只讀安全**: 直接從本地目錄 (`.`, `./my-rime`) 安裝配方時, 絕不執行任何 Git 切分支或重置操作.
- **已安裝文件指紋防呆 (`installed.toml`)**: 在 `<RIME_WORKSPACE>/installed.toml` 記錄由 `rime install` 寫入文件的 SHA-256 指紋; 覆寫目標目錄文件前會校驗磁盤指紋, 拒絕靜默覆蓋未受管或已被用家手工修改的文件 (特別保護 [就地部署] 下前端用戶目錄中的既有配置; 確認覆寫時需顯式傳入 `-f/--force`).
- **路徑穿越防護**: 子配方路徑嚴格拒絕開頭/結尾 `/`, 空路徑段 `//`, `.`, `..`, 反斜槓 `\` 與額外冒號; 對舊式冒號行內傳參 (如 `emoji:customize:schema=luna_pinyin`) 主動提示改用空格寫法.
- **參數與依賴圖防護**: 參數出現在配方前, 重複賦值, 缺少必填項或傳入未知參數均即時報錯; 展開依賴時進行調用棧循環檢測, 並按 `(安裝源, 安裝規則)` 自動去重.

---

## 七. 後續演進與預留能力

- **自定義預處理構建鉤子 (`[recipe].build`)**: 已在 `配方元數據` 預留 `build` 欄位, 未來用於支持從原始語料編譯 `.gram`, 調用 `opencc_dict` 生成 `.ocd2` 或運行腳本生成韻書.
- **圖形化前端集成**: 直接依賴 `rime-plum` crate (並掛載自定義 `下載進度回調`) 作爲配方管理後端, 複用名錄查詢, 計劃展開與部署管線.
- **R²ime 純 Rust 引擎後端**: 依託 `rime-plum` 的可選 `librime` 特性邊界, 未來可平滑引入純 Rust 編譯與測試後端而不破壞既有配方生態.
