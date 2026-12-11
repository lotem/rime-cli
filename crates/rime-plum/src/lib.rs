//! # rime-plum -- 新一代 Rime \[東風破\] 配方管理與離線構建部署庫
//!
//! 本庫遵循 R²ime 中文編程範式, 供命令行工具 (`rime-cli`) 與圖形化 Rime 配置程序共用.
//!
//! ## 核心模塊
//!
//! - [`manifest`]: 配方文件 (`recipe.toml`), 配方名錄 (`catalog.toml`), 本機工作區配置 (`config.toml`) 與命令行參數解析.
//! - [`catalog`]: 名錄分組視圖, 關鍵字過濾與元配方成員展開 (保留 TOML 原序).
//! - [`prescription`]: 依賴圖展開, 詞法作用域名錄, 循環檢測, 白跑預覽與進程內執行.
//! - [`download`] / [`package`] / [`recipe`]: 配方名片解析, 防呆式 Git 倉庫同步與可插拔進度回調.
//! - [`install`] / [`deploy`] / [`frontend`]: 四場地文件分流安裝 (`pkg` -> `src` + `stage` -> `target`) 與跨平台前端探測.
//! - `rime_levers` (`librime` 特性, 默認開啓): 調用 C++ `librime` 生成補丁, 離線編譯二進制詞典與會話驗證;
//!   關閉默認特性 (`default-features = false`) 時可零 C++ 依賴編譯其餘純 Rust 模塊.

use std::path::{Path, PathBuf};

/// 配方包 YAML 靜態依賴分析與名錄資產反向索引
pub mod analyze;
/// 名錄分組視圖與過濾排序
pub mod catalog;
/// 整備區產物同步部署
pub mod deploy;
/// Git 配方倉庫安全下載與進度回調
pub mod download;
/// 跨平台本地 Rime 前端自動探測
pub mod frontend;
/// 源碼與運行時資產分流安裝
pub mod install;
/// 配方說明, 配方名錄與工作區配置解析
pub mod manifest;
/// 配方包倉庫分組與路徑映射
pub mod package;
/// 依賴圖展開, 詞法作用域與處方執行
pub mod prescription;
/// 配方名片 (`方家/名字[@版本]`) 解析
pub mod recipe;
/// `librime` 引擎補丁, 編譯與測試綁定 (受 `librime` 特性控制)
#[cfg(feature = "librime")]
pub mod rime_levers;

pub use analyze::{
    依賴分析報告, 依賴確認回調, 依賴確認決定, 依賴解析狀態, 分析目錄依賴, 名錄資產索引, 外部依賴項,
    待確認依賴請求, 按已提供資產分析目錄依賴, 按緩存與已提供資產分析目錄依賴, 掃描目錄資產,
    格式化未決依賴摘要, 目錄掃描結果, 資產標識,
};
pub use catalog::{
    同步名錄選項, 同步配方名錄, 名錄候選項, 名錄同步結果, 向名錄收錄配方, 收錄配方結果,
    整理名錄條目, 配方分類,
};
pub use deploy::部署輸入法固件;
pub use download::{
    下載參數, 下載進度, 下載進度回調, 下載配方包, 下載階段, 檢出倉庫分支
};
pub use frontend::{
    前端信息, 前端選擇, 前端類型, 探測全部前端, 解析前端, 觸發前端重新部署
};
pub use install::{
    安裝指紋表, 安裝統計, 安裝配方, 寫入保護, 從目錄安全安裝配方, 從目錄安裝配方,
    按規則安全安裝配方, 按規則安裝配方,
};
pub use manifest::{
    創建配方模板, 場地配置檔, 安裝規則, 工作區配置, 按名錄創建配方模板, 按名錄與緩存創建配方模板,
    新建配方結果, 是本地路徑引用, 處方步驟, 補丁定義, 解析參數賦值, 解析安裝參數, 配方依賴,
    配方名錄, 配方引用, 配方模板類型, 配方說明, 配方調用, 顯式場地標記,
};
pub use package::配方包;
pub use prescription::{
    執行配方計劃, 安裝源, 展開處方計劃, 按名錄執行配方計劃, 處方執行結果, 處方執行選項, 計劃動作,
    載入工作區名錄,
};
pub use recipe::配方名片;
#[cfg(feature = "librime")]
pub use rime_levers::{
    加入輸入方案列表, 在目標目錄選擇輸入方案, 測試輸入法固件, 製備輸入法固件,
    設置引擎共享與構建參數, 設置引擎構建與整備參數, 選擇輸入方案, 配置補丁,
};

pub(crate) fn 用戶家目錄() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("HOME").filter(|v| !v.is_empty()))
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
            .map(PathBuf::from)
    }
}

/// 展開路徑開頭的 `~` 爲當前用戶家目錄
pub fn 展開家目錄(路徑: &Path) -> PathBuf {
    let Some(文本) = 路徑.to_str() else {
        return 路徑.to_path_buf();
    };
    let 剩餘 = if 文本 == "~" {
        ""
    } else if let Some(rest) = 文本.strip_prefix("~/").or_else(|| 文本.strip_prefix("~\\")) {
        rest
    } else {
        return 路徑.to_path_buf();
    };
    match 用戶家目錄() {
        Some(home) if 剩餘.is_empty() => home,
        Some(home) => home.join(剩餘),
        None => 路徑.to_path_buf(),
    }
}

/// 全局默認工作區 (`~/.rime`; 若環境中無家目錄變量則回退至 `.rime`)
pub fn 默認工作區() -> PathBuf {
    用戶家目錄()
        .map(|home| home.join(".rime"))
        .unwrap_or_else(|| PathBuf::from(".rime"))
}

/// 四場地工作區配置 (下載緩存, 編譯源碼, 運行時整備, 部署目標, 及可選前端共享數據目錄)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 工作場地 {
    pub 工作區: PathBuf,
    pub 下載場地: PathBuf,
    pub 源碼場地: PathBuf,
    pub 整備場地: PathBuf,
    pub 目標場地: Option<PathBuf>,
    pub 前端: Option<String>,
    /// 後備共享數據目錄 (`RimeTraits.shared_data_dir`, 未設時默認等同 `源碼場地`)
    pub 共享場地: Option<PathBuf>,
}

impl 工作場地 {
    /// 以指定工作區爲根, 建立標準四場地佈局 (`<workspace>/{pkg,src,stage,target}`)
    pub fn 從工作區(工作區: PathBuf) -> Self {
        Self {
            下載場地: 工作區.join("pkg"),
            源碼場地: 工作區.join("src"),
            整備場地: 工作區.join("stage"),
            工作區,
            目標場地: None,
            前端: None,
            共享場地: None,
        }
    }

    /// 返回生效的 `shared_data_dir` (顯式指定或前端共享目錄, 否則回退至 `源碼場地`)
    pub fn 有效共享場地(&self) -> &Path {
        self.共享場地
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(&self.源碼場地)
    }

    /// 判斷當前是否處於就地部署佈局 (`整備場地` 與 `目標場地` 指向同一目錄)
    pub fn 是就地部署(&self, 目標場地: &Path) -> bool {
        let 整備規範 =
            std::fs::canonicalize(&self.整備場地).unwrap_or_else(|_| self.整備場地.clone());
        let 目標規範 = std::fs::canonicalize(目標場地).unwrap_or_else(|_| 目標場地.to_path_buf());
        整備規範 == 目標規範
    }

    /// 按優先級解析最終部署目標: 顯式 TARGET_DIR > RIME_FRONTEND > `<RIME_WORKSPACE>/target`
    pub fn 解析部署目標(&self) -> anyhow::Result<(PathBuf, Option<前端類型>)> {
        let 顯式目標 = self.目標場地.as_ref().filter(|p| !p.as_os_str().is_empty());
        let 前端文本 = self
            .前端
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Some(目標) = 顯式目標 {
            if let Some(前端名) = 前端文本 {
                log::debug!(
                    "已顯式指定 TARGET_DIR ({}), 忽略 --frontend ({})",
                    目標.display(),
                    前端名
                );
            }
            return Ok((目標.clone(), None));
        }

        if let Some(前端名) = 前端文本 {
            let 選擇: 前端選擇 = 前端名.parse()?;
            let 信息 = frontend::解析前端(選擇)?;
            return Ok((信息.用戶目錄, Some(信息.類型)));
        }

        Ok((self.工作區.join("target"), None))
    }

    /// 當未顯式指定 `TARGET_DIR` 且啓用了 `--frontend` / `RIME_FRONTEND` 時,
    /// 將未顯式指定的 `SOURCE_DIR` 與 `STAGING_DIR` 一併聯動至前端用戶目錄 (`DOWNLOAD_DIR` 仍留在工作區 `pkg/`),
    /// 同時填充前端自帶的 `SHARED_DATA_DIR` 作爲後備源碼目錄.
    /// 若已顯式指定 `TARGET_DIR` 或未啓用前端, 則原樣保持四場地隔離佈局.
    pub fn 套用前端場地(
        &self,
        源碼已顯式: bool,
        整備已顯式: bool,
    ) -> anyhow::Result<(Self, Option<前端類型>)> {
        let 顯式目標 = self.目標場地.as_ref().filter(|p| !p.as_os_str().is_empty());
        let 前端文本 = self
            .前端
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if 顯式目標.is_some() || 前端文本.is_none() {
            return Ok((self.clone(), None));
        }

        let 選擇: 前端選擇 = 前端文本.expect("已確認非空").parse()?;
        let 信息 = frontend::解析前端(選擇)?;
        let mut 結果 = self.clone();
        if !源碼已顯式 {
            結果.源碼場地 = 信息.用戶目錄.clone();
        }
        if !整備已顯式 {
            結果.整備場地 = 信息.用戶目錄.clone();
        }
        if 結果
            .共享場地
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .is_none()
        {
            結果.共享場地 = 信息.共享目錄;
        }
        Ok((結果, Some(信息.類型)))
    }
}

impl Default for 工作場地 {
    fn default() -> Self {
        Self::從工作區(默認工作區())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};

    fn 測試場地(目標場地: Option<PathBuf>, 前端: Option<&str>) -> 工作場地 {
        let mut 場地 = 工作場地::從工作區(PathBuf::from("/tmp/rime-ws"));
        場地.目標場地 = 目標場地;
        場地.前端 = 前端.map(str::to_string);
        場地
    }

    #[test]
    fn 測試全局默認工作區與場地派生() {
        let 默認 = 工作場地::default();
        let 根 = 默認工作區();
        assert_eq!(默認.工作區, 根);
        assert_eq!(默認.下載場地, 根.join("pkg"));
        assert_eq!(默認.源碼場地, 根.join("src"));
        assert_eq!(默認.整備場地, 根.join("stage"));
        let (目標, 前端) = assert_ok!(默認.解析部署目標());
        assert_eq!(目標, 根.join("target"));
        assert_eq!(前端, None);
    }

    #[test]
    fn 測試目標場地優先級與空值回退() {
        // 1. 未指定目標與前端時回退至 `<工作區>/target`
        let (目錄, 前端) = assert_ok!(測試場地(None, None).解析部署目標());
        assert_eq!(目錄, PathBuf::from("/tmp/rime-ws/target"));
        assert_eq!(前端, None);

        // 2. 空字符串視同未設置
        let (目錄, 前端) =
            assert_ok!(測試場地(Some(PathBuf::from("")), Some("   ")).解析部署目標());
        assert_eq!(目錄, PathBuf::from("/tmp/rime-ws/target"));
        assert_eq!(前端, None);

        // 3. 顯式 TARGET_DIR 優先級高於 --frontend
        let (目錄, 前端) =
            assert_ok!(
                測試場地(Some(PathBuf::from("/custom/rime")), Some("squirrel")).解析部署目標()
            );
        assert_eq!(目錄, PathBuf::from("/custom/rime"));
        assert_eq!(前端, None);

        // 4. 非法前端名稱應報錯
        assert_err!(測試場地(None, Some("nonexistent-ime")).解析部署目標());
    }

    #[test]
    fn 測試前端聯動源碼與整備場地及顯式覆蓋優先級() {
        // 1. 僅指定前端 (squirrel): SOURCE_DIR 與 STAGING_DIR 均聯動至前端用戶目錄, DOWNLOAD_DIR 留在 pkg/
        let 基礎 = 測試場地(None, Some("squirrel"));
        let (聯動後, 前端) = assert_ok!(基礎.套用前端場地(false, false));
        assert_eq!(前端, Some(前端類型::鼠須管));
        let (預期前端目錄, _) = assert_ok!(基礎.解析部署目標());
        assert_eq!(聯動後.下載場地, PathBuf::from("/tmp/rime-ws/pkg"));
        assert_eq!(聯動後.源碼場地, 預期前端目錄);
        assert_eq!(聯動後.整備場地, 預期前端目錄);

        // 2. 顯式指定 SOURCE_DIR 或 STAGING_DIR 時不被前端聯動覆蓋
        let mut 帶顯式 = 基礎.clone();
        帶顯式.源碼場地 = PathBuf::from("/custom/src");
        let (部分聯動, _) = assert_ok!(帶顯式.套用前端場地(true, false));
        assert_eq!(部分聯動.源碼場地, PathBuf::from("/custom/src"));
        assert_eq!(部分聯動.整備場地, 預期前端目錄);

        // 3. 顯式指定 TARGET_DIR 時忽略 --frontend, 維持四場地隔離
        let 顯式目標 = 測試場地(Some(PathBuf::from("/custom/target")), Some("squirrel"));
        let (隔離後, 隔離前端) = assert_ok!(顯式目標.套用前端場地(false, false));
        assert_eq!(隔離前端, None);
        assert_eq!(隔離後.源碼場地, PathBuf::from("/tmp/rime-ws/src"));
        assert_eq!(隔離後.整備場地, PathBuf::from("/tmp/rime-ws/stage"));
    }
}
