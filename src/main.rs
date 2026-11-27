use std::path::PathBuf;
use structopt::StructOpt;

use rime::{
    frontend, get_rime, 下載參數, 下載配方包, 加入輸入方案列表, 安裝統計, 安裝配方, 工作場地,
    測試輸入法固件, 製備輸入法固件, 設置引擎構建與整備參數, 選擇輸入方案, 部署輸入法固件, 配方名片,
    配置補丁,
};

#[derive(Debug, StructOpt)]
struct 場地參數 {
    /// 配方包下載緩存目錄
    #[structopt(
        long = "download-dir",
        env = "DOWNLOAD_DIR",
        default_value = "pkg",
        value_name = "DIR",
        global = true
    )]
    下載場地: PathBuf,
    /// 編譯期源文件目錄
    #[structopt(
        long = "source-dir",
        env = "SOURCE_DIR",
        default_value = "src",
        value_name = "DIR",
        global = true
    )]
    源碼場地: PathBuf,
    /// 運行時產物整備目錄
    #[structopt(
        long = "staging-dir",
        env = "STAGING_DIR",
        default_value = "stage",
        value_name = "DIR",
        global = true
    )]
    整備場地: PathBuf,
    /// 部署目標目錄 (優先級高於 --frontend; 默認 target)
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
}

impl From<&場地參數> for 工作場地 {
    fn from(參數: &場地參數) -> Self {
        Self {
            下載場地: 參數.下載場地.clone(),
            源碼場地: 參數.源碼場地.clone(),
            整備場地: 參數.整備場地.clone(),
            目標場地: 參數.目標場地.clone(),
            前端: 參數.前端.clone(),
        }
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

impl From<&下載選項> for 下載參數 {
    fn from(選項: &下載選項) -> Self {
        Self {
            host: 選項.host.clone(),
            proxy: 選項.proxy.clone(),
            token: 選項.token.clone(),
        }
    }
}

#[derive(Debug, StructOpt)]
#[structopt(name = "rime", about = "Rime 配方管理器")]
struct 命令行參數 {
    #[structopt(flatten)]
    場地: 場地參數,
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
enum 子命令 {
    /// 加入輸入方案列表
    Add {
        /// 要向列表中追加的輸入方案
        schemata: Vec<String>,
    },
    /// 構建輸入法固件
    Build,
    /// 部署輸入法固件到目標位置
    Deploy,
    /// 下載配方包
    Download {
        /// 要下載的配方包
        recipes: Vec<String>,
        #[structopt(flatten)]
        下載選項: 下載選項,
    },
    /// 查詢當前工作區場地變量與已探測的本地前端
    Env {
        /// 僅查詢指定變量的值 (可選: DOWNLOAD_DIR, SOURCE_DIR, STAGING_DIR, TARGET_DIR, RIME_FRONTEND, DETECTED_FRONTENDS)
        vars: Vec<String>,
    },
    /// 更新引擎庫
    Get {
        tag: Option<String>,
        #[structopt(flatten)]
        下載選項: 下載選項,
    },
    /// 安裝配方
    Install {
        /// 跳過下載步驟, 直接從本地緩存倉庫安裝
        #[structopt(long = "no-download")]
        不下載: bool,
        /// 要安裝的配方
        recipes: Vec<String>,
        #[structopt(flatten)]
        下載選項: 下載選項,
    },
    /// 新建配方
    New {
        /// 配方名字
        _name: Option<String>,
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
    /// 選擇輸入方案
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
            0 => "warn,rime=info",
            1 => "warn,rime=debug",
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
        ("DOWNLOAD_DIR", 場地.下載場地.display().to_string()),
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
                "未知的環境變量名: {} (可選: DOWNLOAD_DIR, SOURCE_DIR, STAGING_DIR, TARGET_DIR, RIME_FRONTEND, DETECTED_FRONTENDS)",
                請求變量
            );
        }
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let 參數 = 命令行參數::from_args();
    if 參數.靜默 && 參數.詳細 > 0 {
        anyhow::bail!("--quiet 與 --verbose 不能同時使用");
    }
    初始化日誌(參數.靜默, 參數.詳細);
    log::debug!("參數: {:?}", 參數);
    let 場地 = 工作場地::from(&參數.場地);

    match 參數.命令 {
        子命令::Add { schemata } => {
            設置引擎構建與整備參數(&場地.源碼場地, &場地.整備場地)?;
            加入輸入方案列表(&schemata)?;
        }
        子命令::Build => {
            設置引擎構建與整備參數(&場地.源碼場地, &場地.整備場地)?;
            製備輸入法固件()?;
        }
        子命令::Deploy => {
            let (目標場地, 命中前端) = 場地.解析部署目標()?;
            if let Some(前端) = 命中前端 {
                log::info!("目標前端: {} ({})", 前端, 目標場地.display());
            }
            部署輸入法固件(&場地.整備場地, &目標場地)?;
        }
        子命令::Download {
            recipes, 下載選項
        } => {
            let 下載參數 = 下載參數::from(&下載選項);
            let 衆配方 = recipes
                .iter()
                .map(|rx| 配方名片::from(rx.as_str()))
                .collect::<Vec<_>>();
            下載配方包(&衆配方, &場地.下載場地, &下載參數)?;
        }
        子命令::Env { vars } => {
            輸出環境信息(&場地, &vars)?;
        }
        子命令::Get { tag, 下載選項 } => {
            let 下載參數 = 下載參數::from(&下載選項);
            let 目標版本 = tag.unwrap_or_default();
            get_rime::更新引擎庫(&目標版本, &下載參數)?;
        }
        子命令::Install {
            不下載,
            recipes,
            下載選項,
        } => {
            let 下載參數 = 下載參數::from(&下載選項);
            let 衆配方 = recipes
                .iter()
                .map(|rx| 配方名片::from(rx.as_str()))
                .collect::<Vec<_>>();
            if !不下載 {
                下載配方包(&衆配方, &場地.下載場地, &下載參數)?;
            }
            let mut 統計 = 安裝統計::default();
            for 配方 in &衆配方 {
                統計 += 安裝配方(配方, &場地.下載場地, &場地.源碼場地, &場地.整備場地)?;
            }
            if 統計.更新文件數 == 0 {
                log::info!("未動任何文件");
            } else {
                log::info!(
                    "已安裝 {} 份配方, 共更新 {} 卷文件",
                    衆配方.len(),
                    統計.更新文件數
                );
            }
        }
        子命令::Patch { config, key, value } => {
            設置引擎構建與整備參數(&場地.源碼場地, &場地.整備場地)?;
            配置補丁(&config, &key, &value)?;
        }
        子命令::Select { schema } => {
            設置引擎構建與整備參數(&場地.源碼場地, &場地.整備場地)?;
            選擇輸入方案(&schema)?;
        }
        子命令::Test { schemata } => {
            測試輸入法固件(&場地.整備場地, &schemata)?;
        }
        _ => todo!("還沒做呢"),
    }

    Ok(())
}
