//! Stable releases. Only the two configured origins can supply
//! updates. A manifest never chooses a URL, local path or executable.
pub mod cache;
pub mod install;
pub mod media;
pub(crate) mod net;
use crate::config::UpdateSource;
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use stardesk_core::releases::{latest_directory, version};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

const REPO: &str = "65658dsf/StarDeskTop";
const MIRROR: &str = "oss.xzncraft.cn";
const ROOT: &str = "/xzn/StarDesktop";
// Follow the running binary, including x86 on a 64-bit OS. Preserve the
// original x64 keys and top-level ZIP fields for existing installations.
#[cfg(target_arch = "x86")]
const WINDOWS: (&str, &str, &str) = ("x86", "windows_x86_installer", "windows_x86_portable");
#[cfg(not(target_arch = "x86"))]
const WINDOWS: (&str, &str, &str) = ("x64", "windows_installer", "windows_portable");
const VERSION: &str = env!("CARGO_PKG_VERSION");
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Debug, Deserialize, serde::Serialize)]
pub struct Release {
    pub version: String,
    filename: String,
    pub size: u64,
    sha256: String,
    #[serde(default)]
    signature: String,
}

impl Release {
    fn authorize(&self) -> Result<()> {
        ensure!(self.newer(), "只允许安装更新的正式版");
        let suffix = if self.installer() {
            "-setup.exe"
        } else {
            ".zip"
        };
        ensure!(
            self.filename == format!("StarDesk-{}-windows-{}{suffix}", self.version, WINDOWS.0),
            "更新包名称不正确"
        );
        ensure!(
            stardesk_core::signature::verify(
                &self.version,
                &self.filename,
                self.size,
                &self.sha256,
                &self.signature
            ),
            "更新签名无效，请重新检查更新"
        );
        Ok(())
    }
    pub fn installer(&self) -> bool {
        self.filename.ends_with("-setup.exe")
    }
    fn parse(body: &str) -> Result<Self> {
        let manifest: serde_json::Value =
            serde_json::from_str(body.trim_start_matches('\u{feff}'))?;
        let number = manifest["version"].as_str().context("缺少版本号")?;
        version(number)?;
        // Both editions prefer Setup. Only a missing installer allows the
        // legacy ZIP fallback. Never downgrade on a malformed or bad signature.
        let (arch, installer, portable) = WINDOWS;
        let packages = &manifest["packages"];
        let (mut package, suffix) = match packages.get(installer) {
            Some(entry) => (entry.clone(), "-setup.exe"),
            None => {
                let zip = packages
                    .get(portable)
                    .or_else(|| (arch == "x64").then_some(&manifest))
                    .context("缺少适用于 Windows x86 的更新包")?;
                (zip.clone(), ".zip")
            }
        };
        package
            .as_object_mut()
            .context("更新包信息无效")?
            .insert("version".into(), number.into());
        let release: Self = serde_json::from_value(package)?;
        ensure!(
            release.filename == format!("StarDesk-{number}-windows-{arch}{suffix}"),
            "更新包名称不正确"
        );
        ensure!(
            (1..=512 * 1024 * 1024).contains(&release.size)
                && release.sha256.len() == 64
                && release.sha256.bytes().all(|c| c.is_ascii_hexdigit()),
            "更新信息不完整"
        );
        Ok(release)
    }
    fn newer(&self) -> bool {
        matches!((version(&self.version), version(VERSION)), (Ok(remote), Ok(local)) if remote > local)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Route {
    Cnb,
    GitHubMirror,
    GitHub,
}

impl Route {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cnb => "CNB",
            Self::GitHubMirror => "GitHub 镜像",
            Self::GitHub => "GitHub 直连",
        }
    }
    fn routes(source: UpdateSource, mainland: impl FnOnce() -> bool) -> &'static [Self] {
        const CHINA: &[Route] = &[Route::Cnb, Route::GitHubMirror];
        match source {
            UpdateSource::Mainland => CHINA,
            UpdateSource::Auto if mainland() => CHINA,
            _ => &[Self::GitHub],
        }
    }
    fn folder(self) -> Result<String> {
        let name = match self {
            Self::Cnb => "CNB",
            Self::GitHubMirror => "GitHub-Mirror",
            Self::GitHub => anyhow::bail!("直连无需镜像目录"),
        };
        Ok(format!("{ROOT}/{name}"))
    }
    fn latest(self) -> Result<[u16; 3]> {
        let body = serde_json::json!({"path":self.folder()?, "page":1, "per_page":0});
        latest_directory(&net::text(net::request(
            MIRROR,
            "/api/fs/list",
            Some(&body.to_string()),
            7000,
        )?)?)
    }
    // A delayed sync on one provider must not hide a newer stable release.
    // Compare in parallel, then pin both manifest attempts to the same version.
    fn newest(
        routes: &[Self],
        lookup: impl Fn(Self) -> Result<[u16; 3]> + Sync,
    ) -> Result<Option<String>> {
        if routes == [Self::GitHub] {
            return Ok(None);
        }
        let [a, b, c] = std::thread::scope(|scope| {
            let tasks: Vec<_> = routes
                .iter()
                .map(|route| scope.spawn(|| lookup(*route)))
                .collect();
            tasks
                .into_iter()
                .filter_map(|task| task.join().ok()?.ok())
                .max()
        })
        .context("无法读取镜像版本列表，请重试或切换线路")?;
        Ok(Some(format!("{a}.{b}.{c}")))
    }
    fn open(self, filename: &str, number: Option<&str>) -> Result<net::Response> {
        let timeout = if filename == "latest.json" {
            7000
        } else {
            20000
        };
        if self == Self::GitHub {
            let path = match number {
                Some(v) => format!("/{REPO}/releases/download/v{v}/{filename}"),
                None => format!("/{REPO}/releases/latest/download/latest.json"),
            };
            return net::request("github.com", &path, None, timeout);
        }
        let v = number.context("缺少镜像版本号")?;
        open_mirror(
            &format!("{}/v{v}/{filename}", self.folder()?),
            filename,
            timeout,
        )
    }
    fn check(self, expected: Option<&str>) -> Result<Release> {
        let response = self
            .open("latest.json", expected)
            .context("无法连接更新源，请重试或切换线路")?;
        Self::checked_manifest(&net::text(response)?, expected)
    }
    fn checked_manifest(body: &str, expected: Option<&str>) -> Result<Release> {
        let release = Release::parse(body).context("更新信息无效，请稍后重试")?;
        ensure!(
            expected.is_none_or(|v| v == release.version),
            "版本清单与镜像目录不匹配"
        );
        if release.newer() {
            release.authorize()?;
        }
        Ok(release)
    }
}

fn open_mirror(path: &str, filename: &str, timeout: i32) -> Result<net::Response> {
    let body = serde_json::json!({"path":path}).to_string();
    let info: serde_json::Value = serde_json::from_str(&net::text(net::request(
        MIRROR,
        "/api/fs/get",
        Some(&body),
        7000,
    )?)?)?;
    ensure!(info["code"] == 200, "镜像文件暂不可用");
    ensure!(
        info["data"]["name"] == filename && info["data"]["is_dir"] == false,
        "镜像文件名不匹配"
    );
    let mut url = format!("/d{path}");
    if let Some(sign) = info["data"]["sign"].as_str().filter(|s| !s.is_empty()) {
        ensure!(
            sign.len() <= 1024
                && sign
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_:=".contains(&b)),
            "下载签名格式错误"
        );
        url.push_str("?sign=");
        url.push_str(sign);
    }
    net::request(MIRROR, &url, None, timeout)
}

struct Partial(PathBuf);
impl Drop for Partial {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn save_package(
    mut input: impl Read,
    dir: &Path,
    release: &Release,
    mut progress: impl FnMut(u64) -> Result<()>,
) -> Result<PathBuf> {
    use std::os::windows::fs::OpenOptionsExt;
    fs::create_dir_all(dir).context("无法创建更新目录")?;
    let path = dir.join(&release.filename);
    let temp = dir.join(format!("{}.{}.part", release.filename, std::process::id()));
    // Use an exclusive handle, never follow an existing file during writing.
    let mut out = File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&temp)
        .context("无法创建下载文件")?;
    let partial = Partial(temp);
    let result = (|| -> Result<()> {
        let hash = net::sha256()?;
        let mut total = 0u64;
        let mut buf = vec![0; 64 * 1024];
        loop {
            progress(total)?;
            let n = input.read(&mut buf).context("下载中断，请重试")?;
            if n == 0 {
                break;
            }
            total += n as u64;
            ensure!(total <= release.size, "更新包超过预期大小");
            hash.update(&buf[..n])?;
            out.write_all(&buf[..n])
                .context("写入失败，请检查可用空间")?;
        }
        ensure!(total == release.size, "更新包不完整");
        ensure!(
            hash.finish()?.eq_ignore_ascii_case(&release.sha256),
            "更新包 SHA-256 校验失败"
        );
        out.sync_all().context("无法保存更新包")?;
        progress(total)?;
        Ok(())
    })();
    drop(out);
    result?;
    fs::rename(&partial.0, &path).context("无法保存更新包，请关闭正在使用的更新包")?;
    Ok(path)
}

fn current_installation() -> (PathBuf, bool) {
    let root = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let installed = install::installed(&root);
    (root, installed)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    CheckOnly,
    Install,
    Automatic,
}

pub enum State {
    Idle,
    Checking,
    Latest,
    Available,
    Downloading(u64),
    Cancelling,
    Ready(PathBuf),
    Preparing,
    Error(String),
}

enum Event {
    Route(Route, bool),
    Progress(u64),
    Finished(Result<Outcome>),
}
enum Outcome {
    Checked(Release),
    Saved(PathBuf),
    Prepared(install::Pending),
}

struct Job {
    events: mpsc::Receiver<Event>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub struct Controller {
    pub state: State,
    pub route: Option<Route>,
    pub fallback: bool,
    pub release: Option<Release>,
    next: Instant,
    job: Option<Job>,
    pub location: (PathBuf, bool),
    intent: Intent,
    pending: Option<install::Pending>,
}

impl Default for Controller {
    fn default() -> Self {
        Self {
            state: State::Idle,
            route: None,
            fallback: false,
            release: None,
            job: None,
            location: current_installation(),
            intent: Intent::CheckOnly,
            pending: None,
            next: Instant::now() + Duration::from_secs(12),
        }
    }
}

impl Controller {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.pending.is_some()
    }
    pub fn available(&self) -> bool {
        self.release.as_ref().is_some_and(Release::newer)
    }
    pub fn due(&self) -> bool {
        !self.busy() && self.next <= Instant::now() && !matches!(self.state, State::Ready(_))
    }
    pub fn cancel(&mut self) {
        self.intent = Intent::CheckOnly;
        if self.pending.take().is_some() {
            self.state = State::Available;
        }
        if let Some(job) = &self.job {
            job.cancel.store(true, Ordering::Relaxed);
            self.state = State::Cancelling;
        }
    }
    pub fn start(
        &mut self,
        hwnd: usize,
        source: UpdateSource,
        destination: Option<PathBuf>,
        intent: Intent,
    ) {
        if self.busy() {
            return;
        }
        self.intent = intent;
        let download =
            destination.and_then(|dir| Some((dir, self.release.clone().filter(Release::newer)?)));
        if download.is_some() {
            self.state = State::Downloading(0);
        } else {
            self.release = None;
            self.next = Instant::now() + CHECK_INTERVAL;
            self.state = State::Checking;
        }
        self.route = None;
        self.fallback = false;
        let (sender, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.job = Some(Job {
            events,
            cancel: cancel.clone(),
        });
        std::thread::spawn(move || {
            let send = |event| {
                if sender.send(event).is_ok() {
                    crate::wake(hwnd);
                }
            };
            let mut result = Err(anyhow::anyhow!("无法连接更新服务"));
            let routes = Route::routes(source, net::mainland);
            let expected = if download.is_none() {
                match Route::newest(routes, Route::latest) {
                    Ok(number) => number,
                    Err(error) => return send(Event::Finished(Err(error))),
                }
            } else {
                None
            };
            for (i, &route) in routes.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                send(Event::Route(route, i != 0));
                result = (|| {
                    if let Some((dir, release)) = &download {
                        let response = route
                            .open(&release.filename, Some(&release.version))
                            .context("无法连接下载源，请重试或切换线路")?;
                        let mut last = Instant::now();
                        let path = save_package(response, dir, release, |bytes| {
                            ensure!(!cancel.load(Ordering::Relaxed), "已取消");
                            if last.elapsed() >= Duration::from_millis(125) {
                                last = Instant::now();
                                send(Event::Progress(bytes));
                            }
                            Ok(())
                        })?;
                        Ok(Outcome::Saved(path))
                    } else {
                        route.check(expected.as_deref()).map(Outcome::Checked)
                    }
                })();
                if result.is_ok() {
                    break;
                }
            }
            send(Event::Finished(result));
        });
    }
    pub fn install_ready(&mut self) {
        if matches!(self.state, State::Ready(_)) {
            self.intent = Intent::Install;
        }
    }

    pub fn auto_changed(&mut self, enabled: bool) {
        if !enabled && self.intent == Intent::Automatic {
            self.cancel();
        } else if enabled
            && !self.busy()
            && matches!(self.state, State::Available | State::Ready(_))
        {
            self.intent = Intent::Automatic;
        }
    }

    pub fn installing(&self) -> bool {
        self.intent != Intent::CheckOnly
    }

    pub fn advance(&mut self, hwnd: usize, source: UpdateSource, dir: &Path) {
        if !self.installing() || self.busy() {
            return;
        }
        if matches!(self.state, State::Available) {
            self.start(hwnd, source, Some(dir.join("Updates")), self.intent);
        } else if matches!(self.state, State::Ready(_)) {
            let Some(release) = self.release.clone() else {
                return;
            };
            self.state = State::Preparing;
            let (sender, events) = mpsc::channel();
            self.job = Some(Job {
                events,
                cancel: Arc::new(AtomicBool::new(false)),
            });
            std::thread::spawn(move || {
                let result = install::Pending::prepare(&release).map(Outcome::Prepared);
                if sender.send(Event::Finished(result)).is_ok() {
                    crate::wake(hwnd);
                }
            });
        }
    }

    pub fn ready_to_exit(&self) -> bool {
        self.pending.is_some()
    }

    pub fn commit(&mut self, hidden: bool) -> bool {
        if let Some(job) = self.pending.take() {
            self.intent = Intent::CheckOnly;
            match job.commit(hidden) {
                Ok(()) => return true,
                Err(e) => self.state = State::Error(e.to_string()),
            }
        }
        false
    }

    pub fn collect(&mut self) -> bool {
        let mut changed = false;
        while let Some(job) = &self.job {
            let event = match job.events.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Event::Finished(Err(anyhow::anyhow!("更新任务已中断")))
                }
            };
            changed = true;
            match event {
                Event::Route(route, fallback) => {
                    self.route = Some(route);
                    self.fallback = fallback;
                    if matches!(self.state, State::Downloading(_)) {
                        self.state = State::Downloading(0);
                    }
                }
                Event::Progress(n) if !job.cancel.load(Ordering::Relaxed) => {
                    self.state = State::Downloading(n)
                }
                Event::Progress(_) => {}
                Event::Finished(result) => {
                    self.state = match result {
                        Ok(Outcome::Saved(path)) => State::Ready(path),
                        _ if job.cancel.load(Ordering::Relaxed) => {
                            if self.available() {
                                State::Available
                            } else {
                                State::Idle
                            }
                        }
                        Ok(Outcome::Prepared(pending)) => {
                            self.pending = Some(pending);
                            State::Preparing
                        }
                        Ok(Outcome::Checked(release)) => {
                            self.release = Some(release);
                            if self.available() {
                                State::Available
                            } else {
                                State::Latest
                            }
                        }
                        Err(e) => State::Error(e.to_string()),
                    };
                    if matches!(self.state, State::Latest | State::Error(_) | State::Idle) {
                        self.intent = Intent::CheckOnly;
                    }
                    self.job = None;
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> serde_json::Value {
        let (arch, _, portable) = WINDOWS;
        serde_json::json!({
            "version": "1.10.0",
            "packages": {(portable): {
                "filename": format!("StarDesk-1.10.0-windows-{arch}.zip"),
                "size": 3,
                "sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            }}
        })
    }

    #[test]
    fn automatic_updates_preserve_opt_out() -> Result<()> {
        use crate::config::Config;
        let root = crate::config::data_dir()?.join("update-preferences");
        fs::create_dir_all(&root)?;
        let path = root.join("settings.json");
        for (json, check, install) in [
            (r#"{}"#, true, true),
            (r#"{"auto_update_check":true}"#, true, true),
            (r#"{"auto_update_check":false}"#, false, false),
            (r#"{"auto_install_updates":false}"#, true, false),
        ] {
            fs::write(&path, json)?;
            let cfg = Config::read(&root)?;
            assert_eq!(
                (cfg.auto_update_check, cfg.auto_install_updates),
                (check, install)
            );
            cfg.save(&root)?;
            assert_eq!(Config::read(&root)?.auto_install_updates, install);
        }
        fs::remove_file(path)?;
        fs::remove_file(root.join("settings.previous.json"))?;
        fs::remove_dir(root)?;
        Ok(())
    }

    #[test]
    fn automatic_install_can_be_cancelled_without_cancelling_a_manual_install() {
        let mut c = Controller {
            state: State::Ready("package".into()),
            ..Default::default()
        };
        assert!(!c.installing());
        c.auto_changed(true);
        assert!(c.installing());
        c.auto_changed(false);
        assert!(!c.installing());
        c.install_ready();
        c.auto_changed(false);
        assert!(c.installing());
        c.cancel();
        assert!(!c.installing());
    }

    #[test]
    fn stable_release_only() -> Result<()> {
        assert!(version("1.10.0")? > version("1.9.99")?);
        assert_eq!(
            version(VERSION)?[0],
            env!("CARGO_PKG_VERSION_MAJOR").parse::<u16>()?
        );
        for bad in [
            "",
            "1.01.0",
            "v1.2.3",
            "1.2",
            "1.2.3.4",
            "1.2.3-beta",
            "1.0.+3",
            "1.1.999999",
        ] {
            assert!(version(bad).is_err());
        }
        let mut release = Release::parse(&manifest().to_string())?;
        assert!(release.authorize().is_err());
        release.version = VERSION.into();
        assert!(!release.newer());
        for (field, value) in [
            ("filename", "../StarDesk.exe".into()),
            ("filename", "StarDesk-1.9.9-windows-x64.zip".into()),
            ("sha256", "z".repeat(64).into()),
            ("sha256", "0".into()),
            ("size", 0.into()),
            ("size", (512 * 1024 * 1024 + 1).into()),
        ] {
            let mut json = manifest();
            json["packages"][WINDOWS.2][field] = value;
            assert!(Release::parse(&json.to_string()).is_err());
        }
        Ok(())
    }

    #[test]
    fn prefer_installer_and_only_fall_back_when_absent() -> Result<()> {
        let (arch, installer, portable) = WINDOWS;
        let mut data = manifest();
        assert!(!Release::parse(&data.to_string())?.installer());
        data["packages"][installer] = serde_json::json!({
            "filename": format!("StarDesk-1.10.0-windows-{arch}-setup.exe"),
            "size": 999,
            "sha256": "a".repeat(64)
        });
        let setup = Release::parse(&data.to_string())?;
        assert!(setup.installer());
        assert_eq!(setup.size, 999);
        assert!(setup.authorize().is_err());
        let mut only_installer = data.clone();
        only_installer["packages"]
            .as_object_mut()
            .unwrap()
            .remove(portable);
        assert!(Release::parse(&only_installer.to_string())?.installer());
        let other = if arch == "x86" { "x64" } else { "x86" };
        for name in [
            format!("StarDesk-1.10.0-windows-{other}-setup.exe"),
            format!("StarDesk-1.10.0-windows-{arch}.zip"),
            "../other.exe".into(),
        ] {
            data["packages"][installer]["filename"] = name.into();
            assert!(Release::parse(&data.to_string()).is_err());
        }
        let legacy = serde_json::json!({
            "version":"1.10.0","filename":"StarDesk-1.10.0-windows-x64.zip",
            "size":3, "sha256":"a".repeat(64)
        });
        assert_eq!(Release::parse(&legacy.to_string()).is_ok(), arch == "x64");
        Ok(())
    }
    #[test]
    fn explicit_sources_skip_region_detection() {
        use Route::*;
        assert_eq!(
            Route::routes(UpdateSource::Auto, || true),
            &[Cnb, GitHubMirror]
        );
        assert_eq!(Route::routes(UpdateSource::Auto, || false), &[GitHub]);
        assert_eq!(
            Route::routes(UpdateSource::GitHub, || unreachable!()),
            &[GitHub]
        );
        assert_eq!(
            Route::routes(UpdateSource::Mainland, || unreachable!()),
            &[Cnb, GitHubMirror]
        );
    }

    #[test]
    fn mainland_checks_the_newest_stable_version_even_when_one_mirror_lags() -> Result<()> {
        use Route::*;
        let routes = Route::routes(UpdateSource::Mainland, || unreachable!());
        assert_eq!(Cnb.folder()?, "/xzn/StarDesktop/CNB");
        assert_eq!(GitHubMirror.folder()?, "/xzn/StarDesktop/GitHub-Mirror");
        assert_eq!(Route::newest(&[GitHub], |_| unreachable!())?, None);
        for latest in routes {
            let number = Route::newest(routes, |route| {
                Ok(if route == *latest {
                    [1, 10, 0]
                } else {
                    [1, 9, 99]
                })
            })?;
            assert_eq!(number.as_deref(), Some("1.10.0"));
            let one_offline = Route::newest(routes, |route| {
                ensure!(route == *latest, "offline");
                Ok([1, 10, 0])
            })?;
            assert_eq!(one_offline, number);
        }
        assert!(Route::newest(routes, |_| anyhow::bail!("offline")).is_err());
        let body = manifest().to_string().replace("1.10.0", VERSION);
        assert!(Route::checked_manifest(&body, Some(VERSION)).is_ok());
        assert!(Route::checked_manifest(&body, Some("9.8.7")).is_err());
        Ok(())
    }

    #[test]
    fn only_verified_packages_replace_a_file() -> Result<()> {
        let dir = crate::config::data_dir()?.join("verify-update");
        let release = Release::parse(&manifest().to_string())?;
        let path = save_package(&b"abc"[..], &dir, &release, |_| Ok(()))?;
        assert_eq!(fs::read(&path)?, b"abc");
        for body in [&b"ab"[..], b"abcx", b"abd"] {
            assert!(save_package(body, &dir, &release, |_| Ok(())).is_err());
        }
        assert!(save_package(&b"abc"[..], &dir, &release, |n| {
            ensure!(n == 0, "cancel");
            Ok(())
        })
        .is_err());
        assert_eq!(fs::read(&path)?, b"abc");
        assert_eq!(fs::read_dir(&dir)?.count(), 1);
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    #[ignore = "downloads the public stable release to an isolated test directory"]
    fn live_release_download() -> Result<()> {
        let route = match std::env::var("STARDESK_TEST_OPENLIST").as_deref() {
            Ok("GitHub-Mirror") => Route::GitHubMirror,
            Ok(_) => Route::Cnb,
            Err(_) => Route::GitHub,
        };
        let expected = Route::newest(&[route], Route::latest)?;
        let release = route.check(expected.as_deref())?;
        ensure!(stardesk_core::signature::verify(
            &release.version,
            &release.filename,
            release.size,
            &release.sha256,
            &release.signature
        ));
        let dir = crate::config::data_dir()?.join("Updates");
        let package = save_package(
            route.open(&release.filename, Some(&release.version))?,
            &dir,
            &release,
            |_| Ok(()),
        )?;
        println!(
            "{} {} {} {}",
            route.label(),
            release.version,
            release.sha256,
            package.display()
        );
        Ok(())
    }
}
