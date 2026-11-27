use std::path::PathBuf;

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

pub use deploy::部署輸入法固件;
pub use download::{下載參數, 下載配方包, 檢出倉庫分支};
pub use frontend::{前端信息, 前端選擇, 前端類型, 探測全部前端, 解析前端};
pub use install::{按規則安裝配方, 安裝統計, 安裝配方};
pub use manifest::{
    場地配置檔, 安裝規則, 用家處方, 補丁定義, 處方步驟, 配方引用, 配方目錄, 配方說明, 配方調用,
    顯式場地標記,
};
pub use package::配方包;
pub use prescription::{展開處方計劃, 執行處方, 計劃動作, 處方執行結果, 處方執行選項, 載入處方目錄};
pub use recipe::配方名片;
pub use rime_levers::{
    加入輸入方案列表, 測試輸入法固件, 製備輸入法固件, 設置引擎構建與整備參數, 選擇輸入方案,
    配置補丁,
};

/// 四場地工作區配置 (下載緩存, 編譯源碼, 運行時整備, 部署目標)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 工作場地 {
    pub 下載場地: PathBuf,
    pub 源碼場地: PathBuf,
    pub 整備場地: PathBuf,
    pub 目標場地: Option<PathBuf>,
    pub 前端: Option<String>,
}

impl Default for 工作場地 {
    fn default() -> Self {
        Self {
            下載場地: PathBuf::from("pkg"),
            源碼場地: PathBuf::from("src"),
            整備場地: PathBuf::from("stage"),
            目標場地: None,
            前端: None,
        }
    }
}

impl 工作場地 {
    /// 按優先級解析最終部署目標: 顯式 TARGET_DIR > RIME_FRONTEND > 默認 target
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

        Ok((PathBuf::from("target"), None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};

    fn 測試場地(目標場地: Option<PathBuf>, 前端: Option<&str>) -> 工作場地 {
        工作場地 {
            目標場地,
            前端: 前端.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn 測試目標場地優先級與空值回退() {
        // 1. 未指定目標與前端時回退至默認 target
        let (目錄, 前端) = assert_ok!(測試場地(None, None).解析部署目標());
        assert_eq!(目錄, PathBuf::from("target"));
        assert_eq!(前端, None);

        // 2. 空字符串視同未設置
        let (目錄, 前端) =
            assert_ok!(測試場地(Some(PathBuf::from("")), Some("   ")).解析部署目標());
        assert_eq!(目錄, PathBuf::from("target"));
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
