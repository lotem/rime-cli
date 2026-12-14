# rime-cli TOML 配置文件格式與選項參考

本文檔詳細說明 `rime-cli` (`rime-plum`) 使用的四類 TOML 文件的結構, 欄位, 默認值, 校驗規則與典型寫法.

## 文件總覽

| 文件 | 職責 | 常見位置 | 是否分享 |
| --- | --- | --- | --- |
| `recipe.toml` / `<name>.recipe.toml` | [配方說明書]: 描述單個配方包或子配方的元數據, 依賴, 參數, 安裝規則與步驟 | 配方倉庫根目錄/子目錄, 或本地任意處方路徑 | 是 (嚴禁寫入本機路徑或 `[profile.*]`) |
| `catalog.toml` | [配方名錄]: 集中登記配方簡稱, 倉庫名片, 傳遞依賴, 資產索引 (`provides`) 與元配方集合 | 內置快照, `rime/plum`, 個人或團隊擴充名錄倉庫 | 是 |
| `config.toml` | [本機工作區配置]: 保存本機默認擴充名錄與各場地/前端配置檔 (`[profile.*]`) | `<RIME_WORKSPACE>/config.toml` (默認 `~/.rime/config.toml`) | 否 (僅限本機) |
| `installed.toml` | [安裝指紋表]: 記錄受管已安裝文件的 SHA-256 校驗值, 用於就地部署寫入防呆 | `<RIME_WORKSPACE>/installed.toml` (默認 `~/.rime/installed.toml`) | 否 (由工具自動維護) |

---

## 通用語法約定

### 1. 配方引用語法

凡接受 [配方引用] 的欄位 (`dependencies`, `steps`, `catalogs` 中的倉庫引用等), 均遵循統一規則:

| 寫法 | 含義 | 示例 |
| --- | --- | --- |
| `<名錄簡寫>` | 在當前生效名錄中按 ID 查找 | `prelude`, `luna-pinyin`, `combo-pinyin` |
| `:<名稱>` | 顯式查當前名錄條目, 或在本地基準目錄下優先查找 `<名稱>.recipe.toml` | `:preset`, `:octagram`, `:others/recipes/full` |
| `<方家>/<名字>[@<版本>]` | 完整 [配方名片] (GitHub 倉庫, 可附分支或標籤) | `rime/rime-prelude`, `lotem/rime-octagram-data@hant` |
| `<倉庫>:<子配方名>` | 指定倉庫或名錄別名內的命名子配方 (優先讀 `<子配方名>.recipe.toml`, 次查該倉 `catalog.toml`) | `emoji:customize`, `rime/plum:extra`, `iDvel/rime-ice:others/recipes/full`, `.:extra` |
| 本地路徑 | 以 `.`, `..`, `./`, `../`, `/`, `~`, 或 Windows 盤符開頭的目錄或單文件 `.toml` | `.`, `../my-rime`, `~/src/rime-emoji:customize`, `./my.recipe.toml` |

> [!NOTE]
> 子配方名須爲倉庫內相對路徑, 不得以 `/` 開頭或結尾, 不得包含 `..`, `\`, 額外 `:` 或 `=`. 命令行傳參以空格分隔寫在配方之後 (例如 `:octagram schema=luna_pinyin variant=hans`), 不支持舊式冒號行內傳參 (`:octagram:schema=...`).

### 2. 參數佔位符 `{param}`

在帶 `[params]` 的配方中, `dependencies` 與 `steps` 內的所有字符串欄位均支持 `{param}` 佔位符替換:
- 參數紐字符集爲 `[A-Za-z0-9_\-\u{4E00}-\u{9FFF}]+` (支持英文, 數字, 下劃線, 連字符與漢字).
- 僅替換純標識符佔位符, 不會誤傷 YAML 行內映射語法 (例如 `{ __include: foo }` 或 `{k: v}`).
- 若模板中引用了未在 `[params]` 中定義的參數, 展開時會立即報錯.

### 3. 欄位嚴格校驗

- `recipe.toml`, `config.toml` 與 `catalog.toml` 的頂層結構均啓用 `deny_unknown_fields`: 拼寫錯誤或在配方/名錄中誤寫 `[profile.*]` 都會立即報錯.
- `catalog.toml` 內的單條 `[recipes.<id>]` 條目爲保持向前兼容, 允許未來新增的可選元數據欄位.

---

## 一, 配方說明書 (`recipe.toml` / `<name>.recipe.toml`)

配方說明書用於描述單個輸入方案倉庫, 子配方或個人配置處方. 頂層包含四個可選段落: `[recipe]`, `[install]`, `[params]`, `[[steps]]`.

### 1. `[recipe]` 基本元數據

| 欄位 | 類型 | 默認值 | 說明 |
| --- | --- | --- | --- |
| `id` | `string` | 無 | 配方標識 (可選, 留空時按文件名或倉庫名推導) |
| `name` | `string` | 無 | 配方顯示名稱 (用於清單與日誌展示) |
| `description` | `string` | 無 | 配方簡要說明 |
| `source` | `string` | 無 | 關聯的 Git [配方名片] (如 `rime/rime-prelude`) 或本地目錄路徑; 留空時, 倉庫主 `recipe.toml` 默認安裝當前倉庫自身, 獨立子配方若無 `[install]` 則視爲純元配方 |
| `build` | `string` | 無 | 預留欄位: 可選的預處理腳本路徑 |
| `catalogs` | `string[]` | `[]` | 詞法作用域名錄列表: 僅在展開本配方的 `dependencies` 與 `steps` 時生效, 不會污染外部工作區名錄. 支持本地 `.toml`/目錄路徑 (相對本配方所在目錄解析) 或遠端倉庫名片 |
| `dependencies` | `(string \| object)[]` | `[]` | 傳遞依賴列表, 在本配方安裝之前按聲明順序展開. 每項可以是簡寫字符串 (`"prelude"`, `"octagram-{variant}"`), 或帶參數的結構化調用 (`{ recipe = "emoji:customize", params = { schema = "{schema}" } }`) |
| `steps` | `Step[]` | `[]` | 行內步驟列表 (與頂層 `[[steps]]` 語法完全相同; 兩者並存時 `[recipe].steps` 先於頂層 `[[steps]]` 執行) |

### 2. `[install]` 自定義安裝規則

省略 `[install]` 時, `rime-cli` 採用默認分流規則:
- **進入 `SOURCE_DIR` (`src/`)**: 倉庫根目錄下的 `*.yaml` (**排除 `*.custom.yaml` 與 `*.recipe.yaml`**) 以及非說明文檔 `*.txt` (排除 `README*`, `LICENSE*`, `COPYING*`, `AUTHORS*`, `CHANGELOG*`, `CMakeLists.txt`).
- **進入 `STAGING_DIR` (`stage/`)**: 根目錄下的 `*.gram`, `rime.lua`, 以及 `opencc/` 與 `lua/` 子目錄內的全部文件.
- **自動忽略**: `.git/`, `recipe.toml`, `*.recipe.toml`, `catalog.toml`, `*.custom.yaml`, `*.recipe.yaml`, `README.md` 等.

需要覆蓋默認規則時 (例如個人配置倉庫要安裝 `*.custom.yaml`, 或子配方只提取倉庫中的部分文件), 添加 `[install]` 段落. 注意: 一旦聲明 `[install]`, 該段落將**整體取代**默認規則 (而非與默認規則疊加), 僅安裝顯式匹配 `source` 或 `assets` 的文件:

| 欄位 | 類型 | 默認值 | 說明 |
| --- | --- | --- | --- |
| `source` | `string[]` | `[]` | 複製到 `SOURCE_DIR` 的相對路徑通配符列表 (支持 `*`, `?`, `**`, 如 `"*.custom.yaml"`, `"cn_dicts/*.dict.yaml"`) |
| `assets` | `string[]` | `[]` | 複製到 `STAGING_DIR` 的相對路徑通配符列表 (如 `"opencc/*"`, `"lua/**"`, `"*.gram"`, `"custom_phrase.txt"`) |
| `exclude` | `string[]` | `[]` | 排除通配符列表, 優先級高於 `source` 與 `assets` |

> [!IMPORTANT]
> - 默認規則刻意排除 `*.custom.yaml`, 以防第三方方案倉庫中的示例補丁覆蓋用家的個人補丁. 因此以 `*.custom.yaml` 爲主的個人配置倉庫 (如 `lotem/my-rime`) **必須**在 `recipe.toml` 中顯式聲明 `[install] source = ["*.custom.yaml"]`.
> - 同爲 `.txt` 文本格式, `essay.txt` (八股文詞彙表) 屬於**編譯期資產**, 默認進入 `SOURCE_DIR`; 而 `custom_phrase.txt` 等自定義短語詞典屬於**運行時資產** (`stabledb`), 須顯式列入 `install.assets` 以安裝到 `STAGING_DIR`, 確保離線四場地部署與就地部署均可正常讀取.

### 3. `[params.<參數名>]` 參數聲明

用於聲明參數化配方接受的參數. 傳入未聲明的未知參數時會報錯防呆.

| 欄位 | 類型 | 默認值 | 說明 |
| --- | --- | --- | --- |
| `required` | `bool` | `false` | 是否爲必填參數. 若爲 `true` 且未提供 `default`, 命令行未傳入時在非交互模式報錯, 在 `rime install --select` 交互模式引導填寫 |
| `default` | `string` | 無 | 未顯式傳入時使用的默認值 |
| `values` | `string[]` | `[]` | 可選值白名單. 非空時嚴格校驗傳入值必須在列表中 |
| `description` | `string` | 無 | 參數說明 (用於 `rime list -l`, 報錯提示與交互填參引導) |

### 4. `[[steps]]` 有序處方步驟

處方步驟按聲明順序執行, 與 `rime` 原子子命令一一對應. 支持五種寫法:

1. **簡寫配方引用** (字符串, 僅可用於行內 `steps = [...]` 數組):
   ```toml
   steps = ["prelude", "luna-pinyin", ":preset"]
   ```
2. **帶參數的配方調用** (對應 `rime install <recipe> k=v ...`):
   ```toml
   [[steps]]
   recipe = ":octagram"
   params = { schema = "combo_pinyin", variant = "hant" }
   ```
   (`params` 可省略, 默認爲空表.)
3. **加入輸入方案列表** (對應 `rime add`, 寫入 `default.custom.yaml` 的 `patch/schema_list` 並自動去重):
   ```toml
   [[steps]]
   add = ["luna_pinyin", "combo_pinyin"]
   ```
4. **配置補丁** (對應 `rime patch`, 通過 `librime` 寫入 `<config>.custom.yaml`):
   ```toml
   [[steps]]
   patch = { config = "default", key = "menu/page_size", value = "9" }
   ```
   - `config`: 目標配置名 (不含 `.yaml`, 如 `"default"`, `"luna_pinyin"`, `"luna_pinyin.schema"`).
   - `key`: 補丁節點路徑 (如 `"menu/page_size"`, `"switches/@0/reset"`, 或 `"__include"`).
   - `value`: 合法 YAML 片段字符串 (如 `"9"`, `"true"`, `"[a, b]"`, `"grammar:/{variant}"`).
   - **成套補丁頂層追加**: 當 `key = "__include"` 時, 一律以頂層 `__patch:` 列表 (`- "patch/+": { __include: "<引用>" }`) 追加, 不改動用家自己的 `patch:` 映射 (避免 `patch/__include` 改變用家既有 `/+` 追加條目的執行語義), 天然支持多配方疊加與冪等去重; 若文件遺留舊版 `patch/__include`, 亦會一併無損遷移.
5. **選擇當前輸入方案** (對應 `rime select`, 寫入目標目錄 `user.yaml` 的 `var/previously_selected_schema`):
   ```toml
   [[steps]]
   select = "combo_pinyin"
   ```

### 5. `recipe.toml` 完整示例

#### 示例甲: 輸入方案倉庫 (`recipe.toml`)
```toml
[recipe]
id = "combo-jyutping"
name = "宮保粵拼"
dependencies = ["prelude", "jyutping"]
```

#### 示例乙: 倉庫參數化子配方 (`customize.recipe.toml`)
```toml
[recipe]
id = "customize"
name = "繪文字候選補丁"
description = "爲輸入方案啓用 OpenCC 繪文字候選提示"

[install]
source = ["emoji_suggestion.yaml"]
assets = ["opencc/*"]

[params]
schema = { default = "luna_pinyin", description = "目標輸入方案標識" }

[[steps]]
patch = { config = "{schema}", key = "__include", value = "emoji_suggestion:/patch" }
```

#### 示例丙: 個人配置倉庫 (`recipe.toml`, 帶擴充名錄與補丁放行)
```toml
[recipe]
name = "個人 Rime 配置"
catalogs = ["./catalog.toml"]
dependencies = [
  ":preset",
  "combo-pinyin",
  "combo-jyutping",
]

[install]
# 默認規則不安裝配置補丁, 須顯明列出
source = ["*.custom.yaml"]
# 自定義短語屬運行時資產, 須複製到 STAGING_DIR
assets = ["custom_phrase.txt"]

[[steps]]
recipe = ":octagram"
params = { schema = "combo_pinyin", variant = "hant" }

[[steps]]
recipe = "emoji:customize"
params = { schema = "combo_pinyin" }

[[steps]]
patch = { config = "combo_pinyin", key = "menu/page_size", value = "3" }

[[steps]]
select = "combo_pinyin"
```

---

## 二, 配方名錄 (`catalog.toml`)

配方名錄用於集中登記配方條目, 元配方集合 (`:preset`, `:extra`, `:all` 等) 與資產索引 (`provides`). 頂層允許可選的 `includes` 與 `[recipes]` 映射 (嚴格禁止寫入 `[profile.*]`):

- `includes` (`string[]`, 默認 `[]`): 可選的子名錄引入列表 (如 `includes = ["./community/chinese.toml", "./community/shape.toml"]`), 載入時相對當前名錄文件所在目錄遞歸合併並自動去重防循環; 當前名錄自身的 `[recipes]` 條目覆蓋 `includes` 中的同名條目. 適合將大型社區名錄按專題拆分成多個文件, 對外只暴露單一入口名錄.

### 1. `[recipes.<id>]` 條目欄位

每個 `<id>` 即爲名錄簡寫 (如 `[recipes.luna-pinyin]` 對應 `luna-pinyin` 或 `:luna-pinyin`), 保留定義順序用於 `rime list` 展示:

| 欄位 | 類型 | 默認值 | 說明 |
| --- | --- | --- | --- |
| `name` | `string` | 無 | 配方中文/顯示名稱 |
| `description` | `string` | 無 | 配方用途說明 |
| `source` | `string` | 無 | 配方倉庫 [配方名片] (如 `"rime/rime-luna-pinyin"`, `"lotem/rime-octagram-data@hant"`). 留空表示純元配方集合 (如 `:preset`, `:octagram`) |
| `catalogs` | `string[]` | `[]` | 該配方條目的詞法作用域名錄 |
| `dependencies` | `(string \| object)[]` | `[]` | 傳遞依賴列表 (語法同 `recipe.toml`) |
| `provides` | `string[]` | `[]` | 該配方倉庫提供的資產清單, 供靜態依賴分析自動解析未知配方包的依賴 |
| `install` | `table` | 無 | 可選的自定義安裝規則 (`source`, `assets`, `exclude`) |
| `params` | `table` | `{}` | 可選的參數聲明 (`[recipes.<id>.params]`) |
| `steps` | `Step[]` | `[]` | 可選的有序處方步驟 (`[[recipes.<id>.steps]]`) |

### 2. `provides` 資產標識規範

`provides` 中的每個字符串採用 `<類型>:<名稱>` 格式 (預設詞彙表除外):

| 前綴/格式 | 對應文件 | 示例 |
| --- | --- | --- |
| `schema:<id>` | `<id>.schema.yaml` (按文件名登記, 與 `librime` 查找規則一致) | `"schema:luna_pinyin"` |
| `dict:<name>` | `<name>.dict.yaml` (按文件名登記) | `"dict:luna_pinyin"` |
| `config:<name>` | `<name>.yaml` (普通配置/片段文件) | `"config:default"`, `"config:grammar"` |
| `essay` | `essay.txt` (八股文預設詞彙表) | `"essay"` |
| `opencc:<file>` | `opencc/<file>.json` (僅索引 `.json` 入口配置, 不含附屬 `.txt` 詞表) | `"opencc:emoji.json"` |
| `gram:<name>` | `<name>.gram` (語言模型數據文件) | `"gram:zh-hant-t-essay-bgw"` |

### 3. 名錄加載, 合併與優先級

生效名錄按以下順序層層疊加 (後加載的同名條目覆蓋先加載的):
1. `rime-cli` 內置默認名錄快照 ([default_catalog.toml](../crates/rime-plum/src/default_catalog.toml))
2. 本機 `<RIME_WORKSPACE>/config.toml` 中的 `catalogs`
3. 命令行顯式傳入的 `--catalog <路徑或倉庫>` (可多次指定)
4. 當前正在展開的配方自身聲明的 `catalogs` (僅限詞法作用域內生效)

合併規則:
- 若新名錄覆蓋了同名條目, 且新條目未顯式填寫 `provides` 並指向相同的 `source`, 則自動保留舊條目的 `provides` 以免丟失資產索引.
- 對於同倉庫多分支條目 (如 `lotem/rime-octagram-data` 的默認分支, `@hant` 與 `@hans`), 靜態依賴索引直接信任名錄中各條目聲明的 `provides`.

### 4. 名錄維護命令

可使用內置子命令無損維護 `catalog.toml` (基於 `toml_edit`, 保留手寫註釋與條目順序):
```bash
# 刷新既有 catalog.toml 中各條目的 provides 資產索引
rime catalog sync ./catalog.toml
rime catalog sync ./catalog.toml --no-download --dry-run
rime catalog sync ./catalog.toml --check

# 自動掃描倉庫並新增一條 [recipes.<id>] 條目 (推導名稱, 依賴與 provides)
rime catalog add -o ./catalog.toml lotem/rime-combo-jyutping
```

### 5. `catalog.toml` 示例

```toml
[recipes.preset]
name = "預設基礎配方集"
dependencies = ["prelude", "essay", "luna-pinyin", "bopomofo", "cangjie", "quick", "stroke"]

[recipes.combo-jyutping]
name = "宮保粵拼"
source = "lotem/rime-combo-jyutping"
dependencies = ["prelude", "jyutping"]
provides = ["schema:combo_jyutping"]

[recipes.octagram]
name = "八股文語言模型"
description = "爲輸入方案掛載八股文語法模型 (支持 hant / hans)"
dependencies = ["octagram-config", "octagram-{variant}"]

[recipes.octagram.params]
schema = { required = true, description = "目標輸入方案標識" }
variant = { default = "hant", values = ["hant", "hans"], description = "字形變體" }

[[recipes.octagram.steps]]
patch = { config = "{schema}", key = "__include", value = "grammar:/{variant}" }
```

---

## 三, 本機工作區配置 (`<RIME_WORKSPACE>/config.toml`)

保存僅與本機環境相關的路徑, 前端偏好與默認附加名錄. 默認位於 `~/.rime/config.toml` (隨 `--workspace` 或 `RIME_WORKSPACE` 變化).

### 1. 頂層欄位

| 欄位 | 類型 | 默認值 | 說明 |
| --- | --- | --- | --- |
| `catalogs` | `string[]` | `[]` | 本機默認附加的配方名錄列表 (支持本地 `.toml`/目錄路徑, 遠端倉庫名片如 `"rime/plum"`, 以及倉庫內命名名錄 `<倉庫>:<相對路徑.toml>` 如 `"rime/plum:community.toml"`, 須顯式帶 `.toml` 後綴以區別於倉庫子配方) |
| `profile` | `map<string, Profile>` | `{}` | 命名場地配置檔集合 (`[profile.<name>]`). 未傳 `--profile` 時自動套用 `[profile.default]` (若存在) |

### 2. `[profile.<name>]` 場地配置檔欄位

全部欄位均爲可選, 路徑支持 `~` 家目錄展開:

| 欄位 | 類型 | 對應命令行/環境變量 | 說明 |
| --- | --- | --- | --- |
| `workspace` | `path` | `--workspace` / `RIME_WORKSPACE` | 工作區根目錄 (若未單獨指定下述場地, 自動派生 `pkg/`, `src/`, `stage/`) |
| `download_dir` | `path` | `--download-dir` / `DOWNLOAD_DIR` | Git 配方倉庫本地緩存目錄 (默認 `<workspace>/pkg`) |
| `source_dir` | `path` | `--source-dir` / `SOURCE_DIR` | 編譯期源文件目錄 (默認 `<workspace>/src`) |
| `staging_dir` | `path` | `--staging-dir` / `STAGING_DIR` | 運行時資產與構建整備目錄 (默認 `<workspace>/stage`) |
| `target_dir` | `path` | `--target-dir` / `TARGET_DIR` | 最終部署目標目錄 (默認 `<workspace>/target`) |
| `frontend` | `string` | `--frontend` / `RIME_FRONTEND` | 目標前端名稱, 開啓 [就地部署] 模式 |

### 3. `frontend` 可選值與就地部署聯動

| 值 (不區分大小寫) | 別名 | 對應前端 |
| --- | --- | --- |
| `auto` | -- | 按當前操作系統自動探測本機前端 |
| `squirrel` | `rime/squirrel` | macOS 鼠須管 (Squirrel) |
| `weasel` | `rime/weasel` | Windows 小狼毫 (Weasel) |
| `ibus-rime` | `rime/ibus-rime` | Linux IBus Rime |
| `fcitx-rime` | `fcitx/fcitx-rime` | Linux Fcitx4 Rime |
| `fcitx5-rime` | `fcitx5/fcitx5-rime` | Linux Fcitx5 Rime |
| `emacs-rime` | -- | Emacs Rime |

當設置了 `frontend` 時 (且未顯式指定 `source_dir` / `staging_dir` / `target_dir`), 三者均自動聯動指向該前端的用戶數據目錄 (即 [就地部署] 模式), `download_dir` 仍保留在 `<workspace>/pkg`; 同時自動探測該前端的 `shared_data_dir` 作爲後備源碼目錄.

### 4. 配置覆蓋優先級

由高到低依次爲:
1. 命令行顯式參數 (`--workspace`, `--download-dir`, `--source-dir`, `--staging-dir`, `--target-dir`, `--frontend`, `--catalog`)
2. 環境變量 (`RIME_WORKSPACE`, `DOWNLOAD_DIR`, `SOURCE_DIR`, `STAGING_DIR`, `TARGET_DIR`, `SHARED_DATA_DIR`, `RIME_FRONTEND`)
3. `config.toml` 中通過 `--profile <name>` 選中的 `[profile.<name>]` (未指定時回退 `[profile.default]`)
4. 內置默認工作區 (`~/.rime` 及其下 `pkg/`, `src/`, `stage/`, `target/`)

### 5. `config.toml` 示例

```toml
# 附加遠端官方名錄, 社區名錄與個人擴充名錄
catalogs = [
  "rime/plum",
  "rime/plum:community.toml",
  "lotem/my-rime",
]

# 默認本機就地部署到自動探測的桌面前端
[profile.default]
frontend = "auto"

# 離線四場地獨立構建環境 (用於 CI 或在線測試)
[profile.offline]
workspace = "~/.rime-offline"

# 指定特定前端與自定義路徑
[profile.emacs]
frontend = "emacs-rime"
target_dir = "~/.config/emacs/rime"
```

---

## 四, 安裝指紋表 (`<RIME_WORKSPACE>/installed.toml`)

此文件由 `rime install` 自動創建與維護, 通常無需手工編輯.

### 結構與作用

```toml
[files]
"/Users/alice/Library/Rime/default.yaml" = "e3b0c44298fc1c149afbf4c8996fb924..."
"/Users/alice/Library/Rime/luna_pinyin.schema.yaml" = "8a1f..."
```

- `[files]` 映射記錄每個由 `rime-cli` 安裝落盤的目標文件 (規範化路徑) 及其當時內容的 SHA-256 十六進制摘要.
- 下次執行 `rime install` 準備覆寫某個已存在的目標文件時:
  - 若目標文件不在指紋表中 (用家原有或外部工具放入的未受管文件), 或當前內容的 SHA-256 與指紋表不一致 (用家手工修改過): **默認跳過並給出警告**, 防止靜默覆蓋個人改動.
  - 傳入 `rime install --force` (`-f`) 可顯式強制覆寫並刷新指紋記錄.
