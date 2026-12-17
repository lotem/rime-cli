mod get_rime;
mod ui;

use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;
use structopt::StructOpt;

use rime_plum::{
    frontend, 下載參數, 加入輸入方案列表, 同步名錄選項, 同步配方名錄, 向名錄收錄配方,
    在目標目錄選擇輸入方案, 安裝源, 展開家目錄, 展開處方計劃, 工作區配置, 工作場地,
    按名錄執行配方計劃, 按名錄與緩存創建配方模板, 整理名錄條目, 測試輸入法固件, 處方執行選項,
    製備輸入法固件, 解析安裝參數, 計劃動作, 設置引擎共享與構建參數, 載入工作區名錄, 部署輸入法固件,
    配置補丁, 顯式場地標記, 默認工作區,
};
use ui::{交互選擇配方, 格式化名錄列表, 終端下載進度條, 終端依賴確認器};

#[derive(Debug, StructOpt)]
struct 場地參數 {
    /// 工作區根目錄 (默認 ~/.rime; 下設 pkg, src, stage, target 四個場地)
    #[structopt(
        long = "workspace",
        env = "RIME_WORKSPACE",
        value_name = "DIR",
        global = true
    )]
    工作區: Option<PathBuf>,
    /// 選用工作區配置 (<RIME_WORKSPACE>/config.toml) 中的場地配置檔 (`[profile.<NAME>]`)
    #[structopt(
        long = "profile",
        env = "RIME_PROFILE",
        value_name = "NAME",
        global = true
    )]
    配置檔: Option<String>,
    /// 配方包下載緩存目錄 (默認 <RIME_WORKSPACE>/pkg)
    #[structopt(
        long = "download-dir",
        env = "DOWNLOAD_DIR",
        value_name = "DIR",
        global = true
    )]
    下載場地: Option<PathBuf>,
    /// 編譯期源文件目錄 (默認 <RIME_WORKSPACE>/src)
    #[structopt(
        long = "source-dir",
        env = "SOURCE_DIR",
        value_name = "DIR",
        global = true
    )]
    源碼場地: Option<PathBuf>,
    /// 運行時產物整備目錄 (默認 <RIME_WORKSPACE>/stage)
    #[structopt(
        long = "staging-dir",
        env = "STAGING_DIR",
        value_name = "DIR",
        global = true
    )]
    整備場地: Option<PathBuf>,
    /// 部署目標目錄 (優先級高於 --frontend; 默認 <RIME_WORKSPACE>/target)
    #[structopt(
        long = "target-dir",
        env = "TARGET_DIR",
        value_name = "DIR",
        global = true
    )]
    目標場地: Option<PathBuf>,
    /// 目標輸入法前端 (可選: auto, squirrel, weasel, ibus-rime, fcitx-rime, fcitx5-rime, emacs-rime)
    #[structopt(
        long = "frontend",
        env = "RIME_FRONTEND",
        value_name = "NAME",
        global = true
    )]
    前端: Option<String>,
    /// 後備共享數據目錄 (對應 RimeTraits.shared_data_dir; 默認隨 --frontend 探測或等同 SOURCE_DIR)
    #[structopt(
        long = "shared-data-dir",
        env = "SHARED_DATA_DIR",
        value_name = "DIR",
        global = true
    )]
    共享場地: Option<PathBuf>,
}

impl 場地參數 {
    fn 顯式標記(&self) -> 顯式場地標記 {
        顯式場地標記 {
            工作區: self
                .工作區
                .as_ref()
                .is_some_and(|p| !p.as_os_str().is_empty()),
            下載場地: self
                .下載場地
                .as_ref()
                .is_some_and(|p| !p.as_os_str().is_empty()),
            源碼場地: self
                .源碼場地
                .as_ref()
                .is_some_and(|p| !p.as_os_str().is_empty()),
            整備場地: self
                .整備場地
                .as_ref()
                .is_some_and(|p| !p.as_os_str().is_empty()),
        }
    }
}

impl From<&場地參數> for 工作場地 {
    fn from(參數: &場地參數) -> Self {
        let 工作區 = 參數
            .工作區
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
            .map(展開家目錄)
            .unwrap_or_else(默認工作區);
        let mut 場地 = 工作場地::從工作區(工作區);
        if let Some(p) = 參數
            .下載場地
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
        {
            場地.下載場地 = 展開家目錄(p);
        }
        if let Some(p) = 參數
            .源碼場地
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
        {
            場地.源碼場地 = 展開家目錄(p);
        }
        if let Some(p) = 參數
            .整備場地
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
        {
            場地.整備場地 = 展開家目錄(p);
        }
        場地.目標場地 = 參數
            .目標場地
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
            .map(展開家目錄);
        場地.前端 = 參數.前端.clone();
        場地.共享場地 = 參數
            .共享場地
            .as_deref()
            .filter(|p| !p.as_os_str().is_empty())
            .map(展開家目錄);
        場地
    }
}

#[derive(Debug, StructOpt)]
struct 下載選項 {
    /// 倉庫域名
    #[structopt(short, long)]
    host: Option<String>,
    /// 代理服務器地址
    #[structopt(short, long)]
    proxy: Option<String>,
    /// token 令牌
    #[structopt(short, long)]
    token: Option<String>,
}

impl 下載選項 {
    fn 轉爲下載參數(&self, 靜默: bool) -> 下載參數 {
        let mut 參數 = 下載參數 {
            host: self.host.clone(),
            proxy: self.proxy.clone(),
            token: self.token.clone(),
            進度回調: None,
        };
        if !靜默 {
            參數 = 參數.附帶進度回調(Arc::new(終端下載進度條::new()));
        }
        參數
    }
}

#[derive(Debug, StructOpt)]
#[structopt(name = "rime", about = "Rime 配方管理器")]
struct 命令行參數 {
    #[structopt(flatten)]
    場地: 場地參數,
    /// 臨時附加配方名錄 (可多次指定; 支持本地 .toml/目錄, 遠端倉庫如 rime/plum 或 rime/plum:community.toml)
    #[structopt(
        short = "c",
        long = "catalog",
        value_name = "CATALOG",
        number_of_values = 1,
        global = true
    )]
    附加名錄: Vec<String>,
    /// 靜默模式, 僅輸出錯誤日誌
    #[structopt(short = "q", long = "quiet", global = true)]
    靜默: bool,
    /// 顯示詳細調試日誌 (可重複使用 -vv 啓用全量調試日誌)
    #[structopt(short = "v", long = "verbose", parse(from_occurrences), global = true)]
    詳細: u8,
    #[structopt(subcommand)]
    命令: 子命令,
}

#[derive(Debug, StructOpt)]
enum 名錄子命令 {
    /// 掃描名錄中各倉庫並無損刷新 catalog.toml 的 provides (保留手寫註釋與排版)
    Sync {
        /// 跳過下載, 僅掃描本地緩存倉庫
        #[structopt(long = "no-download")]
        不下載: bool,
        /// 僅預覽更新結果, 不寫回文件
        #[structopt(long = "dry-run")]
        白跑: bool,
        /// 僅檢查 catalog.toml 是否過時 (有變動時返回非零退出碼, 供 CI 使用)
        #[structopt(long = "check")]
        僅檢查: bool,
        /// 目標 catalog.toml 路徑 (默認當前目錄 catalog.toml)
        #[structopt(default_value = "catalog.toml")]
        path: PathBuf,
        #[structopt(flatten)]
        下載選項: 下載選項,
    },
    /// 向 catalog.toml 收錄新配方包 (自動掃描 provides, 推斷 dependencies 與方案名稱)
    Add {
        /// 要收錄的配方名片或本地目錄 (如 lotem/rime-combo-jyutping)
        source: String,
        /// 自定義名錄條目標識 (默認從倉庫名自動推導並去除 rime- 前綴)
        #[structopt(long = "id")]
        id: Option<String>,
        /// 自定義中文顯示名稱 (默認嘗試從首個 *.schema.yaml 讀取)
        #[structopt(long = "name")]
        name: Option<String>,
        /// 目標 catalog.toml 輸出路徑 (默認當前目錄 catalog.toml)
        #[structopt(short = "o", long = "output", default_value = "catalog.toml")]
        output: PathBuf,
        /// 跳過下載, 僅掃描本地緩存倉庫
        #[structopt(long = "no-download")]
        不下載: bool,
        /// 僅預覽新增條目, 不寫回文件
        #[structopt(long = "dry-run")]
        白跑: bool,
        #[structopt(flatten)]
        下載選項: 下載選項,
    },
}

#[derive(Debug, StructOpt)]
enum 子命令 {
    /// 加入輸入方案列表
    Add {
        /// 要向列表中追加的輸入方案
        schemata: Vec<String>,
    },
    /// 構建輸入法固件
    Build,
    /// 維護與同步配方名錄 (catalog.toml)
    Catalog {
        #[structopt(subcommand)]
        子命令: 名錄子命令,
    },
    /// 部署輸入法固件到目標位置
    Deploy,
    /// 下載配方包與其傳遞依賴 (無參數時自動讀取當前目錄 recipe.toml)
    Download {
        /// 打開交互式配方選單 (可選傳入關鍵字或 :preset 等元配方縮小候選範圍)
        #[structopt(short = "s", long = "select")]
        選單: bool,
        /// 非交互模式下若未知配方包存在無法自動確定的依賴, 忽略並繼續
        #[structopt(long = "ignore-unresolved")]
        忽略未決依賴: bool,
        /// 要下載的配方引用與參數 (如 :preset, :octagram schema=luna_pinyin variant=hans, ., .:name)
        recipes: Vec<String>,
        #[structopt(flatten)]
        下載選項: 下載選項,
    },
    /// 查詢當前工作區場地變量與已探測的本地前端
    Env {
        /// 僅查詢指定變量的值 (可選: RIME_WORKSPACE, DOWNLOAD_DIR, SOURCE_DIR, STAGING_DIR, TARGET_DIR, RIME_FRONTEND, DETECTED_FRONTENDS)
        vars: Vec<String>,
    },
    /// 更新引擎庫 (默認更新 rime 所在目錄; 顯式指定 --frontend 時更新對應前端)
    Get {
        /// 指定 librime 版本標籤 (留空則獲取最新正式版, 如 1.18.0)
        tag: Option<String>,
        #[structopt(flatten)]
        下載選項: 下載選項,
    },
    /// 安裝配方及其依賴並執行配方步驟 (無參數時自動讀取當前目錄 recipe.toml)
    Install {
        /// 跳過下載步驟, 直接從本地緩存倉庫安裝
        #[structopt(long = "no-download")]
        不下載: bool,
        /// 僅展開並預覽執行計劃, 不改動工作區文件
        #[structopt(long = "dry-run")]
        白跑: bool,
        /// 打開交互式配方選單 (可選傳入關鍵字或 :preset 等元配方縮小候選範圍)
        #[structopt(short = "s", long = "select")]
        選單: bool,
        /// 非交互模式下若未知配方包存在無法自動確定的依賴, 忽略並繼續
        #[structopt(long = "ignore-unresolved")]
        忽略未決依賴: bool,
        /// 允許覆寫目標目錄中未受管或已被手工修改的既有文件
        #[structopt(short = "f", long = "force")]
        強制覆寫: bool,
        /// 安裝完畢後順帶構建輸入法固件
        #[structopt(long = "build")]
        構建: bool,
        /// 安裝完畢後順帶構建, 測試並部署至目標位置
        #[structopt(long = "deploy")]
        部署: bool,
        /// 要安裝的配方引用與參數 (如 :preset, emoji:customize schema=luna_pinyin, ., .:name)
        recipes: Vec<String>,
        #[structopt(flatten)]
        下載選項: 下載選項,
    },
    /// 列出當前工作區生效名錄中的配方與參數說明
    List {
        /// 顯示完整倉庫名片, 依賴與參數詳情
        #[structopt(short = "l", long = "long")]
        詳情: bool,
        /// 可選篩選關鍵字或元配方名 (如 pinyin, :preset, :octagram)
        keywords: Vec<String>,
    },
    /// 新建配方模板 (無參數則在當前目錄生成; 指定名稱則建立子目錄並生成 recipe.toml)
    New {
        /// 配方名稱或子目錄 (留空則在當前目錄創建)
        name: Option<String>,
    },
    /// 配置補丁
    Patch {
        /// 目標配置
        config: String,
        /// 紐
        key: String,
        /// 值
        value: String,
    },
    /// 在目標目錄的 user.yaml 中選定當前輸入方案
    Select {
        /// 選中的輸入方案
        schema: String,
    },
    /// 在整備區測試構建好的輸入法數據
    Test {
        /// 要測試的輸入方案 (留空則測試全部已構建方案)
        schemata: Vec<String>,
    },
}

fn 初始化日誌(靜默: bool, 詳細: u8) {
    let 默認過濾 = if 靜默 {
        "error"
    } else {
        match 詳細 {
            0 => "warn,rime=info,rime_plum=info",
            1 => "warn,rime=debug,rime_plum=debug",
            _ => "debug",
        }
    };
    let mut builder =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(默認過濾));
    // 默認模式省略時間戳與模塊路徑, 保持命令行輸出簡潔;
    // 啓用 -v 或自定義 RUST_LOG 時保留完整日誌元數據便於排查.
    if 詳細 == 0 && std::env::var_os("RUST_LOG").is_none() {
        builder.format_timestamp(None).format_target(false);
    }
    builder.init();
}

fn 輸出環境信息(場地: &工作場地, vars: &[String]) -> anyhow::Result<()> {
    let (目標場地, 命中前端) = 場地.解析部署目標()?;
    let 前端名稱 = 命中前端.map(|t| t.規範名稱()).unwrap_or("");

    let 需要探測全部 = vars.is_empty()
        || vars
            .iter()
            .any(|v| v.eq_ignore_ascii_case("DETECTED_FRONTENDS"));
    let 已探測文本 = if 需要探測全部 {
        frontend::探測全部前端()
            .into_iter()
            .map(|info| info.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        String::new()
    };

    let 全部條目 = [
        ("RIME_WORKSPACE", 場地.工作區.display().to_string()),
        ("DOWNLOAD_DIR", 場地.下載場地.display().to_string()),
        ("SHARED_DATA_DIR", 場地.有效共享場地().display().to_string()),
        ("SOURCE_DIR", 場地.源碼場地.display().to_string()),
        ("STAGING_DIR", 場地.整備場地.display().to_string()),
        ("TARGET_DIR", 目標場地.display().to_string()),
        ("RIME_FRONTEND", 前端名稱.to_string()),
        ("DETECTED_FRONTENDS", 已探測文本),
    ];

    if vars.is_empty() {
        for (紐, 值) in &全部條目 {
            println!("{紐}={值}");
        }
        return Ok(());
    }

    for 請求變量 in vars {
        if let Some((_, 值)) = 全部條目
            .iter()
            .find(|(紐, _)| 紐.eq_ignore_ascii_case(請求變量))
        {
            println!("{值}");
        } else {
            anyhow::bail!(
                "未知的環境變量名: {} (可選: RIME_WORKSPACE, DOWNLOAD_DIR, SHARED_DATA_DIR, SOURCE_DIR, STAGING_DIR, TARGET_DIR, RIME_FRONTEND, DETECTED_FRONTENDS)",
                請求變量
            );
        }
    }
    Ok(())
}

fn 規範化命令行名錄引用(原始: &str, 當前目錄: Option<&std::path::Path>) -> String {
    let 文本 = 原始.trim();
    let Some(目錄) = 當前目錄 else {
        return 文本.to_string();
    };
    let bytes = 文本.as_bytes();
    let 起始偏移 = if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'/' || bytes[2] == b'\\')
    {
        2
    } else {
        0
    };
    let (主體, 後綴) = match 文本[起始偏移..].find(':') {
        Some(相對位置) => {
            let 位置 = 起始偏移 + 相對位置;
            (文本[..位置].trim(), Some(&文本[位置..]))
        }
        None => (文本, None),
    };
    let 展開主體 = 展開家目錄(std::path::Path::new(主體));
    if !展開主體.is_relative() {
        return 文本.to_string();
    }
    let 顯式相對 = 主體 == "."
        || 主體 == ".."
        || 主體.starts_with("./")
        || 主體.starts_with(".\\")
        || 主體.starts_with("../")
        || 主體.starts_with("..\\");
    let 候選路徑 = 目錄.join(&展開主體);
    if 顯式相對 || 候選路徑.exists() || (後綴.is_none() && 主體.ends_with(".toml")) {
        match 後綴 {
            Some(s) => format!("{}{}", 候選路徑.display(), s),
            None => 候選路徑.display().to_string(),
        }
    } else {
        文本.to_string()
    }
}

fn main() -> anyhow::Result<()> {
    let 參數 = 命令行參數::from_args();
    if 參數.靜默 && 參數.詳細 > 0 {
        anyhow::bail!("--quiet 與 --verbose 不能同時使用");
    }
    初始化日誌(參數.靜默, 參數.詳細);
    log::debug!("參數: {:?}", 參數);
    let 顯式標記 = 參數.場地.顯式標記();
    let 基礎場地 = 工作場地::from(&參數.場地);
    let mut 工作區配置 = 工作區配置::從工作區載入(&基礎場地.工作區)?;
    if !參數.附加名錄.is_empty() {
        let 當前目錄 = std::env::current_dir().ok();
        for 來源 in &參數.附加名錄 {
            工作區配置
                .catalogs
                .push(規範化命令行名錄引用(來源, 當前目錄.as_deref()));
        }
    }
    let 選中配置檔 = 工作區配置.選取配置檔(參數.場地.配置檔.as_deref())?;
    let 源碼已顯式 = 顯式標記.源碼場地
        || 選中配置檔
            .and_then(|c| c.source_dir.as_ref())
            .is_some_and(|p| !p.as_os_str().is_empty());
    let 整備已顯式 = 顯式標記.整備場地
        || 選中配置檔
            .and_then(|c| c.staging_dir.as_ref())
            .is_some_and(|p| !p.as_os_str().is_empty());
    let 場地 = match 選中配置檔 {
        Some(配置) => 配置.套用至(&基礎場地, &顯式標記),
        None => 基礎場地,
    };

    match 參數.命令 {
        子命令::Add { schemata } => {
            let (場地, _) = 場地.套用前端場地(源碼已顯式, 整備已顯式)?;
            設置引擎共享與構建參數(場地.有效共享場地(), &場地.源碼場地, &場地.整備場地)?;
            加入輸入方案列表(&schemata)?;
        }
        子命令::Build => {
            let (場地, _) = 場地.套用前端場地(源碼已顯式, 整備已顯式)?;
            設置引擎共享與構建參數(場地.有效共享場地(), &場地.源碼場地, &場地.整備場地)?;
            製備輸入法固件()?;
        }
        子命令::Catalog { 子命令 } => match 子命令 {
            名錄子命令::Sync {
                不下載,
                白跑,
                僅檢查,
                path,
                下載選項,
            } => {
                let 選項 = 同步名錄選項 {
                    不下載,
                    白跑,
                    僅檢查,
                    下載參數: 下載選項.轉爲下載參數(參數.靜默),
                };
                let 結果 = 同步配方名錄(&path, &場地.下載場地, &選項)?;
                if !結果.跳過條目.is_empty() {
                    log::warn!(
                        "已跳過 {} 條尚未緩存的條目: {}",
                        結果.跳過條目.len(),
                        結果.跳過條目.join(", ")
                    );
                }
                if 僅檢查 {
                    if 結果.有變更 {
                        anyhow::bail!(
                            "配方名錄 {} 的 provides 已過時 (需更新 {} 條: {})",
                            path.display(),
                            結果.已變更條目.len(),
                            結果.已變更條目.join(", ")
                        );
                    }
                    log::info!(
                        "配方名錄 {} 已是最新 (共檢查 {} 條)",
                        path.display(),
                        結果.已掃描條目數
                    );
                } else if 白跑 {
                    if 結果.有變更 {
                        log::info!(
                            "白跑預覽: 以下 {} 條 provides 有更新: {}",
                            結果.已變更條目.len(),
                            結果.已變更條目.join(", ")
                        );
                        print!("{}", 結果.更新後原文);
                    } else {
                        log::info!(
                            "白跑預覽: 配方名錄 {} 無需變更 (共掃描 {} 條)",
                            path.display(),
                            結果.已掃描條目數
                        );
                    }
                } else if 結果.有變更 {
                    log::info!(
                        "已更新配方名錄 {} (刷新 {} 條: {})",
                        path.display(),
                        結果.已變更條目.len(),
                        結果.已變更條目.join(", ")
                    );
                } else {
                    log::info!(
                        "配方名錄 {} 已是最新, 未動任何條目 (共掃描 {} 條)",
                        path.display(),
                        結果.已掃描條目數
                    );
                }
            }
            名錄子命令::Add {
                source,
                id,
                name,
                output,
                不下載,
                白跑,
                下載選項,
            } => {
                let 選項 = 同步名錄選項 {
                    不下載,
                    白跑,
                    僅檢查: false,
                    下載參數: 下載選項.轉爲下載參數(參數.靜默),
                };
                let 結果 = 向名錄收錄配方(
                    &output,
                    &source,
                    id.as_deref(),
                    name.as_deref(),
                    &場地.下載場地,
                    &選項,
                )?;
                if 白跑 {
                    log::info!(
                        "白跑預覽: 擬收錄 [{}] ({}, 依賴: {}, 資產: {} 項)",
                        結果.標識,
                        結果.來源,
                        if 結果.依賴列表.is_empty() {
                            "無".to_string()
                        } else {
                            結果.依賴列表.join(", ")
                        },
                        結果.提供資產.len()
                    );
                    print!("{}", 結果.更新後原文);
                } else {
                    log::info!(
                        "已收錄配方 [{}] 至 {} (來源: {}, 依賴: {}, 資產: {} 項)",
                        結果.標識,
                        output.display(),
                        結果.來源,
                        if 結果.依賴列表.is_empty() {
                            "無".to_string()
                        } else {
                            結果.依賴列表.join(", ")
                        },
                        結果.提供資產.len()
                    );
                }
                if !結果.未決依賴.is_empty() {
                    for 項 in &結果.未決依賴 {
                        log::warn!("未決外部依賴 (請按需補入 dependencies): {}", 項);
                    }
                }
            }
        },
        子命令::Deploy => {
            let (場地, 命中前端) = 場地.套用前端場地(源碼已顯式, 整備已顯式)?;
            let (目標場地, _) = 場地.解析部署目標()?;
            if let Some(前端) = 命中前端 {
                log::info!("目標前端: {} ({})", 前端, 目標場地.display());
                if 場地.是就地部署(&目標場地) {
                    frontend::觸發前端重新部署(前端)?;
                    return Ok(());
                }
            }
            部署輸入法固件(&場地.整備場地, &目標場地)?;
        }
        子命令::Download {
            選單,
            忽略未決依賴,
            recipes,
            下載選項,
        } => {
            let 當前目錄 = std::env::current_dir().ok();
            let 預解析步驟 = if 選單 {
                None
            } else {
                Some(解析安裝參數(&recipes, 當前目錄.as_deref())?)
            };
            let mut 選項 = 處方執行選項 {
                不下載: false,
                白跑: false,
                下載參數: 下載選項.轉爲下載參數(參數.靜默),
                本地配方目錄: 當前目錄.clone(),
                依賴確認回調: None,
                忽略未決依賴,
                強制覆寫: false,
            };
            if !參數.靜默 && std::io::stdin().is_terminal() {
                選項 = 選項.附帶依賴確認回調(Arc::new(終端依賴確認器));
            }
            let 名錄 =
                載入工作區名錄(&工作區配置, Some(&場地.工作區), &場地.下載場地, &選項)?;
            let 步驟列表 = match 預解析步驟 {
                Some(步驟) => 步驟,
                None => {
                    let 已選步驟 = 交互選擇配方(&名錄, "下載", &recipes)?;
                    if 已選步驟.is_empty() {
                        log::info!("已取消選擇, 未下載任何配方");
                        return Ok(());
                    }
                    已選步驟
                }
            };
            let 計劃 =
                展開處方計劃(&步驟列表, &名錄, 當前目錄.as_deref(), &場地.下載場地, &選項)?;
            let 已下載數 = 計劃
                .iter()
                .filter(|a| {
                    matches!(
                        a,
                        計劃動作::安裝配方 {
                            來源: 安裝源::配方名片(_),
                            ..
                        }
                    )
                })
                .count();
            if 已下載數 > 0 {
                log::info!("配方包下載完畢 (共 {} 份配方)", 已下載數);
            }
        }
        子命令::Env { vars } => {
            let (場地, _) = 場地.套用前端場地(源碼已顯式, 整備已顯式)?;
            輸出環境信息(&場地, &vars)?;
        }
        子命令::Get { tag, 下載選項 } => {
            let 下載參數 = 下載選項.轉爲下載參數(參數.靜默);
            let 目標版本 = tag.unwrap_or_default();
            // 僅響應顯式傳入的 --frontend / RIME_FRONTEND, 不從 config.toml 配置檔繼承,
            // 避免配置了 [profile.default] frontend = "auto" 後無法通過 `rime get` 更新自身目錄的引擎庫.
            let 顯式前端 = 參數
                .場地
                .前端
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let 緩存目錄 = 場地.工作區.join("cache");
            get_rime::更新引擎庫(&目標版本, 顯式前端, &緩存目錄, 參數.靜默, &下載參數)?;
        }
        子命令::Install {
            不下載,
            白跑,
            選單,
            忽略未決依賴,
            強制覆寫,
            構建,
            部署,
            recipes,
            下載選項,
        } => {
            let (場地, 命中前端) = 場地.套用前端場地(源碼已顯式, 整備已顯式)?;
            if let Some(前端) = 命中前端 {
                log::info!("目標前端: {} ({})", 前端, 場地.源碼場地.display());
            }
            let 當前目錄 = std::env::current_dir().ok();
            let 預解析步驟 = if 選單 {
                None
            } else {
                Some(解析安裝參數(&recipes, 當前目錄.as_deref())?)
            };
            let mut 選項 = 處方執行選項 {
                不下載,
                白跑,
                下載參數: 下載選項.轉爲下載參數(參數.靜默),
                本地配方目錄: 當前目錄,
                依賴確認回調: None,
                忽略未決依賴,
                強制覆寫,
            };
            if !參數.靜默 && !白跑 && std::io::stdin().is_terminal() {
                選項 = 選項.附帶依賴確認回調(Arc::new(終端依賴確認器));
            }
            let 名錄 =
                載入工作區名錄(&工作區配置, Some(&場地.工作區), &場地.下載場地, &選項)?;
            let 步驟列表 = match 預解析步驟 {
                Some(步驟) => 步驟,
                None => {
                    let 已選步驟 = 交互選擇配方(&名錄, "安裝", &recipes)?;
                    if 已選步驟.is_empty() {
                        log::info!("已取消選擇, 未安裝任何配方");
                        return Ok(());
                    }
                    已選步驟
                }
            };
            let 結果 = 按名錄執行配方計劃(&步驟列表, &名錄, &場地, &選項)?;
            if 白跑 {
                for (序號, 動作) in 結果.計劃.iter().enumerate() {
                    println!("{:>2}. {}", 序號 + 1, 動作);
                }
                let (目標, _) = 場地.解析部署目標()?;
                let 就地模式 = 命中前端.is_some() && 場地.是就地部署(&目標);
                if 構建 || (部署 && !就地模式) {
                    println!("    -> build");
                }
                if 部署 {
                    if let (true, Some(前端)) = (就地模式, 命中前端) {
                        println!("    -> deploy ({前端} 重新部署)");
                    } else {
                        println!("    -> test");
                        println!("    -> deploy {}", 目標.display());
                    }
                }
                return Ok(());
            }
            if 結果.安裝統計.更新文件數 == 0 {
                if 結果.已執行補丁數 > 0 {
                    log::info!(
                        "配方執行完畢 (檢視 {} 份配方, {} 項補丁, 未動任何文件)",
                        結果.已安裝配方數,
                        結果.已執行補丁數
                    );
                } else {
                    log::info!("未動任何文件");
                }
            } else if 結果.已執行補丁數 > 0 {
                log::info!(
                    "已安裝 {} 份配方, 執行 {} 項補丁, 共更新 {} 卷文件",
                    結果.已安裝配方數,
                    結果.已執行補丁數,
                    結果.安裝統計.更新文件數
                );
            } else {
                log::info!(
                    "已安裝 {} 份配方, 共更新 {} 卷文件",
                    結果.已安裝配方數,
                    結果.安裝統計.更新文件數
                );
            }
            let (目標場地, _) = 場地.解析部署目標()?;
            let 就地模式 = 命中前端.is_some() && 場地.是就地部署(&目標場地);
            if 構建 || (部署 && !就地模式) {
                設置引擎共享與構建參數(
                    場地.有效共享場地(),
                    &場地.源碼場地,
                    &場地.整備場地,
                )?;
                製備輸入法固件()?;
            }
            if 部署 {
                if let (true, Some(前端)) = (就地模式, 命中前端) {
                    frontend::觸發前端重新部署(前端)?;
                } else {
                    測試輸入法固件(&場地.整備場地, &[])?;
                    if let Some(前端) = 命中前端 {
                        log::info!("目標前端: {} ({})", 前端, 目標場地.display());
                    }
                    部署輸入法固件(&場地.整備場地, &目標場地)?;
                }
            }
        }
        子命令::List { 詳情, keywords } => {
            let 當前目錄 = std::env::current_dir().ok();
            let 無顯式名錄 = 參數.附加名錄.is_empty();
            let 選項 = 處方執行選項 {
                不下載: 無顯式名錄,
                白跑: 無顯式名錄,
                本地配方目錄: 當前目錄,
                ..Default::default()
            };
            let 名錄 =
                載入工作區名錄(&工作區配置, Some(&場地.工作區), &場地.下載場地, &選項)?;
            let 候選 = 整理名錄條目(&名錄, &keywords)?;
            let 按分類分組 = keywords.iter().all(|s| s.trim().is_empty());
            print!("{}", 格式化名錄列表(&候選, 詳情, 按分類分組));
        }
        子命令::New { name } => {
            let 當前目錄 = std::env::current_dir()?;
            let 載入選項 = 處方執行選項 {
                不下載: true,
                白跑: true,
                本地配方目錄: Some(當前目錄.clone()),
                ..Default::default()
            };
            let 名錄 =
                載入工作區名錄(&工作區配置, Some(&場地.工作區), &場地.下載場地, &載入選項)?;
            let 確認器 = 終端依賴確認器;
            let 確認回調 = if !參數.靜默 && std::io::stdin().is_terminal() {
                Some(&確認器 as &dyn rime_plum::依賴確認回調)
            } else {
                None
            };
            let 結果 = 按名錄與緩存創建配方模板(
                &當前目錄,
                name.as_deref(),
                &名錄,
                Some(&場地.下載場地),
                確認回調,
            )?;
            let mut 摘要片段 = Vec::new();
            if !結果.探測方案.is_empty() {
                摘要片段.push(format!("方案: {}", 結果.探測方案.join(", ")));
            }
            if !結果.探測韻書.is_empty() {
                摘要片段.push(format!("韻書: {}", 結果.探測韻書.join(", ")));
            }
            if !結果.推斷依賴.is_empty() {
                摘要片段.push(format!("依賴: {}", 結果.推斷依賴.join(", ")));
            }
            if 摘要片段.is_empty() {
                log::info!(
                    "已創建{}配方模板: {}",
                    結果.模板類型,
                    結果.文件路徑.display()
                );
            } else {
                log::info!(
                    "已創建{}配方模板 ({}): {}",
                    結果.模板類型,
                    摘要片段.join("; "),
                    結果.文件路徑.display()
                );
            }
            if !結果.未決依賴.is_empty() {
                log::warn!(
                    "尚有 {} 項未決依賴已寫入 TODO 註釋, 請檢視並補齊 {}",
                    結果.未決依賴.len(),
                    結果.文件路徑.display()
                );
            }
        }
        子命令::Patch { config, key, value } => {
            let (場地, _) = 場地.套用前端場地(源碼已顯式, 整備已顯式)?;
            設置引擎共享與構建參數(場地.有效共享場地(), &場地.源碼場地, &場地.整備場地)?;
            配置補丁(&config, &key, &value)?;
        }
        子命令::Select { schema } => {
            let (場地, 命中前端) = 場地.套用前端場地(源碼已顯式, 整備已顯式)?;
            let (目標場地, _) = 場地.解析部署目標()?;
            if let Some(前端) = 命中前端 {
                log::info!("目標前端: {} ({})", 前端, 目標場地.display());
            }
            在目標目錄選擇輸入方案(&目標場地, &schema)?;
            log::info!(
                "已選擇輸入方案: {} ({})",
                schema,
                目標場地.join("user.yaml").display()
            );
        }
        子命令::Test { schemata } => {
            let (場地, _) = 場地.套用前端場地(源碼已顯式, 整備已顯式)?;
            測試輸入法固件(&場地.整備場地, &schemata)?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 測試全局名錄參數與收錄輸出參數無衝突() {
        let 參數 = 命令行參數::from_iter_safe([
            "rime",
            "-c",
            "rime/plum:community.toml",
            "list",
            ":community",
        ])
        .unwrap();
        assert_eq!(參數.附加名錄, vec!["rime/plum:community.toml"]);

        let 參數2 = 命令行參數::from_iter_safe([
            "rime",
            "-c",
            "rime/plum",
            "-c",
            "rime/plum:community.toml",
            "catalog",
            "add",
            "lotem/rime-combo-jyutping",
            "-o",
            "my.toml",
        ])
        .unwrap();
        assert_eq!(
            參數2.附加名錄,
            vec!["rime/plum", "rime/plum:community.toml"]
        );
        match 參數2.命令 {
            子命令::Catalog {
                子命令: 名錄子命令::Add { source, output, .. },
            } => {
                assert_eq!(source, "lotem/rime-combo-jyutping");
                assert_eq!(output, PathBuf::from("my.toml"));
            }
            其他 => panic!("預期 catalog add, 實際: {:?}", 其他),
        }
    }
}
