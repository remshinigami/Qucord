//! Qucord updates: the app asks GitHub for its latest release, downloads the
//! new `qucord.exe` from it, swaps it in place of the running program and
//! restarts. Login, settings, plugins and themes live in Qucord's config and
//! credential store, not in the program file, so they all carry over.
//!
//! On Windows a running program can't be overwritten, but it can be renamed
//! aside (`qucord.old.exe` beside it): the new build takes its name, the old
//! file is removed on the next start.
//!
//! A minute after it starts, and every six hours after that, Qucord checks
//! GitHub when automatic updates are on (Settings → Update, default on):
//! a newer version is downloaded in the background and the title bar shows
//! the green "Update Ready!" button, which restarts into it. Settings →
//! Update checks on demand, shows what changed and updates with one click;
//! that download restarts Qucord by itself when it's done.
//!
//! Only a copy that can write beside itself (a `qucord.exe` in a writable
//! folder) updates itself. One that can't only says when a new version is
//! out and opens its release page. Development builds never check.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The latest published (not draft, not pre-release) release.
const LATEST: &str = "https://api.github.com/repos/remshinigami/Qucord/releases/latest";
/// The newest published releases, betas included (for "Get beta updates").
const RECENT: &str = "https://api.github.com/repos/remshinigami/Qucord/releases?per_page=20";
/// The public page that redirects to the latest release's tag: read when the
/// API's allowance (60 an hour per address without a login) is used up, and
/// opened by the button of a copy that doesn't update itself.
pub const LATEST_PAGE: &str = "https://github.com/remshinigami/Qucord/releases/latest";
/// Where downloads come from (nothing else is installed).
const DOWNLOADS: &str = "https://github.com/remshinigami/Qucord/releases/download/";
pub const RELEASES_PAGE: &str = "https://github.com/remshinigami/Qucord/releases";
/// Qucord's GitHub page (Settings → About → Star on GitHub).
pub const REPO_PAGE: &str = "https://github.com/remshinigami/Qucord";
const FIRST_CHECK: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// The program a release ships, and the name it updates itself with.
#[cfg(windows)]
const EXE: &str = "qucord.exe";
/// What the running program is renamed to while the new build takes its place.
#[cfg(windows)]
const OLD: &str = "qucord.old.exe";

#[derive(Clone, PartialEq)]
pub enum Status {
    /// Not checked yet.
    Idle,
    Checking,
    /// Nothing newer, as of then.
    UpToDate(chrono::DateTime<chrono::Local>),
    Downloading { version: String, done: u64, total: u64 },
    Installing(String),
    /// Installed: Qucord starts as this version from now on.
    Ready(String),
    /// Out, for a copy that doesn't update itself: it's on the release page.
    Available(String),
    /// Out, found by "Check for updates": downloaded once you say so.
    Found(String),
    Failed(String),
}

impl Status {
    /// Checking, downloading or installing.
    pub fn busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Downloading { .. } | Self::Installing(_))
    }
}

/// What the checking thread is asked for.
#[derive(Clone, Copy, PartialEq)]
enum Ask {
    /// Is there a newer version? (An installed copy then waits for you, see
    /// [`Status::Found`].)
    Look,
    /// Download and install it if there is one, in the background.
    Install,
    /// Download and install it if there is one, then restart into it.
    UpdateNow,
}

pub struct Updater {
    status: Arc<Mutex<Status>>,
    /// Release notes fetched from GitHub: (version, body). The Update page
    /// shows them for the version it offers.
    notes: Arc<Mutex<Vec<(String, String)>>>,
    /// Set when an update was installed from the Update page: the app
    /// restarts into it on its next frame (see `take_restart`).
    restart: Arc<AtomicBool>,
    enabled: bool,
    /// "Get beta updates".
    beta: bool,
    check_now: Sender<Ask>,
    /// The program that updates itself; None for a copy that can't replace
    /// itself (it only says when a new version is out).
    exe: Option<PathBuf>,
    /// What the checking thread starts with, until it runs (see `spawn`).
    unstarted: Option<(Receiver<Ask>, eframe::egui::Context, String, Duration)>,
}

impl Updater {
    /// Start checking in the background (see the module's notes). None for
    /// a development build that wasn't installed.
    pub fn start(ctx: &eframe::egui::Context) -> Option<Self> {
        // Dev aid (`QUCORD_DEV_UPDATE_FROM=<version>`): a development build
        // acts as the installed copy at that version, checking right away,
        // so an update can be tried from start to end.
        let pretend = crate::diagnostics::dev_var("QUCORD_DEV_UPDATE_FROM").ok();
        if cfg!(debug_assertions) && pretend.is_none() {
            return None;
        }
        let exe = target_exe();
        let first = if pretend.is_some() { Duration::from_secs(5) } else { FIRST_CHECK };
        let version = pretend.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
        let (check_now, wake) = std::sync::mpsc::channel();
        let enabled = enabled();
        let mut updater = Self {
            status: Arc::new(Mutex::new(Status::Idle)),
            notes: Arc::new(Mutex::new(Vec::new())),
            restart: Arc::new(AtomicBool::new(false)),
            enabled,
            beta: betas_on(),
            check_now,
            exe,
            unstarted: Some((wake, ctx.clone(), version, first)),
        };
        updater.spawn();
        Some(updater)
    }

    /// Start the checking thread (once).
    fn spawn(&mut self) {
        let Some((wake, ctx, version, first)) = self.unstarted.take() else { return };
        let (status, notes, restart, exe) = (self.status.clone(), self.notes.clone(), self.restart.clone(), self.exe.clone());
        if let Err(e) = std::thread::Builder::new().name("updater".into()).spawn(move || run(&status, &notes, &restart, &wake, &ctx, exe, version, first)) {
            log::warn!("updater: couldn't start ({e})");
        }
    }

    /// Whether new versions install themselves (a copy that can write beside
    /// itself), or are only announced.
    pub fn installs(&self) -> bool {
        self.exe.is_some()
    }

    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or(Status::Idle)
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Turn automatic updates (or, for a copy that can't update itself,
    /// "Check for new versions") on or off. Turning them on checks right away.
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        set_enabled(on);
        log::info!("updater: automatic updates turned {}", if on { "on" } else { "off" });
        if on && !self.status().busy() {
            let _ = self.check_now.send(if self.exe.is_some() { Ask::Install } else { Ask::Look });
        }
    }

    pub fn beta(&self) -> bool {
        self.beta
    }

    /// Turn "Get beta updates" on or off. Turning it on looks right away.
    pub fn set_beta(&mut self, on: bool) {
        self.beta = on;
        write_switch(beta_file(), on);
        log::info!("updater: beta updates turned {}", if on { "on" } else { "off" });
        if on && !self.status().busy() {
            let _ = self.check_now.send(if self.enabled && self.exe.is_some() { Ask::Install } else { Ask::Look });
        }
    }

    /// "Check for Updates": what it finds waits for your answer
    /// ([`Self::found`]). Works whether or not automatic updates are on.
    pub fn check_now(&self) {
        self.ask(Ask::Look);
    }

    /// "Update": download the version "Check for Updates" found and restart
    /// into it once it's in place.
    pub fn install_found(&self) {
        self.ask(Ask::UpdateNow);
    }

    fn ask(&self, what: Ask) {
        if !self.status().busy() {
            let _ = self.check_now.send(what);
        }
    }

    /// The version "Check for Updates" found, waiting for your answer.
    pub fn found(&self) -> Option<String> {
        match &*self.status.lock().ok()? {
            Status::Found(version) => Some(version.clone()),
            _ => None,
        }
    }

    /// The release notes GitHub sent for `version`, when they were fetched.
    pub fn release_notes(&self, version: &str) -> Option<String> {
        let notes = self.notes.lock().ok()?;
        notes.iter().find(|(v, _)| v == version).map(|(_, body)| body.clone())
    }

    /// Whether the Update page's download finished and Qucord should restart
    /// into the new version now. Cleared as it's read.
    pub fn take_restart(&self) -> bool {
        self.restart.swap(false, Ordering::SeqCst)
    }

    /// The title bar's button: Some(true) when an update is ready (or, for a
    /// copy that doesn't update itself, out), Some(false) while one is
    /// being fetched.
    pub fn title_bar_button(&self) -> Option<bool> {
        match &*self.status.lock().ok()? {
            Status::Ready(_) | Status::Available(_) => Some(true),
            Status::Downloading { .. } | Status::Installing(_) => Some(false),
            _ => None,
        }
    }

    /// The program to restart into (the new build, once one is ready).
    pub fn exe(&self) -> Option<PathBuf> {
        self.exe.clone()
    }
}

/// The program Qucord replaces and restarts into, when this copy can write
/// beside itself. Also the startup entry's path (autostart.rs).
pub fn installed_exe() -> Option<&'static Path> {
    static EXE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    EXE.get_or_init(target_exe).as_deref()
}

/// This copy's program, when it is a `qucord.exe` in a folder it may write to.
fn target_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if !cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        if !exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case(EXE)) {
            return None;
        }
        writable(exe.parent()?).then_some(exe)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Can files be made in `dir`?
fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".qucord-write-test-{}", std::process::id()));
    let ok = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Removes what the last update left behind: the old program it renamed
/// aside while the new one took its place.
fn clean_up(exe: &Path) {
    #[cfg(windows)]
    if let Some(dir) = exe.parent() {
        let _ = std::fs::remove_file(dir.join(OLD));
    }
    #[cfg(not(windows))]
    let _ = exe;
}

/// The background thread: `installed` is the running version, and the first
/// check comes after `first`.
fn run(status: &Mutex<Status>, notes: &Mutex<Vec<(String, String)>>, restart: &AtomicBool, wake: &Receiver<Ask>, ctx: &eframe::egui::Context, exe: Option<PathBuf>, mut installed: String, first: Duration) {
    let set = |s: Status| {
        if let Ok(mut current) = status.lock() {
            *current = s;
        }
        ctx.request_repaint();
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
    let Ok(client) = reqwest::Client::builder().timeout(Duration::from_secs(60)).user_agent("Qucord").build() else { return };
    if let Some(exe) = &exe {
        clean_up(exe);
    }
    let mut next = Instant::now() + first;
    loop {
        let asked = match wake.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(what) => Some(what),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if asked.is_none() {
            next = Instant::now() + EVERY;
            if !enabled() {
                continue;
            }
        }
        let ready = status.lock().ok().and_then(|s| if let Status::Ready(v) = &*s { Some(v.clone()) } else { None });
        let what = asked.unwrap_or(Ask::Install);
        set(Status::Checking);
        if what == Ask::Look {
            match runtime.block_on(latest(&client, betas_on())) {
                Ok((version, release)) => {
                    remember_notes(notes, &version, &release);
                    if newer(&version, &installed) {
                        log::info!("updater: Qucord {version} is out");
                        set(if exe.is_some() { Status::Found(version) } else { Status::Available(version) });
                    } else {
                        set(ready.map_or_else(|| Status::UpToDate(chrono::Local::now()), Status::Ready));
                    }
                }
                Err(e) => {
                    log::warn!("updater: {e}");
                    set(ready.map_or(Status::Failed(e), Status::Ready));
                }
            }
            continue;
        }
        if exe.is_none() {
            // Only look: nothing is put over a copy that can't replace itself.
            match runtime.block_on(latest(&client, betas_on())) {
                Ok((version, release)) => {
                    remember_notes(notes, &version, &release);
                    if newer(&version, &installed) {
                        set(Status::Available(version));
                    } else {
                        set(ready.map_or_else(|| Status::UpToDate(chrono::Local::now()), Status::Ready));
                    }
                }
                Err(e) => {
                    log::warn!("updater: {e}");
                    set(ready.map_or(Status::Failed(e), Status::Ready));
                }
            }
            continue;
        }
        match runtime.block_on(update(&client, exe.as_deref(), &installed, betas_on(), &set, notes)) {
            Ok(Some(version)) => {
                log::info!("updater: Qucord {version} is installed");
                installed = version.clone();
                set(Status::Ready(version));
                if what == Ask::UpdateNow {
                    restart.store(true, Ordering::SeqCst);
                    ctx.request_repaint();
                }
            }
            // (An update that is ready stays ready.)
            Ok(None) => set(ready.map_or_else(|| Status::UpToDate(chrono::Local::now()), Status::Ready)),
            Err(e) => {
                log::warn!("updater: {e}");
                set(ready.map_or(Status::Failed(e), Status::Ready));
            }
        }
    }
}

/// Keeps the release notes GitHub sent for `version` (the Update page shows
/// them instead of the built-in text while they're here).
fn remember_notes(notes: &Mutex<Vec<(String, String)>>, version: &str, release: &serde_json::Value) {
    let Some(body) = release["body"].as_str().filter(|b| !b.trim().is_empty()) else { return };
    if let Ok(mut list) = notes.lock() {
        list.retain(|(v, _)| v != version);
        list.push((version.to_string(), body.to_string()));
    }
}

/// The files a release is looked for on its page, when GitHub's API answer
/// isn't available: just the Windows build Qucord ships.
fn release_at(page: &str) -> Option<serde_json::Value> {
    let tag = page.strip_prefix(RELEASES_PAGE)?.strip_prefix("/tag/")?.split(['?', '#']).next().filter(|t| !t.is_empty() && !t.contains('/'))?;
    let name = "qucord.exe";
    let asset = serde_json::json!({ "name": name, "browser_download_url": format!("{DOWNLOADS}{tag}/{name}"), "size": 0 });
    Some(serde_json::json!({ "tag_name": tag, "body": "", "assets": [asset] }))
}

/// The latest release's version, and GitHub's description of it; with
/// `betas`, the newest version among the recent releases, a beta included.
async fn latest(client: &reqwest::Client, betas: bool) -> Result<(String, serde_json::Value), String> {
    let offline = |e: reqwest::Error| crate::i18n::trf("Couldn't reach GitHub ({e})", &[("e", &e)]);
    let no_version = || crate::i18n::tr("GitHub's answer had no version in it").to_string();
    let answer = client.get(if betas { RECENT } else { LATEST }).header("Accept", "application/vnd.github+json").send().await.map_err(offline)?;
    let release: serde_json::Value = if matches!(answer.status().as_u16(), 403 | 429) {
        // (The page only leads to the latest full release: a beta waits for
        // the next check.)
        log::info!("updater: GitHub's API allowance is used up, reading the release page instead");
        let page = client.get(LATEST_PAGE).send().await.and_then(|r| r.error_for_status()).map_err(offline)?;
        release_at(page.url().as_str()).ok_or_else(no_version)?
    } else if betas {
        newest(&answer.error_for_status().map_err(offline)?.json().await.map_err(offline)?).ok_or_else(no_version)?
    } else {
        answer.error_for_status().map_err(offline)?.json().await.map_err(offline)?
    };
    let version = release["tag_name"].as_str().map(|t| t.trim_start_matches('v').to_string()).ok_or_else(no_version)?;
    Ok((version, release))
}

/// The release with the highest version in GitHub's list of releases,
/// leaving out drafts.
fn newest(releases: &serde_json::Value) -> Option<serde_json::Value> {
    releases
        .as_array()?
        .iter()
        .filter(|r| r["draft"] != true)
        .filter_map(|r| Some((r["tag_name"].as_str()?.trim_start_matches('v'), r)))
        .max_by(|(a, _), (b, _)| compare_versions(a, b))
        .map(|(_, r)| r.clone())
}

/// A version's own release page.
pub fn release_page(version: &str) -> String {
    format!("{RELEASES_PAGE}/tag/v{version}")
}

/// Whether `url` is one of Qucord's release pages (its "is out" links).
pub fn is_release_page(url: &str) -> bool {
    url.strip_prefix(RELEASES_PAGE)
        .and_then(|rest| rest.strip_prefix("/tag/v"))
        .is_some_and(|v| !v.is_empty() && v.len() <= 40 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
}

/// Downloads the latest release (with `betas`, the newest beta or release) if
/// it is newer than `installed` and puts it in `exe`'s place: its version
/// when it did.
async fn update(client: &reqwest::Client, exe: Option<&Path>, installed: &str, betas: bool, set: &impl Fn(Status), notes: &Mutex<Vec<(String, String)>>) -> Result<Option<String>, String> {
    let (version, release) = latest(client, betas).await?;
    remember_notes(notes, &version, &release);
    if !newer(&version, installed) {
        return Ok(None);
    }
    let Some(exe) = exe else {
        return Err(crate::i18n::trf("Qucord {version} can't update itself here: download it from the releases page", &[("version", &version)]));
    };
    let name = "qucord.exe";
    let asset = |file: &str| {
        release["assets"].as_array().into_iter().flatten().find(|a| a["name"] == file).and_then(|a| Some((a["browser_download_url"].as_str()?.to_string(), a["size"].as_u64().unwrap_or(0))))
    };
    let Some((url, size)) = asset(name) else {
        return Err(crate::i18n::trf("Qucord {version} has no Windows build yet", &[("version", &version)]));
    };
    if !url.starts_with(DOWNLOADS) {
        return Err(crate::i18n::trf("Qucord {version}'s download isn't on Qucord's release page", &[("version", &version)]));
    }
    // A checksum beside the build is checked when the release has one.
    let failed = |e: reqwest::Error| crate::i18n::trf("Couldn't download Qucord {version} ({e})", &[("version", &version), ("e", &e)]);
    let expected = match asset("qucord.exe.sha256").map(|(u, _)| u).filter(|u| u.starts_with(DOWNLOADS)) {
        Some(sum_url) => {
            let sums = client.get(&sum_url).send().await.and_then(|r| r.error_for_status()).map_err(failed)?.text().await.map_err(failed)?;
            sums.split_whitespace().next().filter(|h| h.len() == 64).map(str::to_ascii_lowercase)
        }
        None => None,
    };

    log::info!("updater: downloading Qucord {version}");
    let work = work_dir().map_err(|e| crate::i18n::trf("Couldn't save the download ({e})", &[("e", &e)]))?;
    let file = work.join(name);
    let mut response = client.get(&url).timeout(Duration::from_secs(30 * 60)).send().await.and_then(|r| r.error_for_status()).map_err(failed)?;
    let total = response.content_length().unwrap_or(size);
    let downloaded = async {
        use sha2::Digest;
        use std::io::Write;
        let mut out = std::fs::File::create(&file).map_err(|e| crate::i18n::trf("Couldn't save the download ({e})", &[("e", &e)]))?;
        let mut hash = sha2::Sha256::new();
        let mut done = 0u64;
        let mut shown = u64::MAX;
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            out.write_all(&chunk).map_err(|e| crate::i18n::trf("Couldn't save the download ({e})", &[("e", &e)]))?;
            hash.update(&chunk);
            done += chunk.len() as u64;
            // (The page shows whole percents: no repaint for less.)
            let percent = done * 100 / total.max(1);
            if percent != shown {
                shown = percent;
                set(Status::Downloading { version: version.clone(), done, total });
            }
        }
        out.flush().map_err(|e| crate::i18n::trf("Couldn't save the download ({e})", &[("e", &e)]))?;
        if let Some(expected) = &expected {
            let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if &got != expected {
                return Err(crate::i18n::trf("Qucord {version}'s download was damaged (its checksum doesn't match)", &[("version", &version)]));
            }
        }
        Ok(())
    }
    .await;
    if let Err(e) = downloaded {
        let _ = std::fs::remove_dir_all(&work);
        return Err(e);
    }

    set(Status::Installing(version.clone()));
    log::info!("updater: installing Qucord {version}");
    let result = install_program(&file, exe, &version);
    let _ = std::fs::remove_dir_all(&work);
    result.map(|()| Some(version))
}

/// Copies the new program beside `exe`, moves the running one aside and puts
/// the new one in its place. If the swap fails the old program stays put.
fn install_program(new: &Path, exe: &Path, version: &str) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| crate::i18n::trf("Couldn't put Qucord {version} in place ({e})", &[("version", &version), ("e", &e)]);
    let dir = exe.parent().ok_or_else(|| failed(&"no folder"))?;
    let staged = dir.join(format!(".qucord-new-{}.exe", std::process::id()));
    let _ = std::fs::remove_file(&staged);
    std::fs::copy(new, &staged).map_err(|e| failed(&e))?;
    #[cfg(windows)]
    {
        let old = dir.join(OLD);
        let _ = std::fs::remove_file(&old);
        // A running program can't be overwritten, but it can be renamed aside.
        if let Err(e) = std::fs::rename(exe, &old) {
            let _ = std::fs::remove_file(&staged);
            return Err(failed(&e));
        }
        if let Err(e) = std::fs::rename(&staged, exe) {
            let _ = std::fs::rename(&old, exe);
            let _ = std::fs::remove_file(&staged);
            return Err(failed(&e));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(&staged, exe).map_err(|e| {
            let _ = std::fs::remove_file(&staged);
            failed(&e)
        })
    }
}

/// A new folder for one update's download, which only this user can open,
/// removed once the update is in.
fn work_dir() -> std::io::Result<PathBuf> {
    use rand::Rng;
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    let base = std::env::temp_dir();
    let mut tries = 0;
    loop {
        let dir = base.join(format!("qucord-update-{:016x}", rand::thread_rng().gen::<u64>()));
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 3 => tries += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Is version `a` newer than `b`? ("0.10.0" is newer than "0.9.2".) A
/// pre-release comes before its version, as semver orders them.
fn newer(a: &str, b: &str) -> bool {
    compare_versions(a, b) == std::cmp::Ordering::Greater
}

fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    // "1.2.3-beta.1+build" → ("1.2.3", Some("beta.1")); the build part doesn't count.
    let split = |v: &str| {
        let v = v.trim().trim_start_matches('v');
        let v = v.split('+').next().unwrap_or(v);
        match v.split_once('-') {
            Some((core, pre)) => (core.to_string(), Some(pre.to_string())),
            None => (v.to_string(), None),
        }
    };
    let ((a_core, a_pre), (b_core, b_pre)) = (split(a), split(b));
    let parts = |v: &str| v.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (mut a_num, mut b_num) = (parts(&a_core), parts(&b_core));
    let len = a_num.len().max(b_num.len());
    a_num.resize(len, 0);
    b_num.resize(len, 0);
    a_num.cmp(&b_num).then_with(|| match (&a_pre, &b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        // Numbers by value, below words; words by their letters; more parts wins.
        (Some(a), Some(b)) => {
            let ident = |s: &str| match s.parse::<u64>() {
                Ok(n) => (0, n, String::new()),
                Err(_) => (1, 0, s.to_string()),
            };
            a.split('.').map(ident).cmp(b.split('.').map(ident))
        }
    })
}

/// "Get beta updates": this file in the config folder, "1" = on (off unless
/// switched on).
fn beta_file() -> Option<PathBuf> {
    crate::paths::config_dir().map(|d| d.join("beta-updates"))
}

fn betas_on() -> bool {
    beta_file().and_then(|f| std::fs::read_to_string(f).ok()).is_some_and(|s| s.trim() == "1")
}

/// Save a switch kept in a file: "1" = on, "0" = off.
fn write_switch(file: Option<PathBuf>, on: bool) {
    let Some(file) = file else { return };
    if let Err(e) = std::fs::write(&file, if on { "1\n" } else { "0\n" }) {
        log::warn!("updater: couldn't save the setting ({e})");
    }
}

#[cfg(windows)]
fn registry_names() -> (Vec<u16>, Vec<u16>) {
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    (wide("Software\\Qucord"), wide("AutoUpdate"))
}

/// Automatic updates are on (the default, unless turned off in Settings).
#[cfg(windows)]
fn enabled() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (key, name) = registry_names();
    let mut value = 1u32;
    let mut size = 4u32;
    // SAFETY: NUL-terminated names; a DWORD and its size in bytes.
    let read = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut value as *mut u32).cast(), &mut size) };
    read != 0 || value != 0
}

#[cfg(windows)]
fn set_enabled(on: bool) {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD};
    let (key, name) = registry_names();
    let value = u32::from(on);
    // SAFETY: NUL-terminated names; a DWORD and its size in bytes.
    let written = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_DWORD, (&value as *const u32).cast(), 4) };
    if written != 0 {
        log::warn!("updater: couldn't save the setting (error {written})");
    }
}

/// The switch's file, in the config folder.
#[cfg(not(windows))]
fn switch_file() -> Option<PathBuf> {
    crate::paths::config_dir().map(|d| d.join("auto-update"))
}

/// Automatic updates are on (unless Settings turned them off).
#[cfg(not(windows))]
fn enabled() -> bool {
    switch_file().and_then(|f| std::fs::read_to_string(f).ok()).is_none_or(|s| s.trim() != "0")
}

#[cfg(not(windows))]
fn set_enabled(on: bool) {
    let Some(file) = switch_file() else { return };
    if let Err(e) = std::fs::write(&file, if on { "1\n" } else { "0\n" }) {
        log::warn!("updater: couldn't save the setting ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::{newer, release_at, work_dir, RELEASES_PAGE};

    #[test]
    fn the_release_page_names_the_latest_release() {
        let r = release_at("https://github.com/remshinigami/Qucord/releases/tag/v1.0.0").unwrap();
        assert_eq!(r["tag_name"], "v1.0.0");
        let urls: Vec<&str> = r["assets"].as_array().unwrap().iter().filter_map(|a| a["browser_download_url"].as_str()).collect();
        assert!(urls.contains(&"https://github.com/remshinigami/Qucord/releases/download/v1.0.0/qucord.exe"));
        // (Not redirected: no tag, no release.)
        assert!(release_at("https://github.com/remshinigami/Qucord/releases/latest").is_none());
        assert!(release_at("https://example.com/releases/tag/v9").is_none());
        assert_eq!(RELEASES_PAGE, "https://github.com/remshinigami/Qucord/releases");
    }

    #[test]
    fn each_update_gets_a_new_folder_only_its_user_can_open() {
        let (a, b) = (work_dir().unwrap(), work_dir().unwrap());
        assert_ne!(a, b);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o700);
        }
        for dir in [a, b] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn beta_updates_take_the_newest_version_listed() {
        let list = serde_json::json!([
            { "tag_name": "v0.4.51-beta.1", "draft": true },
            { "tag_name": "v0.4.50-beta.2", "draft": false, "prerelease": true },
            { "tag_name": "v0.4.49", "draft": false },
            { "tag_name": "v0.4.50-beta.1", "draft": false, "prerelease": true },
        ]);
        assert_eq!(super::newest(&list).unwrap()["tag_name"], "v0.4.50-beta.2");
        // The full release a beta led up to wins over it.
        let list = serde_json::json!([{ "tag_name": "v0.4.50-beta.2" }, { "tag_name": "v0.4.50" }]);
        assert_eq!(super::newest(&list).unwrap()["tag_name"], "v0.4.50");
        assert!(super::newest(&serde_json::json!([])).is_none());
        assert!(super::newest(&serde_json::json!({ "message": "Not Found" })).is_none());
    }

    #[test]
    fn release_pages_open_without_asking_only_when_they_are_qucords() {
        let page = super::release_page("1.0.0");
        assert_eq!(page, "https://github.com/remshinigami/Qucord/releases/tag/v1.0.0");
        assert!(super::is_release_page(&page));
        assert!(!super::is_release_page("https://github.com/remshinigami/Qucord/releases/tag/v"));
        assert!(!super::is_release_page("https://github.com/remshinigami/Qucord/releases/tag/v1/../../../evil"));
        assert!(!super::is_release_page("https://github.com/remshinigami/Qucord/releases/tag/v1.0?x=https://evil"));
        assert!(!super::is_release_page("https://github.com/someone/Qucord/releases/tag/v1.0.0"));
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.4.39", "0.4.38"));
        assert!(newer("0.10.0", "0.9.2"));
        assert!(newer("1.0", "0.99.99"));
        assert!(newer("1.0.0", "0.4.53"));
        assert!(newer("1.0.1", "1.0.0"));
        assert!(newer("1.1.0", "1.0.9"));
        assert!(!newer("0.4.38", "0.4.38"));
        assert!(!newer("0.4.38", "0.4.39"));
        assert!(!newer("0.4", "0.4.0"));
        // Pre-releases: before their version, after the one before it.
        assert!(!newer("0.4.49", "0.4.50-beta.1"));
        assert!(newer("0.4.50-beta.1", "0.4.49"));
        assert!(newer("0.4.50", "0.4.50-beta.1"));
        assert!(newer("0.4.50-beta.2", "0.4.50-beta.1"));
        assert!(newer("0.4.50-beta.10", "0.4.50-beta.9"));
        assert!(newer("0.4.50-beta", "0.4.50-alpha.3"));
        assert!(newer("0.4.50-beta.1.1", "0.4.50-beta.1"));
        assert!(!newer("0.4.50-beta.1", "0.4.50-beta.1"));
        assert!(!newer("v0.4.50-beta.1+abc", "0.4.50-beta.1"));
    }
}
