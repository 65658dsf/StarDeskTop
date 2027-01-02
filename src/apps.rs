use crate::{
    config::Config,
    wallpaper::{extension, key},
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use windows::{
    core::{w, Interface, GUID, HSTRING},
    Win32::{
        Graphics::Gdi::*,
        System::Com::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

use stardesk_core::classification::{infer, Category};
pub use stardesk_core::classification::{APP_GROUPS, FILE_GROUPS};

pub fn groups(cfg: &Config) -> impl Iterator<Item = &str> {
    cfg.groups
        .iter()
        .map(String::as_str)
        .chain(APP_GROUPS)
        .chain(FILE_GROUPS)
}

pub fn has_group(cfg: &Config, group: &str) -> bool {
    groups(cfg).any(|s| s == group)
}

pub fn available<'a>(cfg: &'a Config, items: &[Entry]) -> Vec<&'a str> {
    groups(cfg)
        .filter(|g| {
            cfg.pinned(g)
                || cfg.groups.iter().any(|n| n == g)
                || items.iter().any(|e| &e.group == g)
        })
        .collect()
}

// Preserve manual groups whose names have become built-in file categories.
pub fn upgrade_groups(cfg: &mut Config) {
    // Preserve one pinned office card and its position when old automatic
    // spreadsheet/presentation categories merge. Do not drop manual folders.
    for name in ["演示文稿", "表格"] {
        if cfg.groups.iter().any(|s| s == name) {
            continue;
        }
        if cfg.assignments.values().any(|s| s == name) {
            cfg.groups.push(name.to_owned());
            continue;
        }
        let old = crate::config::group_key(name);
        let office = crate::config::group_key("办公学习");
        if cfg.pinned(name) {
            cfg.widgets.retain(|k| k != &old);
            if !cfg.pinned("办公学习") {
                cfg.widgets.push(office.clone());
            }
        }
        if let Some(pos) = cfg.positions.remove(&old) {
            cfg.positions.entry(office.clone()).or_insert(pos);
        }
        if let Some(size) = cfg.sizes.remove(&old) {
            cfg.sizes.entry(office).or_insert(size);
        }
    }
    for i in 0..cfg.groups.len() {
        let old = cfg.groups[i].clone();
        if !APP_GROUPS.contains(&old.as_str()) && !FILE_GROUPS.contains(&old.as_str()) {
            continue;
        }
        let mut name = format!("{old}（自建）");
        let mut j = 1;
        while has_group(cfg, &name) {
            j += 1;
            name = format!("{old}（自建{j}）");
        }
        for link in cfg.assignments.values_mut().filter(|v| **v == old) {
            *link = name.clone();
        }
        cfg.groups[i] = name;
    }
    for group in cfg.assignments.values_mut() {
        if group == "其他" {
            *group = "其他应用".into();
        }
    }
}

pub fn restore_widget(cfg: &mut Config, items: &[Entry]) {
    // Old versions saved a single tabbed widget, without its selected tab.
    if !cfg.widgets.iter().any(|w| w == "apps") {
        return;
    }
    let first = groups(cfg)
        .find(|g| items.iter().any(|e| &e.group == g))
        .unwrap_or(APP_GROUPS[0]);
    let key = crate::config::group_key(first);
    cfg.widgets.retain(|w| w != "apps");
    if !cfg.widgets.contains(&key) {
        cfg.widgets.push(key.clone());
    }
    if let Some(xy) = cfg.positions.remove("apps") {
        cfg.positions.entry(key).or_insert(xy);
    }
}

impl Entry {
    pub fn is_app(&self) -> bool {
        self.application
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub path: PathBuf,
    pub group: String,
    pub auto: String,
    pub application: bool,
    pub accepts_files: bool,
    pub icon: String,
    pub added: bool,
}

pub(crate) fn known_dir(id: &GUID) -> Option<PathBuf> {
    let raw = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
    Some(PathBuf::from(unsafe { crate::native::owned_path(raw) }))
}

fn link_target(path: &Path) -> Option<PathBuf> {
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = shell.cast().ok()?;
        persist
            .Load(&HSTRING::from(path.as_os_str()), STGM_READ)
            .ok()?;
        let mut buf = [0u16; 4096];
        shell
            .GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .ok()?;
        let len = buf.iter().position(|c| *c == 0)?;
        (len != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }
}

fn executable(p: &Path) -> bool {
    matches!(extension(p).as_str(), "exe" | "com")
}

// Resolve shortcuts once during the background scan. Web links and game
// launchers can be classified as apps without accepting file arguments.
fn classify(p: &Path, name: &str) -> (Category, bool) {
    if p.is_dir() {
        return (Category::File("文件夹"), false);
    }
    match extension(p).as_str() {
        "lnk" => {
            if let Some(target) = link_target(p) {
                if target.is_dir() {
                    return (Category::File("文件夹"), false);
                }
                return (infer(name, &target), executable(&target));
            }
        }
        "url" if fs::metadata(p).is_ok_and(|f| f.len() < 65536) => {
            let bytes = fs::read(p).unwrap_or_default();
            let text = String::from_utf8_lossy(&bytes)
                .replace('\0', "")
                .to_lowercase();
            if [
                "steam://",
                "com.epicgames.launcher:",
                "fevergames:",
                "minecraft:",
            ]
            .iter()
            .any(|v| text.contains(v))
            {
                return (Category::App(APP_GROUPS[4]), false);
            }
        }
        _ => {}
    }
    (infer(name, p), executable(p))
}

pub(crate) fn shell_icon(path: &Path) -> Option<String> {
    const SIZE: i32 = 32;
    let mut info = SHFILEINFOW::default();
    let mut pixels = unsafe {
        if SHGetFileInfoW(
            &HSTRING::from(path.as_os_str()),
            Default::default(),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        ) == 0
        {
            return None;
        }
        let h = info.hIcon;
        let dc = CreateCompatibleDC(None);
        let mut ptr = std::ptr::null_mut();
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = SIZE;
        bmi.bmiHeader.biHeight = -SIZE;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let mut copy = None;
        if let Ok(map) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut ptr, None, 0) {
            let old = SelectObject(dc, map.into());
            if !ptr.is_null() {
                let buf =
                    std::slice::from_raw_parts_mut(ptr as *mut u8, (SIZE * SIZE * 4) as usize);
                buf.fill(0);
                if DrawIconEx(dc, 0, 0, h, SIZE, SIZE, 0, None, DI_NORMAL).is_ok() {
                    let _ = GdiFlush();
                    copy = Some(buf.to_vec());
                }
            }
            SelectObject(dc, old);
            let _ = DeleteObject(map.into());
        }
        let _ = DeleteDC(dc);
        let _ = DestroyIcon(h);
        copy?
    };
    let solid = pixels.as_chunks::<4>().0.iter().all(|s| s[3] == 0);
    for s in pixels.as_chunks_mut::<4>().0 {
        s.swap(0, 2);
        if solid && s[0..3] != [0, 0, 0] {
            s[3] = 255
        }
        let a = s[3] as u32;
        if a != 0 && a < 255 {
            for c in &mut s[..3] {
                *c = ((*c as u32 * 255 / a).min(255)) as u8;
            }
        }
    }
    let mut out = vec![];
    let mut enc = png::Encoder::new(&mut out, SIZE as u32, SIZE as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.write_header().ok()?.write_image_data(&pixels).ok()?;
    Some(format!("data:image/png;base64,{}", STANDARD.encode(out)))
}

pub fn scan(cfg: &Config, closing: &crate::workers::Shutdown) -> Vec<Entry> {
    use std::os::windows::fs::MetadataExt;
    let mut seen = HashSet::new();
    let mut paths = vec![];
    for id in [&FOLDERID_Desktop, &FOLDERID_PublicDesktop] {
        if let Some(dir) = known_dir(id) {
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
                if closing.requested() {
                    return Vec::new();
                }
                if e.metadata().is_ok_and(|m| m.file_attributes() & 6 == 0)
                    && !e.file_name().eq_ignore_ascii_case("desktop.ini")
                {
                    paths.push((e.path(), false))
                }
            }
        }
    }
    paths.extend(
        cfg.additions
            .iter()
            .take_while(|_| !closing.requested())
            .filter(|p| p.exists())
            .map(|p| (p.clone(), true)),
    );
    let mut entries = vec![];
    for (path, added) in paths {
        if closing.requested() {
            return Vec::new();
        }
        let id = key(&path);
        if !seen.insert(id.clone()) {
            continue;
        }
        let title = if matches!(extension(&path).as_str(), "lnk" | "exe" | "url") {
            path.file_stem()
        } else {
            path.file_name()
        }
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
        let (category, accepts_files) = classify(&path, &title);
        let auto = category.group().to_owned();
        let group = cfg
            .assignments
            .get(&id)
            .cloned()
            .unwrap_or_else(|| auto.clone());
        let icon = shell_icon(&path).unwrap_or_default();
        entries.push(Entry {
            id,
            title,
            path,
            auto,
            application: matches!(category, Category::App(_)),
            accepts_files,
            group,
            icon,
            added,
        });
    }
    entries.sort_by_cached_key(|a| a.title.to_lowercase());
    entries
}

pub fn launch(entry: &Entry) -> Result<()> {
    execute(entry, None)
}

pub fn open_files(entry: &Entry, files: &[PathBuf]) -> Result<()> {
    ensure!(
        entry.is_app() && entry.accepts_files,
        "请将文件拖到应用图标上"
    );
    let valid = if extension(&entry.path) == "lnk" {
        link_target(&entry.path).is_some_and(|p| executable(&p) && !p.is_dir())
    } else {
        executable(&entry.path)
    };
    ensure!(valid && entry.path.is_file(), "应用已更改，请重新扫描图标");
    let args = file_arguments(files)?;
    execute(entry, Some(&args))
}

fn file_arguments(files: &[PathBuf]) -> Result<String> {
    ensure!(!files.is_empty(), "没有可打开的文件");
    let mut args = String::new();
    for file in files {
        let path = file.to_str().context("文件路径无效")?;
        ensure!(
            file.is_absolute() && !path.contains(['"', '\0']),
            "文件路径无效"
        );
        if !args.is_empty() {
            args.push(' ');
        }
        args.push('"');
        args.push_str(path);
        // A trailing backslash (e.g. a drive root) must not escape the quote.
        args.push_str(&path[path.trim_end_matches('\\').len()..]);
        args.push('"');
    }
    ensure!(
        args.encode_utf16().count() < 32767,
        "文件路径过长，请分批打开"
    );
    Ok(args)
}

fn execute(entry: &Entry, args: Option<&str>) -> Result<()> {
    ensure!(entry.path.exists(), "目标已移动或删除，请重新扫描");
    if unsafe { IsUserAnAdmin().as_bool() } {
        return crate::desktop_icons::execute_from_explorer(&entry.path, args);
    }
    let params = args.map(HSTRING::from);
    let ok = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(entry.path.as_os_str()),
            params.as_ref().map_or(windows::core::PCWSTR::null(), |s| {
                windows::core::PCWSTR(s.as_ptr())
            }),
            None,
            SW_SHOWNORMAL,
        )
    };
    ensure!(ok.0 as isize > 32, "无法打开所选项目，请检查文件关联");
    Ok(())
}

pub fn desktop_stamp() -> Vec<(PathBuf, Option<std::time::SystemTime>)> {
    [&FOLDERID_Desktop, &FOLDERID_PublicDesktop]
        .into_iter()
        .filter_map(known_dir)
        .map(|p| {
            let stamp = fs::metadata(&p).and_then(|m| m.modified()).ok();
            (p, stamp)
        })
        .collect()
}

/// Move saved references together, including children of a renamed folder.
pub fn relocate(cfg: &mut Config, from: &Path, to: &Path) {
    let old = key(from);
    let new = key(to);
    let is_child = |s: &str| {
        s.strip_prefix(&old)
            .is_some_and(|rest| rest.starts_with('\\'))
    };
    for entry in &mut cfg.additions {
        let id = key(entry);
        if id == old {
            *entry = to.into();
        } else if is_child(&id) {
            let suffix: PathBuf = entry.components().skip(from.components().count()).collect();
            *entry = to.join(suffix);
        }
    }
    let mut seen = HashSet::new();
    cfg.additions.retain(|p| seen.insert(key(p)));
    if old == new {
        return;
    }
    let profiles = cfg
        .studio
        .profiles
        .iter_mut()
        .map(|p| &mut p.desktop.layout);
    let snapshots = profiles
        .chain(cfg.studio.history.iter_mut())
        .filter_map(|l| l.grouping.as_mut().map(|g| &mut g.assignments));
    for assignments in std::iter::once(&mut cfg.assignments).chain(snapshots) {
        let changed: Vec<_> = assignments
            .keys()
            .filter(|v| **v == old || is_child(v))
            .cloned()
            .collect();
        for id in changed {
            if let Some(group) = assignments.remove(&id) {
                assignments.insert(format!("{new}{}", &id[old.len()..]), group);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn renamed_folder_keeps_shortcuts_and_manual_groups() {
        let mut c = Config {
            additions: vec![
                r"C:\Work".into(),
                r"C:\Work\1.lnk".into(),
                r"C:\Workspace".into(),
            ],
            ..Default::default()
        };
        for p in &c.additions {
            c.assignments.insert(key(p), "我的".into());
        }
        c.store_profile("原布局", false).unwrap();
        relocate(&mut c, Path::new(r"C:\WORK"), Path::new(r"C:\新目录"));
        assert!(c.assignments.contains_key(r"c:\新目录\1.lnk"));
        assert_eq!(c.additions[1], Path::new(r"C:\新目录\1.lnk"));
        assert!(c.assignments.contains_key(r"c:\workspace"));
        c.apply_profile(0).unwrap();
        assert!(c.assignments.contains_key(r"c:\新目录\1.lnk"));
    }
    use super::*;
    #[test]
    fn dropped_paths_are_individual_windows_arguments() -> Result<()> {
        let args = file_arguments(&[r"D:\我的文档\A & B.txt".into(), r"E:\".into()])?;
        assert_eq!(args, r#""D:\我的文档\A & B.txt" "E:\\""#);
        for bad in ["relative.txt", r#"D:\test" --arg"#, "D:\\a\0b"] {
            assert!(file_arguments(&[bad.into()]).is_err());
        }
        assert!(file_arguments(&[]).is_err());
        assert!(file_arguments(&[format!("D:\\{}", "甲".repeat(32768)).into()]).is_err());
        Ok(())
    }

    #[test]
    fn only_program_icons_accept_dropped_paths() {
        for (item, expected) in [
            ("Editor.EXE", true),
            ("tool.com", true),
            ("photo.png", false),
            ("Steam.url", false),
            ("Editor.bat", false),
            ("missing.lnk", false),
            ("minecraft.jar", false),
        ] {
            assert_eq!(classify(Path::new(item), item).1, expected, "{item}");
        }
    }

    #[test]
    fn resolves_target_before_link_name() {
        for (name, exe, idx) in [
            ("上网", "msedge.exe", 6),
            ("聊天", "WeChat.exe", 3),
            ("工作", "Code.exe", 1),
            ("设计", "Photoshop.exe", 5),
            ("娱乐", "Steam.exe", 4),
            ("XYZ", "xyz.exe", 8),
        ] {
            assert_eq!(infer(name, Path::new(exe)), Category::App(APP_GROUPS[idx]));
        }
    }
    #[test]
    fn data_files_never_match_app_keywords() {
        for (path, group) in [
            ("WINWORD.exe", "办公学习"),
            ("POWERPNT.EXE", "办公学习"),
            ("vlc.exe", "影音娱乐"),
            ("Word.docx", "办公学习"),
            ("Word.TXT", "文档"),
            ("office.PPT", "办公学习"),
            ("课程.pptx", "办公学习"),
            ("Excel.xlsx", "办公学习"),
            ("Steam.mp4", "视频"),
            ("04.MPKG", "视频"),
            ("网易云音乐.mp3", "音频"),
            ("PS.JPG", "图片"),
            ("vscode.rs", "代码文件"),
            ("Chrome.zip", "压缩包"),
            ("Photoshop.psd", "设计文件"),
            ("工具.unknown", "其他文件"),
            ("办公学习.url", "网页链接"),
            ("游戏文档.pdf", "文档"),
        ] {
            assert_eq!(
                infer("Steam 微信 办公软件", Path::new(path)).group(),
                group,
                "{path}"
            );
        }
    }
    #[test]
    fn matches_desktop_launchers_and_keeps_the_real_item_type() {
        for (name, target) in [
            ("绝区零", "launcher.exe"),
            ("星布谷地", "launcher.exe"),
            ("三角洲行动", "delta_force_launcher.exe"),
            ("我的世界", "我的世界.url"),
            ("PCL2 CE", "PCL2_CE_Release_x64.exe"),
            ("Minecraft", "minecraft.jar"),
        ] {
            assert_eq!(infer(name, Path::new(target)), Category::App("游戏"));
        }
        for (name, exe) in [
            ("DSH", "DeepSeek Harness.exe"),
            ("Gemini", "Gemini.exe"),
            ("Gemini", "chrome_proxy.exe"),
            ("AI", "DSH.exe"),
        ] {
            assert_eq!(infer(name, Path::new(exe)), Category::App("开发工具"));
        }
        assert_eq!(
            infer("Excel", Path::new("EXCEL.EXE")),
            Category::App("办公学习")
        );
        for ext in ["doc", "docx", "xls", "xlsx", "ppt", "pptx"] {
            assert_eq!(
                infer("绝区零 Gemini", Path::new(&format!("三角洲.{ext}"))),
                Category::File("办公学习")
            );
        }
        assert_eq!(
            infer("我的世界", Path::new("Minecraft.mp4")),
            Category::File("视频")
        );
        assert_eq!(
            infer("DSH", Path::new("Gemini.txt")),
            Category::File("文档")
        );
    }

    #[test]
    fn old_widgets_and_custom_categories_survive_upgrade() {
        let mut c = Config::default();
        c.groups.push("文档".into());
        c.assignments.insert("a".into(), "文档".into());
        c.widgets.extend(["system".into(), "apps".into()]);
        c.positions.insert("apps".into(), (1450, 210));
        upgrade_groups(&mut c);
        restore_widget(&mut c, &[]);
        assert_eq!(c.assignments["a"], "文档（自建）");
        assert!(c.pinned("办公学习"));
        assert_eq!(c.positions["apps:办公学习"], (1450, 210));
        assert_eq!(groups(&c).filter(|n| *n == "文档").count(), 1);
        let old = c.widgets.clone();
        restore_widget(&mut c, &[]);
        assert_eq!(old, c.widgets);
    }
    #[test]
    fn shortcuts_use_the_target_file_type() -> Result<()> {
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() }
            }
        }
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        let _com = Apartment;
        let dir = crate::config::data_dir()?.join("link-types");
        fs::create_dir_all(&dir)?;
        for (filename, group) in [
            ("Word.docx", "办公学习"),
            ("PowerPoint.pptx", "办公学习"),
            ("office.txt", "文档"),
            ("vlc.mp4", "视频"),
        ] {
            let path = dir.join(filename);
            fs::write(&path, [])?;
            let shortcut = path.with_extension("lnk");
            unsafe {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(&HSTRING::from(path.as_os_str()))?;
                let pf: IPersistFile = link.cast()?;
                pf.Save(&HSTRING::from(shortcut.as_os_str()), true)?;
            }
            assert_eq!(classify(&shortcut, "Word"), (Category::File(group), false));
        }
        Ok(())
    }
}
