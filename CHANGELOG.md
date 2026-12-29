## [0.5.0] - 2026-12-29

### 🚀 Features

- *(ci)* 支援 aarch64 Linux 預編譯版本

### ⚙️ Miscellaneous Tasks

- Windows 只打包 zip 廢除 7z, 統一各平臺打包步驟
- 修復設計文檔中的時序圖代碼錯誤

## [0.4.0] - 2026-12-17

### 🚀 Features

- 支持安裝文件使用 reflink-copy 寫時複製 #11
- 支持 rime get 引擎庫, 默認更新自身目錄, 顯式 --frontend 更新前端

### 🐛 Bug Fixes

- Windows schannel 撤銷檢查失敗與錯誤文本亂碼
- rime new 配方模板中的步驟寫作表數組

### 🚜 Refactor

- get_rime 復用 curl+serde_json 取代 reqwest+tokio

### 💼 Other

- 二進制程序瘦身
- MSVC 延遲加載 rime.dll

## [0.3.0] - 2026-12-14

### 🚀 Features

- 支持引用社區配方名錄 形如 rime/plum:community.toml
- 新增全局參數 --catalog 臨時附加配方名錄
- 新增配方名錄 (catalog.toml) 頂層可選欄位 includes

### ⚙️ Miscellaneous Tasks

- *(cliff)* 提交記錄匹配關鍵詞 支持 解決

## [0.2.2] - 2026-12-13

### 🐛 Bug Fixes

- 配方名錄初始文件註釋應居首行
- 引用外部成套補丁一律追加頂層 __patch 引用

### 📚 Documentation

- 詳解 TOML 文件格式與選項

### ⚙️ Miscellaneous Tasks

- 版本發佈時張貼修改記錄
- 一鍵升級版本

## [0.2.1] - 2026-12-12

### 🚀 Features

- 新增 外部補丁引用支持漸進升級爲頂層 __patch 列表以兼顧可讀性與組合力

### 🐛 Bug Fixes

- 修復 :octagram 補丁改用 patch/__include 避免多嵌一層 grammar

### ⚙️ Miscellaneous Tasks

- Git-cliff 配置, 匹配中文關鍵字

## [0.2.0] - 2026-12-11

### ⚙️ Miscellaneous Tasks

- Add git-cliff config

### 💼 Other

- 名錄資產索引, YAML 靜態依賴分析

名錄配方項可選字段 provides
未知配方包自動分析安裝或詢問用家
rime new 按名錄創建配方模板
- --frontend 聯動源碼與整備場地至前端用戶目錄, deploy 同目錄退讓
- 就地部署增加已安裝文件指紋保護

--force 選項覆寫
- 放寬名錄配方項未知欄位校驗以保持 catalog.toml 向前兼容
- 探測前端共享數據目錄並作爲後備源碼目錄傳入 librime
- 就地部署模式下 rime deploy 自動喚起前端重新部署程序
- 依賴掃描自動跳過可選引用 (?) 與 *.custom 補丁引用
- 新增 rime catalog sync/add 子命令維護 catalog.toml
- 配置片段, 不將多變體語言模型與 opencc 條目誤判爲必選依賴
- 拆分 octagram 配置與數據模型配方, 支持多分支名錄掃描
- 嚴格以文件名登記 schema/dict 資產, debug 日誌提示內部名稱不一致

## [0.1.1] - 2026-11-29

### ⚙️ Miscellaneous Tasks

- *(release)* V0.1.1 :tada:

### 💼 Other

- 爲 Windows 發佈同時打包 zip 壓縮包並補充一鍵安裝指引
- 隔離 rime test 臨時用戶目錄並在 deploy 階段屏蔽 userdb 等運行時狀態

## [0.1.0] - 2026-11-28

### ⚙️ Miscellaneous Tasks

- 格式化代碼
-  chore: 消除警告
- 解放子命令參數
- 消除警報; 代碼庫地址以 .git 結尾
- Clippy
- Add commit-ci.yml, upload artifacts for Windows and macOS
- *(macOS)* Add rpath @executable_path
- Parametrise librime version and download
- Format Cargo.toml [ci skip]
- Update Cargo.lock
- 調用 cargo make 腳本
- 安裝 cargo-make
- Reformat code
- Clippy fix
- 規範打印日誌
- 規範標點符號
- Cargo fmt

### 💼 Other

- 先隨便寫點兒
- 配置補丁 rime patch
- 添加依賴 lotem/librime-sys
- 實現 rime patch 子命令
- 測試 配置補丁
- 添加說明文件
- 在並發測試中只調用一次 RimeApi::setup
- 製備輸入法固件
- 下載 librime 成品庫爲 cargo run 設置查找路徑
- 重構 rime_levers 測試, 分場地並發執行
- 加入輸入方案列表
- Cargo make build-release
- 子命令按字母排序
- 只在 Windows 或 Mac 平臺下載 librime
- 選擇輸入方案
- 下載配方包
- 下載及更新代碼庫
- 配方按代碼庫分組下載
- Cargo upgrade
- 爲git2 克隆添加進度條顯示
- Cargo fmt
- 安裝配方還沒做
- 下載參數 --host 倉庫域名 --proxy 代理服務器地址
- 默認倉庫域名：結合部網站
- 重構：代理設置使用傳參而不是環境變量；do_fetch也添加進度條顯示並簡化重複代碼
- 增加get命令用於更新前端rime引擎庫，已完成小狼毫對應功能 (#6)
- Crt-static for stable-x86_64-pc-windows-msvc and stable-i686-pc-windows-msvc
- Vendored-openssl and vendored-libgit2
- 添加 CI workflow (#7)
- *(Makefile.toml)* Upgrade librime 1.17.0
- *(Makefile.toml)* 爲 Linux 安裝 librime-dev
- 安裝配方, 部署輸入法固件, 重新規劃構建場地
- Update to librime-sys 0.5.0
- 安裝統計
- Libgit2 換 git2-curl 傳輸後端 解決 IPv6 超時
- 執行 R²ime 代碼格式規範
- 不可快進時 git 重置本地分支, 避免覆蓋本地工作區中的用家修改
- 更新配方倉庫的 git 子模塊
- 默認輸出作業結果, 支持靜默/詳細兩樣參數
- 自動檢測本地前端
