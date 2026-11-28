use std::path::{Path, PathBuf};

pub mod deploy;
pub mod download;
pub mod frontend;
pub mod get_rime;
pub mod install;
pub mod manifest;
pub mod package;
pub mod prescription;
pub mod recipe;
pub mod rime_levers;
pub mod ui;

pub use deploy::部署輸入法固件;
pub use download::{下載參數, 下載配方包, 檢出倉庫分支};
pub use frontend::{前端信息, 前端選擇, 前端類型, 探測全部前端, 解析前端};
pub use install::{安裝統計, 安裝配方, 從目錄安裝配方, 按規則安裝配方};
pub use manifest::{
    場地配置檔, 安裝規則, 工作區配置, 是本地路徑引用, 處方步驟, 補丁定義, 解析參數賦值,
    解析安裝參數, 配方依賴, 配方名錄, 配方引用, 配方說明, 配方調用, 顯式場地標記,
};
pub use package::配方包;
pub use prescription::{
    執行配方計劃, 安裝源, 展開處方計劃, 按名錄執行配方計劃, 處方執行結果, 處方執行選項, 計劃動作,
    載入工作區名錄,
};
pub use recipe::配方名片;
pub use rime_levers::{
    加入輸入方案列表, 測試輸入法固件, 製備輸入法固件, 設置引擎構建與整備參數, 選擇輸入方案,
    配置補丁,
};
pub use ui::{
    交互選擇配方, 名錄候選項, 整理名錄條目, 文本選擇配方, 格式化名錄列表, 解析編號選擇, 配方分類,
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

/// 四場地工作區配置 (下載緩存, 編譯源碼, 運行時整備, 部署目標)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 工作場地 {
    pub 工作區: PathBuf,
    pub 下載場地: PathBuf,
    pub 源碼場地: PathBuf,
    pub 整備場地: PathBuf,
    pub 目標場地: Option<PathBuf>,
    pub 前端: Option<String>,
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
        }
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
}
