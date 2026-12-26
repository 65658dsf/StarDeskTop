use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    env, fs,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};
use windows::{
    core::{w, PWSTR},
    Win32::{
        Foundation::*,
        System::{Diagnostics::ToolHelp::*, Registry::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Clone, Debug, Serialize)]
pub struct Wall {
    pub id: String,
    pub title: String,
    pub kind: &'static str,
    pub source: &'static str,
    pub file: PathBuf,
    pub preview: Option<PathBuf>,
    pub project: Option<PathBuf>,
}

pub fn extension(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

fn media_kind(p: &Path) -> Option<&'static str> {
    Some(match extension(p).as_str() {
        "mp4" | "webm" | "m4v" | "mov" | "ogv" | "mpkg" => "video",
        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "avif" => "image",
        "gif" => "gif",
        "html" | "htm" => "web",
        "pkg" => "scene",
        _ => return None,
    })
}

pub fn key(p: &Path) -> String {
    p.to_string_lossy().replace('/', r"\").to_lowercase()
}

fn sibling(root: &Path, file: &str) -> Option<PathBuf> {
    let name = Path::new(file);
    if !name.components().all(|c| {
        matches!(
            c,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    }) {
        return None;
    }
    let path = root.join(name);
    if path.is_file()
        && path
            .canonicalize()
            .ok()?
            .starts_with(root.canonicalize().ok()?)
    {
        Some(path)
    } else {
        None
    }
}

fn project(p: &Path, source: &'static str) -> Result<Wall> {
    let root = p.parent().context("项目目录无效")?;
    ensure!(fs::metadata(p)?.len() <= 16 * 1024 * 1024, "项目文件过大");
    let content = fs::read_to_string(p)?;
    let v: Value =
        serde_json::from_str(content.trim_start_matches('\u{feff}')).context("项目描述无效")?;
    let typ = v["type"].as_str().unwrap_or_default().to_lowercase();
    let entry = v["file"].as_str().unwrap_or_default();
    let file = sibling(root, entry);
    let (kind, file) = match typ.as_str() {
        "scene" => (
            "scene",
            sibling(root, "scene.pkg")
                .or(file.filter(|f| matches!(extension(f).as_str(), "pkg" | "json")))
                .context("找不到场景资源 scene.pkg 或 scene.json")?,
        ),
        "web" | "video" | "image" => {
            let f = file.context("项目媒体不存在，或路径超出项目目录")?;
            let k = media_kind(&f).context("不支持此项目的媒体类型")?;
            ensure!(
                k == typ || (typ == "image" && k == "gif"),
                "项目类型和文件格式不匹配"
            );
            (k, f)
        }
        _ => bail!("仅支持视频、网页、图片和场景项目。不会运行应用程序壁纸。"),
    };
    let mut preview = sibling(root, v["preview"].as_str().unwrap_or_default())
        .filter(|p| matches!(media_kind(p), Some("image" | "gif")));
    if crate::mpkg::is_package(&file) {
        let pkg = crate::mpkg::read(&file)?;
        if preview.is_none() && pkg.preview.is_some() {
            preview = Some(file.clone());
        }
    }
    let name = v["title"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            root.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("本地壁纸")
        });
    Ok(Wall {
        id: key(&file),
        title: name.chars().take(100).collect(),
        kind,
        source,
        file,
        preview,
        project: Some(p.into()),
    })
}

pub fn load(p: &Path, source: &'static str) -> Result<Wall> {
    ensure!(p.is_file(), "壁纸文件不存在");
    if p.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("project.json"))
    {
        return project(p, source);
    }
    let kind = media_kind(p).context("请选择受支持的壁纸文件或 project.json")?;
    if kind == "scene" {
        let desc = p.with_file_name("project.json");
        if desc.exists() {
            let wall = project(&desc, source)?;
            ensure!(
                wall.kind == "scene" && wall.id == key(p),
                "场景文件与项目不符"
            );
            return Ok(wall);
        }
    }
    let mut title = p
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut preview = None;
    if crate::mpkg::is_package(p) {
        let pkg = crate::mpkg::read(p)?;
        if let Some(label) = pkg.title {
            title = label;
        }
        preview = pkg.preview.map(|_| p.to_path_buf());
    }
    Ok(Wall {
        id: key(p),
        title,
        kind,
        source,
        file: p.into(),
        preview,
        project: None,
    })
}

fn winstr(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())])
}

fn steam_libraries() -> Vec<PathBuf> {
    let mut buf = [0u16; 1024];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let steam = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Valve\\Steam"),
            w!("SteamPath"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let base = if steam.is_ok() {
        PathBuf::from(winstr(&buf))
    } else {
        PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default()).join("Steam")
    };
    let mut dirs = vec![base.clone()];
    if let Ok(vdf) = fs::read_to_string(base.join("steamapps/libraryfolders.vdf")) {
        for l in vdf.lines() {
            let mut fields = l.split('"');
            if fields.nth(1) == Some("path") {
                if let Some(p) = fields.nth(1) {
                    let d = PathBuf::from(p.replace(r"\\", r"\"));
                    if d.is_absolute() && !dirs.iter().any(|old| key(old) == key(&d)) {
                        dirs.push(d)
                    }
                }
            }
        }
    }
    dirs
}

fn running_engine() -> Option<PathBuf> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut r = Process32FirstW(snapshot, &mut entry);
        let mut found = None;
        while r.is_ok() {
            if matches!(
                winstr(&entry.szExeFile).to_lowercase().as_str(),
                "wallpaper32.exe" | "wallpaper64.exe"
            ) {
                if let Ok(h) = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                ) {
                    let mut path = [0u16; 4096];
                    let mut n = path.len() as u32;
                    let result = QueryFullProcessImageNameW(
                        h,
                        PROCESS_NAME_WIN32,
                        PWSTR(path.as_mut_ptr()),
                        &mut n,
                    );
                    let _ = CloseHandle(h);
                    if result.is_ok() {
                        found = Some(PathBuf::from(winstr(&path)));
                        break;
                    }
                }
            }
            r = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

#[derive(Debug, Default, Clone)]
pub struct Engine {
    pub running: Option<PathBuf>,
    pub installed: Option<PathBuf>,
    pub current: Option<PathBuf>,
    libraries: Vec<PathBuf>,
}
pub struct Startup {
    pub id: String,
    process: Child,
    started: Instant,
}
const MANUAL_START: &str = "未能启动 Wallpaper Engine，请手动打开后重试";
impl Startup {
    pub fn poll(&self) -> Result<Option<Engine>> {
        let elapsed = self.started.elapsed();
        // Poll without blocking the UI. A launcher may hand off to another process.
        let ready = unsafe { WaitForInputIdle(HANDLE(self.process.as_raw_handle()), 0) } == 0;
        Self::detect(elapsed, ready, Engine::find)
    }
    fn detect(
        elapsed: Duration,
        ready: bool,
        detect: impl FnOnce() -> Engine,
    ) -> Result<Option<Engine>> {
        if elapsed >= Duration::from_millis(900) && (ready || elapsed >= Duration::from_secs(4)) {
            let engine = detect();
            if engine.running.is_some() {
                return Ok(Some(engine));
            }
        }
        ensure!(elapsed < Duration::from_secs(16), MANUAL_START);
        Ok(None)
    }
}
impl Engine {
    pub fn start(&self, id: String) -> Result<Startup> {
        let exe = self
            .installed
            .as_ref()
            .context("未找到 Wallpaper Engine，请安装或手动打开后重试")?;
        ensure!(!cfg!(test), "测试模式禁止启动外部壁纸程序");
        let process = Command::new(exe)
            .current_dir(exe.parent().context(MANUAL_START)?)
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .context(MANUAL_START)?;
        Ok(Startup {
            id,
            process,
            started: Instant::now(),
        })
    }
    pub fn find() -> Self {
        let libraries = steam_libraries();
        let running = running_engine();
        let installed = running.clone().or_else(|| {
            libraries
                .iter()
                .flat_map(|d| {
                    ["wallpaper64.exe", "wallpaper32.exe"]
                        .map(|n| d.join("steamapps/common/wallpaper_engine").join(n))
                })
                .find(|p| p.is_file())
        });
        let current = running.as_deref().and_then(Self::selection);
        Self {
            running,
            installed,
            current,
            libraries,
        }
    }
    fn selection(exe: &Path) -> Option<PathBuf> {
        let s = fs::read_to_string(exe.with_file_name("config.json")).ok()?;
        let v: Value = serde_json::from_str(s.trim_start_matches('\u{feff}')).ok()?;
        v.as_object()?.values().find_map(|user| {
            let list = user
                .pointer("/general/wallpaperconfig/selectedwallpapers")?
                .as_object()?;
            let sel = list.get("Monitor0").or_else(|| list.values().next())?;
            let file = PathBuf::from(sel["file"].as_str()?);
            file.is_file().then_some(file)
        })
    }
    pub fn send(&self, command: &str, wall: Option<&Wall>) -> Result<()> {
        let exe = self.running.as_ref().context(MANUAL_START)?;
        let mut cmd = Command::new(exe);
        cmd.current_dir(exe.parent().context(MANUAL_START)?);
        cmd.creation_flags(CREATE_NO_WINDOW.0)
            .arg("-control")
            .arg(command);
        if let Some(wall) = wall {
            let target = wall.project.as_ref().unwrap_or(&wall.file);
            let verified = load(target, wall.source)?;
            ensure!(
                verified.kind == wall.kind && verified.id == wall.id,
                "项目发生变化，请刷新后再试"
            );
            cmd.arg("-file").arg(target);
        }
        cmd.spawn()
            .context("无法连接 Wallpaper Engine，请手动打开后重试")?;
        Ok(())
    }
    pub fn catalogue(&self, ui: &Path, imports: &[PathBuf]) -> Vec<Wall> {
        let mut walls: Vec<Wall> = Vec::new();
        let mut seen = HashMap::<String, usize>::new();
        let mut add = |w: Wall| {
            if let Some(&idx) = seen.get(&w.id) {
                // A remembered local copy must not hide an installed subscription.
                if w.source == "workshop" && walls[idx].source == "import" {
                    walls[idx] = w;
                }
            } else {
                seen.insert(w.id.clone(), walls.len());
                walls.push(w);
            }
        };
        for p in imports.iter().rev() {
            if let Ok(w) = load(p, "import") {
                add(w)
            }
        }
        if let Ok(mut w) = load(&ui.join("videos/ningning-bridal.mp4"), "builtin") {
            w.id = "ningning-bridal".into();
            w.title = "柠柠 · 星光花嫁 4K".into();
            w.preview = Some(w.file.with_extension("jpg"));
            add(w);
        }
        for (name, title) in [
            ("moon", "星月之境"),
            ("wind", "风起青丘"),
            ("city", "霓虹夜雨"),
            ("sand", "暮色流沙"),
            ("aurora", "极光之夜"),
        ] {
            if let Ok(mut w) = load(&ui.join(format!("images/{name}.png")), "builtin") {
                w.title = title.into();
                w.id = name.into();
                add(w);
            }
        }
        let mut roots = self
            .libraries
            .iter()
            .map(|d| d.join("steamapps/workshop/content/431960"))
            .collect::<Vec<_>>();
        if let Some(path) = &self.installed {
            roots.push(path.with_file_name("projects").join("myprojects"))
        }
        for root in roots {
            let mut files: Vec<_> = fs::read_dir(root)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path().join("project.json"))
                .collect();
            files.sort();
            for p in files {
                if let Ok(w) = project(&p, "workshop") {
                    add(w)
                }
            }
        }
        if let Some(p) = self.current.as_ref() {
            if let Ok(w) =
                project(&p.with_file_name("project.json"), "engine").or_else(|_| load(p, "engine"))
            {
                add(w)
            }
        }
        if let Some(path) = system_wallpaper() {
            if let Ok(w) = load(&path, "system") {
                add(w)
            }
        }
        walls
    }
}

fn system_wallpaper() -> Option<PathBuf> {
    let mut buf = [0u16; 4096];
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr().cast()),
            Default::default(),
        )
        .ok()?;
    }
    let p = PathBuf::from(winstr(&buf));
    if p.is_file() && media_kind(&p) == Some("image") {
        return Some(p);
    }
    let p = PathBuf::from(env::var_os("APPDATA")?).join("Microsoft/Windows/Themes/CachedFiles");
    fs::read_dir(p)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| media_kind(p) == Some("image"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_waits_for_engine_and_reports_timeout() -> Result<()> {
        let running = || Engine {
            running: Some("wallpaper64.exe".into()),
            ..Engine::default()
        };
        ensure!(Startup::detect(Duration::ZERO, true, running)?.is_none());
        ensure!(Startup::detect(Duration::from_secs(2), false, running)?.is_none());
        ensure!(Startup::detect(Duration::from_secs(2), true, running)?.is_some());
        ensure!(Startup::detect(Duration::from_secs(5), false, running)?.is_some());
        ensure!(Startup::detect(Duration::from_secs(15), true, Engine::default)?.is_none());
        ensure!(
            Startup::detect(Duration::from_secs(16), true, Engine::default)
                .unwrap_err()
                .to_string()
                .contains("手动打开")
        );
        ensure!(Engine::default().start("item".into()).is_err());
        Ok(())
    }
    #[test]
    fn parse_engine_projects() {
        let dir = env::temp_dir().join(format!("stardesk-fixture-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("project.json");
        for (kind, file) in [
            ("scene", "scene.pkg"),
            ("video", "测试.mp4"),
            ("web", "index.html"),
        ] {
            fs::write(dir.join(file), b"demo").unwrap();
            let entry = if kind == "scene" { "scene.json" } else { file };
            fs::write(
                &p,
                serde_json::json!({"type":kind,"file":entry,"title":"样本"}).to_string(),
            )
            .unwrap();
            let wall = load(&p, "import").unwrap();
            assert_eq!(wall.kind, kind);
            assert_eq!(wall.file, dir.join(file));
            fs::remove_file(dir.join(file)).unwrap();
        }
        for kind in ["application", "video", "web", "scene"] {
            fs::write(
                &p,
                serde_json::json!({"type":kind,"file":"../untrusted.mp4"}).to_string(),
            )
            .unwrap();
            assert!(load(&p, "import").is_err());
        }
        fs::remove_file(p).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn normalize_keys() {
        assert_eq!(
            key(Path::new("C:/示例/Wallpaper.MP4")),
            key(Path::new(r"c:\示例\wallpaper.mp4"))
        );
    }
}
