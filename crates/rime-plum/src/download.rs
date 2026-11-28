use crate::package::配方包;
use crate::recipe::配方名片;

use anyhow::anyhow;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

/// 倉庫下載同步的階段
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum 下載階段 {
    開始,
    傳輸中,
    解算增量,
    檢出文件,
    完成,
}

/// 單次下載進度回報數據 (供終端進度條或圖形前端進度控件消費)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct 下載進度 {
    pub 階段: 下載階段,
    pub 標籤: String,
    pub 當前: usize,
    pub 總數: usize,
    pub 已收字節: usize,
    pub 訊息: String,
}

/// 可插拔的下載進度回調接口 (由 `rime-cli` 掛載終端進度條, 或由圖形前端對接原生控件)
pub trait 下載進度回調: Send + Sync {
    fn 回報(&self, 進度: &下載進度);
}

impl<F> 下載進度回調 for F
where
    F: Fn(&下載進度) + Send + Sync,
{
    fn 回報(&self, 進度: &下載進度) {
        self(進度);
    }
}

#[derive(Default, Clone)]
pub struct 下載參數 {
    /// 倉庫域名
    pub host: Option<String>,
    /// 代理服務器地址
    pub proxy: Option<String>,
    /// token 令牌
    pub token: Option<String>,
    /// 可選的下載進度回調 (留空時靜默不輸出終端進度條)
    pub 進度回調: Option<Arc<dyn 下載進度回調>>,
}

impl fmt::Debug for 下載參數 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("下載參數")
            .field("host", &self.host)
            .field("proxy", &self.proxy)
            .field("token", &self.token.as_ref().map(|_| "***"))
            .field("進度回調", &self.進度回調.is_some())
            .finish()
    }
}

impl PartialEq for 下載參數 {
    fn eq(&self, other: &Self) -> bool {
        self.host == other.host && self.proxy == other.proxy && self.token == other.token
    }
}

impl Eq for 下載參數 {}

impl 下載參數 {
    pub fn 代理地址(&self) -> Option<&str> {
        self.proxy.as_deref()
    }
    pub fn 倉庫域名(&self) -> Option<&str> {
        self.host.as_deref()
    }
    pub fn 令牌(&self) -> Option<&str> {
        self.token.as_deref()
    }
    pub fn 附帶進度回調(mut self, 回調: Arc<dyn 下載進度回調>) -> Self {
        self.進度回調 = Some(回調);
        self
    }
}

pub fn 下載配方包(
    衆配方: &[配方名片],
    下載場地: &Path,
    參數: &下載參數,
) -> anyhow::Result<()> {
    let 代理 = 參數.代理地址();
    let 回調 = 參數.進度回調.as_ref();
    for (包名, 一組配方包) in 配方包::按倉庫分組(衆配方, 參數.倉庫域名()) {
        let 首包 = 一組配方包.first().ok_or(anyhow!("至少應有一個配方包"))?;
        log::debug!("下載配方包: {}, 位於 {}", 包名, 首包.倉庫地址());
        let 本地倉庫 = 首包.本地路徑(下載場地);
        if 本地倉庫.exists() {
            git::fetch(&本地倉庫, "origin", 代理, 回調)?;
        } else {
            git::clone(&首包.倉庫地址(), &本地倉庫, 代理, 回調)?;
        }
        // 驗證組內每個配方所請求的分支 (或默認分支) 均已拉取並可檢出
        for 包 in &一組配方包 {
            檢出倉庫分支(&本地倉庫, 包.倉庫分支())?;
        }
        // 注意: 約定分支之間無子模塊差異. 切換分支不會自動更新子模塊.
        git::update_submodules(&本地倉庫, 代理, 回調)?;
    }
    Ok(())
}

pub fn 檢出倉庫分支(本地路徑: &Path, 目標分支: Option<&str>) -> anyhow::Result<()> {
    if git2::Repository::open(本地路徑).is_err() {
        if let Some(分支) = 目標分支 {
            anyhow::bail!(
                "本地路徑不是有效的 Git 倉庫, 無法檢出分支 {}: {}",
                分支,
                本地路徑.display()
            );
        }
        return Ok(());
    }
    git::checkout_branch(本地路徑, 目標分支)?;
    Ok(())
}

#[cfg(test)]
fn 搬運倉庫(包: &配方包, 本地路徑: &Path, 代理: Option<&str>) -> anyhow::Result<()> {
    let 網址 = &包.倉庫地址();
    git::clone(網址, 本地路徑, 代理, None)?;
    Ok(())
}

#[cfg(test)]
fn 同步既存倉庫(本地路徑: &Path, 代理: Option<&str>) -> anyhow::Result<()> {
    const 遠端代號: &str = "origin";
    git::fetch(本地路徑, 遠端代號, 代理, None)?;
    Ok(())
}

#[cfg(test)]
fn 更新子模塊(倉庫路徑: &Path, 代理: Option<&str>) -> anyhow::Result<()> {
    git::update_submodules(倉庫路徑, 代理, None)?;
    Ok(())
}

mod git {
    use super::{下載進度, 下載進度回調, 下載階段};
    use git2::build::{CheckoutBuilder, RepoBuilder};
    use git2::{
        AnnotatedCommit, AutotagOption, ErrorClass, ErrorCode, FetchOptions, Oid, Progress,
        ProxyOptions, Reference, Remote, RemoteCallbacks, Repository, ResetType, StatusOptions,
        SubmoduleUpdateOptions,
    };
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::{Arc, Once};

    /// 以 libcurl 註冊 HTTP/HTTPS 傳輸後端 (支持 Happy Eyeballs 雙棧快速回退),
    /// 避免 libgit2 內置 socket 在 IPv6 不可達時長時間阻塞等待系統 TCP 超時.
    fn ensure_curl_transport(proxy: Option<&str>) -> Result<(), git2::Error> {
        static INIT: Once = Once::new();
        if INIT.is_completed() {
            return Ok(());
        }
        let mut easy = curl::easy::Easy::new();
        if let Some(proxy_url) = proxy {
            easy.proxy(proxy_url).map_err(|e| {
                git2::Error::new(
                    ErrorCode::GenericError,
                    ErrorClass::Net,
                    format!("無效的代理服務器地址 {}: {}", proxy_url, e),
                )
            })?;
        }
        INIT.call_once(move || {
            // SAFETY: 在首次發起 git2 網絡傳輸前統一初始化一次;
            // git2_curl::register 內部亦以 Once 保護, 不會重複註冊.
            unsafe {
                git2_curl::register(easy);
            }
        });
        Ok(())
    }

    struct 進度完成守衛 {
        標籤: String,
        回調: Option<Arc<dyn 下載進度回調>>,
    }

    impl Drop for 進度完成守衛 {
        fn drop(&mut self) {
            if let Some(ref cb) = self.回調 {
                cb.回報(&下載進度 {
                    階段: 下載階段::完成,
                    標籤: self.標籤.clone(),
                    當前: 0,
                    總數: 0,
                    已收字節: 0,
                    訊息: String::new(),
                });
            }
        }
    }

    fn emit_progress(state: &State) {
        let Some(ref cb) = state.cb else {
            return;
        };
        let (階段, 當前, 總數, 已收字節, 訊息) = if let Some(stats) = &state.progress {
            let network_pct = (100 * stats.received_objects())
                .checked_div(stats.total_objects())
                .unwrap_or(0);
            let index_pct = (100 * stats.indexed_objects())
                .checked_div(stats.total_objects())
                .unwrap_or(0);
            let co_pct = (100 * state.current).checked_div(state.total).unwrap_or(0);
            let kbytes = stats.received_bytes() / 1024;
            if stats.received_objects() == stats.total_objects() && stats.total_deltas() > 0 {
                (
                    下載階段::解算增量,
                    stats.indexed_deltas(),
                    stats.total_deltas(),
                    stats.received_bytes(),
                    format!(
                        "Resolving deltas {}/{}",
                        stats.indexed_deltas(),
                        stats.total_deltas()
                    ),
                )
            } else {
                (
                    下載階段::傳輸中,
                    stats.received_objects(),
                    stats.total_objects(),
                    stats.received_bytes(),
                    format!(
                        "net {}% ({} kb, {}/{}) / idx {}% ({}/{}) / chk {}% ({}/{}) {}",
                        network_pct,
                        kbytes,
                        stats.received_objects(),
                        stats.total_objects(),
                        index_pct,
                        stats.indexed_objects(),
                        stats.total_objects(),
                        co_pct,
                        state.current,
                        state.total,
                        state
                            .path
                            .as_ref()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    ),
                )
            }
        } else {
            (
                下載階段::檢出文件,
                state.current,
                state.total,
                0,
                state
                    .path
                    .as_ref()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
        };
        cb.回報(&下載進度 {
            階段,
            標籤: state.label.clone(),
            當前,
            總數,
            已收字節,
            訊息,
        });
    }

    struct State {
        label: String,
        progress: Option<Progress<'static>>,
        total: usize,
        current: usize,
        path: Option<PathBuf>,
        cb: Option<Arc<dyn 下載進度回調>>,
    }

    fn create_progress_and_opts(
        label: &str,
        proxy: Option<&str>,
        cb: Option<&Arc<dyn 下載進度回調>>,
    ) -> (
        進度完成守衛,
        FetchOptions<'static>,
        CheckoutBuilder<'static>,
    ) {
        if let Some(回調) = cb {
            回調.回報(&下載進度 {
                階段: 下載階段::開始,
                標籤: label.to_string(),
                當前: 0,
                總數: 0,
                已收字節: 0,
                訊息: label.to_string(),
            });
        }
        let guard = 進度完成守衛 {
            標籤: label.to_string(),
            回調: cb.cloned(),
        };

        let state = Rc::new(RefCell::new(State {
            label: label.to_string(),
            progress: None,
            total: 0,
            current: 0,
            path: None,
            cb: cb.cloned(),
        }));

        let transfer_state = Rc::clone(&state);
        let mut rcb = RemoteCallbacks::new();
        rcb.transfer_progress(move |stats| {
            let mut state = transfer_state.borrow_mut();
            state.progress = Some(stats.to_owned());
            emit_progress(&state);
            true
        });

        let mut fo = FetchOptions::new();
        fo.remote_callbacks(rcb);
        if let Some(proxy_url) = proxy {
            let mut proxy_opts = ProxyOptions::new();
            proxy_opts.url(proxy_url);
            fo.proxy_options(proxy_opts);
        }

        let mut co = CheckoutBuilder::new();
        co.progress(move |path, cur, total| {
            let mut state = state.borrow_mut();
            state.path = path.map(|p| p.to_path_buf());
            state.current = cur;
            state.total = total;
            emit_progress(&state);
        });

        (guard, fo, co)
    }

    /// 爲新克隆的配方包緩存倉庫寫入本地 `core.autocrlf = false`,
    /// 保持上游原始換行符, 避免 Windows 全局 `core.autocrlf = true`
    /// 改寫 YAML / 詞典 / OpenCC / Lua 資源並導致跨平台產物不一致或誤報髒工作區
    fn 禁用倉庫自動換行轉換(repo: &Repository) {
        if let Ok(cfg) = repo.config() {
            if let Ok(mut local_cfg) = cfg.open_level(git2::ConfigLevel::Local) {
                let _ = local_cfg.set_bool("core.autocrlf", false);
            }
        }
    }

    pub fn clone(
        url: &str,
        path: &Path,
        proxy: Option<&str>,
        cb: Option<&Arc<dyn 下載進度回調>>,
    ) -> Result<(), git2::Error> {
        ensure_curl_transport(proxy)?;
        let (_guard, fo, co) = create_progress_and_opts(&format!("正在克隆 {}", url), proxy, cb);
        let mut builder = RepoBuilder::new();
        builder
            .fetch_options(fo)
            .with_checkout(co)
            .remote_create(|repo, name, url| {
                禁用倉庫自動換行轉換(repo);
                repo.remote(name, url)
            });
        // 完整拉取所有遠端分支 (+refs/heads/*:refs/remotes/origin/*),
        // 並由 libgit2 自動根據遠端 HEAD 建立 refs/remotes/origin/HEAD 指向遠端默認分支
        builder.clone(url, path)?;
        Ok(())
    }

    fn do_fetch(
        refs: &[&str],
        remote: &mut Remote,
        proxy: Option<&str>,
        cb: Option<&Arc<dyn 下載進度回調>>,
    ) -> Result<(), git2::Error> {
        let remote_name = remote.name().unwrap_or("origin").to_string();
        let remote_url = remote.url().unwrap_or("").to_string();
        let label = if remote_url.is_empty() {
            format!("正在拉取 {}", remote_name)
        } else {
            format!("正在拉取 {}", remote_url)
        };
        log::debug!("正在拉取遠端 {} ({})", remote_name, remote_url);
        let (_guard, mut fo, _co) = create_progress_and_opts(&label, proxy, cb);
        // Always fetch all tags.
        // Perform a download and also update tips
        fo.download_tags(AutotagOption::All);
        remote.fetch(refs, Some(&mut fo), None)?;

        let stats = remote.stats();
        if stats.local_objects() > 0 {
            log::debug!(
                "已接收 {}/{} 個對象, 共 {} 字節 (復用 {} 個本地對象)",
                stats.indexed_objects(),
                stats.total_objects(),
                stats.received_bytes(),
                stats.local_objects()
            );
        } else {
            log::debug!(
                "已接收 {}/{} 個對象, 共 {} 字節",
                stats.indexed_objects(),
                stats.total_objects(),
                stats.received_bytes()
            );
        }

        Ok(())
    }

    /// 校驗本地倉庫工作區與暫存區無未提交修改, 防止切換分支或重置歷史時覆蓋用家改動
    fn ensure_clean_worktree(repo: &Repository) -> Result<(), git2::Error> {
        let mut opts = StatusOptions::new();
        opts.include_untracked(false)
            .include_ignored(false)
            .include_unmodified(false);
        let statuses = repo.statuses(Some(&mut opts))?;
        if !statuses.is_empty() {
            let dirty_files: Vec<String> = statuses
                .iter()
                .filter_map(|e| e.path().map(str::to_string))
                .take(5)
                .collect();
            let workdir = repo.workdir().unwrap_or_else(|| repo.path());
            return Err(git2::Error::new(
                ErrorCode::Modified,
                ErrorClass::Checkout,
                format!(
                    "本地倉庫存在未提交的修改, 拒絕覆蓋工作區: {} [{}]",
                    workdir.display(),
                    dirty_files.join(", ")
                ),
            ));
        }
        Ok(())
    }

    /// 在確認工作區乾淨後, 以安全模式檢出目標樹 (同時防止覆蓋同名未追蹤文件)
    fn checkout_tree_safely(repo: &Repository, target: &git2::Object) -> Result<(), git2::Error> {
        ensure_clean_worktree(repo)?;
        let mut cb = CheckoutBuilder::new();
        cb.safe();
        repo.checkout_tree(target, Some(&mut cb))?;
        Ok(())
    }

    /// 檢查本地 HEAD 提交是否曾出現在遠端跟蹤分支的 reflog 中,
    /// 以區分 [遠端強制推送改寫歷史] 與 [本地自行新增提交]
    fn was_previously_on_remote(repo: &Repository, remote_ref: &str, oid: Oid) -> bool {
        if oid.is_zero() {
            return false;
        }
        let Ok(reflog) = repo.reflog(remote_ref) else {
            return false;
        };
        reflog
            .iter()
            .any(|entry| entry.id_old() == oid || entry.id_new() == oid)
    }

    fn reset_to_remote(
        repo: &Repository,
        remote_branch: &str,
        old_oid: Oid,
        target_oid: Oid,
    ) -> Result<(), git2::Error> {
        let target_obj = repo.find_object(target_oid, None)?;
        checkout_tree_safely(repo, &target_obj)?;
        repo.reset(&target_obj, ResetType::Mixed, None)?;
        log::warn!(
            "遠端分支 {} 歷史已改寫, 已將本地分支從 {} 重置至 {}",
            remote_branch,
            old_oid,
            target_oid
        );
        Ok(())
    }

    fn fast_forward(
        repo: &Repository,
        lb: &mut Reference,
        rc: &AnnotatedCommit,
    ) -> Result<(), git2::Error> {
        let name = match lb.name() {
            Some(s) => s.to_string(),
            None => String::from_utf8_lossy(lb.name_bytes()).to_string(),
        };
        let target_obj = repo.find_object(rc.id(), None)?;
        checkout_tree_safely(repo, &target_obj)?;
        let msg = format!("Fast-Forward: Setting {} to id: {}", name, rc.id());
        log::info!("{}", msg);
        lb.set_target(rc.id(), &msg)?;
        repo.set_head(&name)?;
        Ok(())
    }

    fn do_merge<'a>(
        repo: &'a Repository,
        remote_branch: &str,
        remote_ref: &str,
        fetch_commit: AnnotatedCommit<'a>,
    ) -> Result<(), git2::Error> {
        let target_oid = fetch_commit.id();
        let head_oid = repo.head().ok().and_then(|h| h.target());
        if head_oid == Some(target_oid) {
            log::debug!("分支 {} 已是最新提交, 無需合併", remote_branch);
            return Ok(());
        }

        // 1. 執行合併分析
        let analysis = repo.merge_analysis(&[&fetch_commit])?;

        // 2. 依據分析結果執行快進, 遠端歷史改寫重置或報錯保護
        if analysis.0.is_fast_forward() {
            log::debug!("對分支 {} 執行快進合併", remote_branch);
            let refname = format!("refs/heads/{}", remote_branch);
            match repo.find_reference(&refname) {
                Ok(mut r) => {
                    fast_forward(repo, &mut r, &fetch_commit)?;
                }
                Err(_) => {
                    let target_obj = repo.find_object(target_oid, None)?;
                    checkout_tree_safely(repo, &target_obj)?;
                    repo.reference(
                        &refname,
                        target_oid,
                        true,
                        &format!("Setting {} to {}", remote_branch, target_oid),
                    )?;
                    repo.set_head(&refname)?;
                }
            }
        } else if analysis.0.is_normal() {
            let old_oid = head_oid.ok_or_else(|| {
                git2::Error::new(
                    ErrorCode::UnbornBranch,
                    ErrorClass::Reference,
                    format!("無法解析分支 {} 的當前 HEAD 提交", remote_branch),
                )
            })?;
            if was_previously_on_remote(repo, remote_ref, old_oid) {
                reset_to_remote(repo, remote_branch, old_oid, target_oid)?;
            } else {
                let workdir = repo.workdir().unwrap_or_else(|| repo.path());
                return Err(git2::Error::new(
                    ErrorCode::NotFastForward,
                    ErrorClass::Repository,
                    format!(
                        "本地分支 {} 與遠端已分叉且包含本地提交 (HEAD: {}, origin/{}: {}), 拒絕自動覆蓋: {}",
                        remote_branch,
                        old_oid,
                        remote_branch,
                        target_oid,
                        workdir.display()
                    ),
                ));
            }
        } else if analysis.0.is_up_to_date() {
            if let Some(old_oid) = head_oid {
                if was_previously_on_remote(repo, remote_ref, old_oid) {
                    // 遠端分支強制回退至較早的祖先提交
                    reset_to_remote(repo, remote_branch, old_oid, target_oid)?;
                } else {
                    log::warn!(
                        "本地分支 {} 領先遠端提交 (HEAD: {}, origin/{}: {}), 保留本地提交",
                        remote_branch,
                        old_oid,
                        remote_branch,
                        target_oid
                    );
                }
            }
        }
        Ok(())
    }

    pub fn fetch(
        repo_path: &Path,
        remote_name: &str,
        proxy: Option<&str>,
        cb: Option<&Arc<dyn 下載進度回調>>,
    ) -> Result<(), git2::Error> {
        ensure_curl_transport(proxy)?;
        let repo = Repository::open(repo_path)?;
        let mut remote = repo.find_remote(remote_name)?;
        // 傳入空切片 &[] 以使用 origin 配置的默認 refspec (+refs/heads/*:refs/remotes/origin/*),
        // 一次拉取所有既有遠端分支的更新以及遠端後來新增的分支.
        do_fetch(&[], &mut remote, proxy, cb)?;
        Ok(())
    }

    /// 解析代碼庫配置的默認分支名稱
    fn resolve_default_branch(repo: &Repository) -> Result<String, git2::Error> {
        // 1. 優先讀取克隆自遠端時記錄的 refs/remotes/origin/HEAD 符號引用
        if let Ok(origin_head) = repo.find_reference("refs/remotes/origin/HEAD") {
            if let Some(sym) = origin_head.symbolic_target() {
                if let Some(branch) = sym.strip_prefix("refs/remotes/origin/") {
                    return Ok(branch.to_string());
                }
            }
        }

        // 2. 若倉庫配置了 remote.origin.gh-resolved 或 branch.<name>.remote, 或檢查 origin 下唯一的默認分支
        for candidate in ["main", "master"] {
            if repo
                .find_reference(&format!("refs/remotes/origin/{}", candidate))
                .is_ok()
            {
                return Ok(candidate.to_string());
            }
        }

        // 3. 本地初始化倉庫 (無遠端 origin 時) 檢查本地配置或本地分支
        if let Ok(cfg) = repo.config() {
            if let Ok(default_branch) = cfg.get_string("init.defaultBranch") {
                if repo
                    .find_reference(&format!("refs/heads/{}", default_branch))
                    .is_ok()
                {
                    return Ok(default_branch);
                }
            }
        }
        for candidate in ["main", "master"] {
            if repo
                .find_reference(&format!("refs/heads/{}", candidate))
                .is_ok()
            {
                return Ok(candidate.to_string());
            }
        }
        if let Ok(head) = repo.head() {
            if let Some(name) = head.shorthand() {
                return Ok(name.to_string());
            }
        }

        Err(git2::Error::new(
            ErrorCode::NotFound,
            ErrorClass::Reference,
            "無法確定代碼庫的默認分支",
        ))
    }

    pub fn checkout_branch(repo_path: &Path, branch: Option<&str>) -> Result<(), git2::Error> {
        let repo = Repository::open(repo_path)?;
        let target_branch = match branch {
            Some(b) => b.to_string(),
            None => resolve_default_branch(&repo)?,
        };

        let local_ref = format!("refs/heads/{}", target_branch);
        let remote_ref = format!("refs/remotes/origin/{}", target_branch);

        // 若遠端跟蹤分支存在 (包含新克隆或剛 pull 拉取的新增分支), 同步並更新本地分支
        if let Ok(remote_reference) = repo.find_reference(&remote_ref) {
            let fetch_commit = repo.reference_to_annotated_commit(&remote_reference)?;
            if repo.find_reference(&local_ref).is_ok() {
                let head = repo.head().ok();
                let on_target_branch =
                    head.as_ref().and_then(|h| h.name()) == Some(local_ref.as_str());
                let already_up_to_date = on_target_branch
                    && head.as_ref().and_then(|h| h.target()) == Some(fetch_commit.id());
                if !already_up_to_date {
                    if !on_target_branch {
                        let local_obj = repo.revparse_single(&local_ref)?;
                        checkout_tree_safely(&repo, &local_obj)?;
                        repo.set_head(&local_ref)?;
                    }
                    do_merge(&repo, &target_branch, &remote_ref, fetch_commit)?;
                }
            } else {
                let target_obj = repo.find_object(fetch_commit.id(), None)?;
                checkout_tree_safely(&repo, &target_obj)?;
                repo.reference(
                    &local_ref,
                    fetch_commit.id(),
                    true,
                    &format!("Checkout remote branch {}", target_branch),
                )?;
                repo.set_head(&local_ref)?;
            }
        } else if repo.find_reference(&local_ref).is_ok() {
            // 無遠端跟蹤分支但存在本地分支 (例如本地測試倉庫)
            let on_target_branch = repo
                .head()
                .ok()
                .and_then(|h| h.name().map(str::to_string))
                .as_deref()
                == Some(local_ref.as_str());
            if !on_target_branch {
                let local_obj = repo.revparse_single(&local_ref)?;
                checkout_tree_safely(&repo, &local_obj)?;
                repo.set_head(&local_ref)?;
            }
        } else if let Ok(tag_ref) = repo.find_reference(&format!("refs/tags/{}", target_branch)) {
            let commit = tag_ref.peel_to_commit()?;
            let already_on_tag = repo.head_detached().unwrap_or(false)
                && repo.head().ok().and_then(|h| h.target()) == Some(commit.id());
            if !already_on_tag {
                checkout_tree_safely(&repo, commit.as_object())?;
                repo.set_head_detached(commit.id())?;
            }
        } else {
            return Err(git2::Error::new(
                ErrorCode::NotFound,
                ErrorClass::Reference,
                format!("在代碼庫中找不到目標分支或標籤: {}", target_branch),
            ));
        }

        // 校驗當前檢出的 HEAD 是否與目標分支匹配
        let head = repo.head()?;
        if !repo.head_detached()? && head.name() != Some(local_ref.as_str()) {
            return Err(git2::Error::new(
                ErrorCode::InvalidSpec,
                ErrorClass::Reference,
                format!(
                    "檢出分支後 HEAD ({:?}) 與目標分支 ({}) 不匹配",
                    head.name(),
                    local_ref
                ),
            ));
        }

        Ok(())
    }

    pub fn update_submodules(
        repo_path: &Path,
        proxy: Option<&str>,
        cb: Option<&Arc<dyn 下載進度回調>>,
    ) -> Result<(), git2::Error> {
        ensure_curl_transport(proxy)?;
        let repo = Repository::open(repo_path)?;
        recurse_submodules(&repo, proxy, cb)
    }

    /// 遞歸轉進嵌套的子模塊 (`--recurse-submodules`)
    fn recurse_submodules(
        repo: &Repository,
        proxy: Option<&str>,
        cb: Option<&Arc<dyn 下載進度回調>>,
    ) -> Result<(), git2::Error> {
        for mut sm in repo.submodules()? {
            let name = sm.name().unwrap_or("<unnamed>").to_string();
            log::info!("更新子模塊: {}", name);

            let (_guard, fo, co) =
                create_progress_and_opts(&format!("正在更新子模塊 {}", name), proxy, cb);
            let mut opts = SubmoduleUpdateOptions::new();
            opts.fetch(fo).checkout(co);

            // 防範子模塊網址變更
            if sm.url().is_some() {
                sm.sync()?;
            }

            let 首次初始化 = sm.open().is_err();
            // `init = true` 等價於 `git submodule update --init`
            sm.update(true, Some(&mut opts))?;

            if 首次初始化 {
                let 原啓用自動換行 = sm
                    .open()
                    .ok()
                    .and_then(|r| r.config().ok())
                    .and_then(|c| c.get_bool("core.autocrlf").ok())
                    .unwrap_or(false);
                if let Ok(sub_repo) = sm.open() {
                    禁用倉庫自動換行轉換(&sub_repo);
                }
                if 原啓用自動換行 {
                    // 僅在先前受全局 core.autocrlf=true 影響時, 按原始換行符重新檢出子模塊文件
                    // 先 clear() 丟棄舊 stat 緩存, 再 read_tree() 完整恢復全部文件與嵌套子模塊 gitlink
                    if let Ok(fresh_repo) = sm.open() {
                        if let Ok(head_tree) = fresh_repo.head().and_then(|h| h.peel_to_tree()) {
                            if let Ok(mut idx) = fresh_repo.index() {
                                if idx.clear().is_ok()
                                    && idx.read_tree(&head_tree).is_ok()
                                    && idx.write().is_ok()
                                {
                                    let mut force_co = CheckoutBuilder::new();
                                    force_co.force();
                                    let _ = fresh_repo.checkout_head(Some(&mut force_co));
                                }
                            }
                        }
                    }
                }
            }

            if let Ok(sub_repo) = sm.open() {
                recurse_submodules(&sub_repo, proxy, cb)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};
    use std::fs;

    #[ignore]
    #[test]
    fn 測試搬運倉庫() -> Result<(), Box<dyn std::error::Error>> {
        let tmp_dir = tempfile::tempdir()?;
        let 本地測試路徑 = tmp_dir.path().join("test-clone");
        搬運倉庫(
            &配方包 {
                配方: 配方名片 {
                    方家: "lotem".to_string(),
                    名字: "rime-cli".to_string(),
                    版本: None,
                },
                倉庫域名: None,
            },
            &本地測試路徑,
            None,
        )?;
        Ok(())
    }

    #[test]
    fn 測試克隆與拉取_全分支與默認分支及新增分支() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let 遠端路徑 = tmp_dir.path().join("upstream");
        let 本地路徑 = tmp_dir.path().join("local");
        fs::create_dir_all(&遠端路徑).unwrap();

        // 1. 建立模擬遠端倉庫, 將默認分支設爲 "plum" (非 master), 並同時建立 "hant" 分支
        let upstream = git2::Repository::init(&遠端路徑).unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();

        fs::write(遠端路徑.join("default.yaml"), "v1\n").unwrap();
        let mut index = upstream.index().unwrap();
        index.add_path(Path::new("default.yaml")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = upstream.find_tree(tree_id).unwrap();
        let plum_commit_id = upstream
            .commit(Some("refs/heads/plum"), &sig, &sig, "init plum", &tree, &[])
            .unwrap();
        let plum_commit = upstream.find_commit(plum_commit_id).unwrap();
        upstream.set_head("refs/heads/plum").unwrap();

        // 在遠端建立 hant 分支
        upstream.branch("hant", &plum_commit, false).unwrap();
        upstream.set_head("refs/heads/hant").unwrap();
        fs::write(遠端路徑.join("hant.gram"), "hant-model\n").unwrap();
        let mut index = upstream.index().unwrap();
        index.add_path(Path::new("hant.gram")).unwrap();
        index.write().unwrap();
        let hant_tree_id = index.write_tree().unwrap();
        let hant_tree = upstream.find_tree(hant_tree_id).unwrap();
        upstream
            .commit(
                Some("refs/heads/hant"),
                &sig,
                &sig,
                "add hant",
                &hant_tree,
                &[&plum_commit],
            )
            .unwrap();
        // 將遠端 HEAD 設回配置的默認分支 refs/heads/plum
        upstream.set_head("refs/heads/plum").unwrap();

        // 2. 單次 clone, 驗證同時拉取了所有分支並保留了遠端默認分支信息, 且本地已禁用 autocrlf
        let 遠端網址 = 遠端路徑.to_str().unwrap();
        assert_ok!(git::clone(遠端網址, &本地路徑, None, None));
        let cloned_repo = git2::Repository::open(&本地路徑).unwrap();
        assert!(!cloned_repo
            .config()
            .unwrap()
            .get_bool("core.autocrlf")
            .unwrap());
        drop(cloned_repo);
        assert_ok!(檢出倉庫分支(&本地路徑, Some("hant")));
        assert!(本地路徑.join("hant.gram").exists());

        // 未指定 @ 分支時, 應自動檢出遠端配置的默認分支 "plum"
        assert_ok!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "v1\n"
        );
        assert!(!本地路徑.join("hant.gram").exists());

        // 3. 在遠端更新默認分支 "plum", 並新增一個此前不存在的 "hans" 分支
        upstream
            .checkout_head(Some(git2::build::CheckoutBuilder::default().force()))
            .unwrap();
        fs::write(遠端路徑.join("default.yaml"), "v2\n").unwrap();
        let mut index = upstream.index().unwrap();
        index.add_path(Path::new("default.yaml")).unwrap();
        index.write().unwrap();
        let plum_v2_tree_id = index.write_tree().unwrap();
        let plum_v2_tree = upstream.find_tree(plum_v2_tree_id).unwrap();
        let plum_v2_commit_id = upstream
            .commit(
                Some("refs/heads/plum"),
                &sig,
                &sig,
                "update plum v2",
                &plum_v2_tree,
                &[&plum_commit],
            )
            .unwrap();
        let plum_v2_commit = upstream.find_commit(plum_v2_commit_id).unwrap();

        upstream.branch("hans", &plum_v2_commit, false).unwrap();
        upstream.set_head("refs/heads/hans").unwrap();
        fs::write(遠端路徑.join("hans.gram"), "hans-model\n").unwrap();
        let mut index = upstream.index().unwrap();
        index.add_path(Path::new("hans.gram")).unwrap();
        index.write().unwrap();
        let hans_tree_id = index.write_tree().unwrap();
        let hans_tree = upstream.find_tree(hans_tree_id).unwrap();
        upstream
            .commit(
                Some("refs/heads/hans"),
                &sig,
                &sig,
                "add hans",
                &hans_tree,
                &[&plum_v2_commit],
            )
            .unwrap();
        upstream.set_head("refs/heads/plum").unwrap();

        // 4. 執行單次同步既存倉庫 (git::fetch), 驗證:
        //    (a) 默認分支 "plum" 快進至 v2
        //    (b) 遠端後來新增的 "hans" 分支成功拉取並可檢出
        //    (c) 不存在的分支返回錯誤
        assert_ok!(同步既存倉庫(&本地路徑, None));

        assert_ok!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "v2\n"
        );

        assert_ok!(檢出倉庫分支(&本地路徑, Some("hans")));
        assert!(本地路徑.join("hans.gram").exists());

        assert_err!(檢出倉庫分支(&本地路徑, Some("nonexistent-branch")));
    }

    fn 提交文件(
        repo: &git2::Repository,
        branch_ref: &str,
        files: &[(&str, &str)],
        message: &str,
        parents: &[&git2::Commit],
    ) -> git2::Oid {
        let workdir = repo.workdir().unwrap();
        let mut index = repo.index().unwrap();
        for (name, content) in files {
            fs::write(workdir.join(name), content).unwrap();
            index.add_path(Path::new(name)).unwrap();
        }
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        repo.commit(Some(branch_ref), &sig, &sig, message, &tree, parents)
            .unwrap()
    }

    #[test]
    fn 測試遠端強推改寫歷史_乾淨工作區自動重置() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let 遠端路徑 = tmp_dir.path().join("upstream");
        let 本地路徑 = tmp_dir.path().join("local");
        fs::create_dir_all(&遠端路徑).unwrap();

        let upstream = git2::Repository::init(&遠端路徑).unwrap();
        let c1_id = 提交文件(
            &upstream,
            "refs/heads/main",
            &[("default.yaml", "v1\n")],
            "v1",
            &[],
        );
        upstream.set_head("refs/heads/main").unwrap();
        let c1 = upstream.find_commit(c1_id).unwrap();
        let _c2_id = 提交文件(
            &upstream,
            "refs/heads/main",
            &[("default.yaml", "v2\n")],
            "v2",
            &[&c1],
        );

        let 遠端網址 = 遠端路徑.to_str().unwrap();
        assert_ok!(git::clone(遠端網址, &本地路徑, None, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "v2\n"
        );

        // 1. 模擬遠端 force-push 改寫歷史: v1 -> v2_rewritten (與原 v2 分叉)
        upstream
            .reset(c1.as_object(), git2::ResetType::Hard, None)
            .unwrap();
        let c2_rewritten_id = 提交文件(
            &upstream,
            "refs/heads/main",
            &[("default.yaml", "v2-rewritten\n")],
            "v2 rewritten",
            &[&c1],
        );

        assert_ok!(同步既存倉庫(&本地路徑, None));
        assert_ok!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "v2-rewritten\n"
        );
        let local_repo = git2::Repository::open(&本地路徑).unwrap();
        assert_eq!(local_repo.head().unwrap().target(), Some(c2_rewritten_id));

        // 2. 模擬遠端 force-push 強制回退至祖先提交 v1
        upstream
            .reset(c1.as_object(), git2::ResetType::Hard, None)
            .unwrap();

        assert_ok!(同步既存倉庫(&本地路徑, None));
        assert_ok!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "v1\n"
        );
        assert_eq!(local_repo.head().unwrap().target(), Some(c1_id));
    }

    #[test]
    fn 測試髒工作區防護_拒絕覆蓋未提交修改與同名未追蹤文件() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let 遠端路徑 = tmp_dir.path().join("upstream");
        let 本地路徑 = tmp_dir.path().join("local");
        fs::create_dir_all(&遠端路徑).unwrap();

        let upstream = git2::Repository::init(&遠端路徑).unwrap();
        let c1_id = 提交文件(
            &upstream,
            "refs/heads/main",
            &[("default.yaml", "v1\n")],
            "v1",
            &[],
        );
        upstream.set_head("refs/heads/main").unwrap();
        let c1 = upstream.find_commit(c1_id).unwrap();

        let 遠端網址 = 遠端路徑.to_str().unwrap();
        assert_ok!(git::clone(遠端網址, &本地路徑, None, None));

        // 遠端新增提交 v2 並加入 extra.yaml
        let c2_id = 提交文件(
            &upstream,
            "refs/heads/main",
            &[("default.yaml", "v2\n"), ("extra.yaml", "upstream-extra\n")],
            "v2",
            &[&c1],
        );

        // (a) 本地修改已追蹤文件 default.yaml, 應拒絕快進並保護改動
        fs::write(本地路徑.join("default.yaml"), "my-dirty-edit\n").unwrap();
        assert_ok!(同步既存倉庫(&本地路徑, None));
        assert_err!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "my-dirty-edit\n"
        );
        let local_repo = git2::Repository::open(&本地路徑).unwrap();
        assert_eq!(local_repo.head().unwrap().target(), Some(c1_id));

        // 遠端進一步 force-push 改寫爲 v3, 本地依然髒時同樣必須拒絕重置
        upstream
            .reset(c1.as_object(), git2::ResetType::Hard, None)
            .unwrap();
        let c3_id = 提交文件(
            &upstream,
            "refs/heads/main",
            &[
                ("default.yaml", "v3\n"),
                ("extra.yaml", "upstream-extra-v3\n"),
            ],
            "v3",
            &[&c1],
        );
        assert_ne!(c2_id, c3_id);
        assert_ok!(同步既存倉庫(&本地路徑, None));
        assert_err!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "my-dirty-edit\n"
        );

        // (b) 還原已追蹤文件, 但留下與遠端新增文件同名的未追蹤文件 extra.yaml, 應由 safe 檢出攔截
        fs::write(本地路徑.join("default.yaml"), "v1\n").unwrap();
        fs::write(本地路徑.join("extra.yaml"), "my-untracked-file\n").unwrap();
        assert_err!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("extra.yaml")).unwrap(),
            "my-untracked-file\n"
        );
        assert_eq!(local_repo.head().unwrap().target(), Some(c1_id));

        // (c) 清理衝突文件後, 再次檢出應成功更新至 v3
        fs::remove_file(本地路徑.join("extra.yaml")).unwrap();
        assert_ok!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "v3\n"
        );
        assert_eq!(
            fs::read_to_string(本地路徑.join("extra.yaml")).unwrap(),
            "upstream-extra-v3\n"
        );
        assert_eq!(local_repo.head().unwrap().target(), Some(c3_id));
    }

    #[test]
    fn 測試本地提交防護_分叉拒絕覆蓋且領先予以保留() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let 遠端路徑 = tmp_dir.path().join("upstream");
        let 本地路徑 = tmp_dir.path().join("local");
        fs::create_dir_all(&遠端路徑).unwrap();

        let upstream = git2::Repository::init(&遠端路徑).unwrap();
        let c1_id = 提交文件(
            &upstream,
            "refs/heads/main",
            &[("default.yaml", "v1\n")],
            "v1",
            &[],
        );
        upstream.set_head("refs/heads/main").unwrap();
        let c1 = upstream.find_commit(c1_id).unwrap();

        let 遠端網址 = 遠端路徑.to_str().unwrap();
        assert_ok!(git::clone(遠端網址, &本地路徑, None, None));

        // 用家在本地倉庫自行提交改動 local_commit
        let local_repo = git2::Repository::open(&本地路徑).unwrap();
        let local_c1 = local_repo.find_commit(c1_id).unwrap();
        let local_commit_id = 提交文件(
            &local_repo,
            "refs/heads/main",
            &[("default.yaml", "local-commit\n")],
            "local fix",
            &[&local_c1],
        );

        // (a) 遠端未前進時 (本地領先), 應保留本地提交而非重置回 v1
        assert_ok!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(local_repo.head().unwrap().target(), Some(local_commit_id));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "local-commit\n"
        );

        // (b) 遠端推進至 v2 與本地提交分叉時, 應報錯拒絕自動覆蓋本地提交
        let _c2_id = 提交文件(
            &upstream,
            "refs/heads/main",
            &[("default.yaml", "v2\n")],
            "v2",
            &[&c1],
        );
        assert_ok!(同步既存倉庫(&本地路徑, None));
        assert_err!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(local_repo.head().unwrap().target(), Some(local_commit_id));
        assert_eq!(
            fs::read_to_string(本地路徑.join("default.yaml")).unwrap(),
            "local-commit\n"
        );
    }

    /// 爲上游倉庫註冊並提交一個指向本地路徑的子模塊, 返回新提交的 Oid
    fn 添加並提交子模塊(
        parent: &git2::Repository,
        branch_ref: &str,
        sub_url: &str,
        sub_path: &str,
        message: &str,
    ) -> git2::Oid {
        let mut sm = parent
            .submodule(sub_url, Path::new(sub_path), true)
            .unwrap();
        sm.clone(None).unwrap();
        sm.add_to_index(true).unwrap();
        sm.add_finalize().unwrap();

        let parent_commit = parent.head().unwrap().peel_to_commit().unwrap();
        let mut index = parent.index().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = parent.find_tree(tree_id).unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        parent
            .commit(
                Some(branch_ref),
                &sig,
                &sig,
                message,
                &tree,
                &[&parent_commit],
            )
            .unwrap()
    }

    /// 將上游倉庫內既有子模塊推進至其遠端最新提交, 並於父倉庫提交新的 gitlink
    fn 推進並提交子模塊(
        parent: &git2::Repository,
        branch_ref: &str,
        sub_name: &str,
        target_oid: git2::Oid,
        message: &str,
    ) -> git2::Oid {
        let mut sm = parent.find_submodule(sub_name).unwrap();
        {
            let sub_repo = sm.open().unwrap();
            let mut remote = sub_repo.find_remote("origin").unwrap();
            remote.fetch(&[] as &[&str], None, None).unwrap();
            let target_obj = sub_repo.find_object(target_oid, None).unwrap();
            sub_repo
                .reset(&target_obj, git2::ResetType::Hard, None)
                .unwrap();
        }
        sm.add_to_index(true).unwrap();

        let parent_commit = parent.head().unwrap().peel_to_commit().unwrap();
        let mut index = parent.index().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = parent.find_tree(tree_id).unwrap();
        let sig = git2::Signature::now("Test", "test@example.com").unwrap();
        parent
            .commit(
                Some(branch_ref),
                &sig,
                &sig,
                message,
                &tree,
                &[&parent_commit],
            )
            .unwrap()
    }

    #[test]
    fn 測試遞歸更新子模塊_首次克隆與上游推進及髒工作區防護() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let 孫倉路徑 = tmp_dir.path().join("grandchild");
        let 子倉路徑 = tmp_dir.path().join("child");
        let 父倉路徑 = tmp_dir.path().join("parent");
        let 本地路徑 = tmp_dir.path().join("local");
        fs::create_dir_all(&孫倉路徑).unwrap();
        fs::create_dir_all(&子倉路徑).unwrap();
        fs::create_dir_all(&父倉路徑).unwrap();

        // 1. 建立三層嵌套上游倉庫: parent -> sub_child (child) -> sub_nested (grandchild)
        let grandchild = git2::Repository::init(&孫倉路徑).unwrap();
        let gc_v1_id = 提交文件(
            &grandchild,
            "refs/heads/main",
            &[("nested.yaml", "grandchild-v1\n")],
            "grandchild v1",
            &[],
        );
        grandchild.set_head("refs/heads/main").unwrap();

        let child = git2::Repository::init(&子倉路徑).unwrap();
        提交文件(
            &child,
            "refs/heads/main",
            &[("child.yaml", "child-v1\n")],
            "child v1",
            &[],
        );
        child.set_head("refs/heads/main").unwrap();
        添加並提交子模塊(
            &child,
            "refs/heads/main",
            孫倉路徑.to_str().unwrap(),
            "sub_nested",
            "add sub_nested",
        );

        let parent = git2::Repository::init(&父倉路徑).unwrap();
        提交文件(
            &parent,
            "refs/heads/main",
            &[("parent.yaml", "parent-v1\n")],
            "parent v1",
            &[],
        );
        parent.set_head("refs/heads/main").unwrap();
        添加並提交子模塊(
            &parent,
            "refs/heads/main",
            子倉路徑.to_str().unwrap(),
            "sub_child",
            "add sub_child",
        );

        // 2. 首次克隆並檢出, 執行遞歸子模塊更新, 驗證兩層子模塊均初始化並檢出到位
        assert_ok!(git::clone(
            父倉路徑.to_str().unwrap(),
            &本地路徑,
            None,
            None
        ));
        assert_ok!(檢出倉庫分支(&本地路徑, None));
        assert_ok!(更新子模塊(&本地路徑, None));

        assert_eq!(
            fs::read_to_string(本地路徑.join("parent.yaml")).unwrap(),
            "parent-v1\n"
        );
        assert_eq!(
            fs::read_to_string(本地路徑.join("sub_child/child.yaml")).unwrap(),
            "child-v1\n"
        );
        assert_eq!(
            fs::read_to_string(本地路徑.join("sub_child/sub_nested/nested.yaml")).unwrap(),
            "grandchild-v1\n"
        );

        // 3. 上游推進孫倉至 v2, 子倉跟進孫倉並更新 child.yaml, 父倉跟進子倉
        let gc_v1 = grandchild.find_commit(gc_v1_id).unwrap();
        let gc_v2_id = 提交文件(
            &grandchild,
            "refs/heads/main",
            &[("nested.yaml", "grandchild-v2\n")],
            "grandchild v2",
            &[&gc_v1],
        );

        let child_head = child.head().unwrap().peel_to_commit().unwrap();
        提交文件(
            &child,
            "refs/heads/main",
            &[("child.yaml", "child-v2\n")],
            "child v2",
            &[&child_head],
        );
        let child_v2_id = 推進並提交子模塊(
            &child,
            "refs/heads/main",
            "sub_nested",
            gc_v2_id,
            "bump sub_nested to v2",
        );
        推進並提交子模塊(
            &parent,
            "refs/heads/main",
            "sub_child",
            child_v2_id,
            "bump sub_child to v2",
        );

        // 4. 完整執行拉取 -> 檢出 -> 更新子模塊, 驗證兩層子模塊均平滑推進至 v2
        assert_ok!(同步既存倉庫(&本地路徑, None));
        assert_ok!(檢出倉庫分支(&本地路徑, None));
        assert_ok!(更新子模塊(&本地路徑, None));

        assert_eq!(
            fs::read_to_string(本地路徑.join("sub_child/child.yaml")).unwrap(),
            "child-v2\n"
        );
        assert_eq!(
            fs::read_to_string(本地路徑.join("sub_child/sub_nested/nested.yaml")).unwrap(),
            "grandchild-v2\n"
        );

        // 5. 冪等性驗證: 再次同步與更新不報錯, 確認工作區保持乾淨
        assert_ok!(同步既存倉庫(&本地路徑, None));
        assert_ok!(檢出倉庫分支(&本地路徑, None));
        assert_ok!(更新子模塊(&本地路徑, None));

        // 6. 髒子模塊防護: 上游推進子倉至 v3, 本地修改子模塊文件應被攔截而不覆蓋
        let child_v2 = child.find_commit(child_v2_id).unwrap();
        let child_v3_id = 提交文件(
            &child,
            "refs/heads/main",
            &[("child.yaml", "child-v3\n")],
            "child v3",
            &[&child_v2],
        );
        推進並提交子模塊(
            &parent,
            "refs/heads/main",
            "sub_child",
            child_v3_id,
            "bump sub_child to v3",
        );

        fs::write(本地路徑.join("sub_child/child.yaml"), "dirty-sub-edit\n").unwrap();
        assert_ok!(同步既存倉庫(&本地路徑, None));
        assert_err!(檢出倉庫分支(&本地路徑, None));
        assert_eq!(
            fs::read_to_string(本地路徑.join("sub_child/child.yaml")).unwrap(),
            "dirty-sub-edit\n"
        );
    }

    #[test]
    fn 測試下載進度回調_收到開始與完成事件() {
        use std::sync::Mutex;

        let tmp_dir = tempfile::tempdir().unwrap();
        let 遠端路徑 = tmp_dir.path().join("upstream");
        let 本地路徑 = tmp_dir.path().join("local");

        let upstream = git2::Repository::init(&遠端路徑).unwrap();
        提交文件(
            &upstream,
            "refs/heads/main",
            &[("test.yaml", "v1\n")],
            "init",
            &[],
        );
        upstream.set_head("refs/heads/main").unwrap();

        let 事件列表 = Arc::new(Mutex::new(Vec::<下載階段>::new()));
        let 記錄器 = Arc::clone(&事件列表);
        let 回調: Arc<dyn 下載進度回調> = Arc::new(move |進度: &下載進度| {
            記錄器.lock().unwrap().push(進度.階段);
        });

        assert_ok!(git::clone(
            遠端路徑.to_str().unwrap(),
            &本地路徑,
            None,
            Some(&回調)
        ));
        let 階段記錄 = 事件列表.lock().unwrap();
        assert_eq!(階段記錄.first().copied(), Some(下載階段::開始));
        assert_eq!(階段記錄.last().copied(), Some(下載階段::完成));
    }
}
