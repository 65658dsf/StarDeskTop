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

pub const APP_GROUPS: [&str; 9] = [
    "办公学习",
    "开发工具",
    "影音娱乐",
    "社交沟通",
    "游戏",
    "创意设计",
    "浏览器",
    "系统工具",
    "其他应用",
];
pub const FILE_GROUPS: [&str; 11] = [
    "文档",
    "图片",
    "视频",
    "音频",
    "设计文件",
    "代码文件",
    "压缩包",
    "安装包",
    "文件夹",
    "网页链接",
    "其他文件",
];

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

fn known_dir(id: &GUID) -> Option<PathBuf> {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Category {
    App(&'static str),
    File(&'static str),
}
impl Category {
    fn group(self) -> &'static str {
        match self {
            Self::App(name) | Self::File(name) => name,
        }
    }
}

fn game_alias(s: &str) -> bool {
    matches!(s, "zzz" | "pcl" | "hmcl" | "pcl2" | "pcl-ce")
        || [
            "绝区零",
            "zenlesszonezero",
            "zenless zone zero",
            "星布谷地",
            "三角洲",
            "delta force",
            "delta_force",
            "deltaforce",
            "我的世界",
            "minecraft",
            "pcl2_",
            "pcl2-",
            "hmcl-",
            "mihoyo launcher",
            "hoyoplay",
            "米哈游启动器",
        ]
        .iter()
        .any(|word| s.contains(word))
}
fn dev_alias(s: &str) -> bool {
    s == "dsh"
        || s.starts_with("dsh-")
        || s.starts_with("dsh ")
        || [
            "deepseek harness",
            "deepseek-harness",
            "deepseek",
            "gemini",
            "chatgpt",
            "claude",
            "codex",
            "通义灵码",
            "豆包",
            "影刀",
        ]
        .iter()
        .any(|word| s.contains(word))
}
fn infer(name: &str, target: &Path) -> Category {
    use Category::{App, File};
    let ext = extension(target);
    let lower = name.to_lowercase();
    let exe = target
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    // Match file types before app names. Only actual launchers, their shortcuts
    // and known game JARs get the special app-level rules.
    match ext.as_str() {
        "exe" | "com" | "appref-ms" | "msc" | "cpl" | "lnk" => {}
        "jar" if game_alias(&exe) || game_alias(&lower) => return App("游戏"),
        "url" | "website" | "webloc" if game_alias(&lower) || game_alias(&exe) => {
            return App("游戏")
        }
        "url" | "website" | "webloc" if dev_alias(&lower) || dev_alias(&exe) => {
            return App("开发工具")
        }
        "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "ppsm" | "pot" | "potx" | "odp" | "key"
        | "dps" | "xls" | "xlsx" | "xlsm" | "xlsb" | "xlt" | "xltx" | "ods" | "csv" | "tsv"
        | "numbers" | "et" | "doc" | "docx" | "docm" | "dot" | "dotx" | "odt" | "wps" | "pages" => {
            return File("办公学习")
        }
        "pdf" | "rtf" | "txt" | "md" | "epub" | "mobi" | "xmind" | "log" | "chm" | "one" => {
            return File("文档")
        }
        "rs" | "go" | "py" | "pyw" | "cpp" | "hpp" | "h" | "c" | "js" | "ts" | "jsx" | "tsx"
        | "java" | "cs" | "json" | "sln" | "code-workspace" | "toml" | "sql" | "bat" | "cmd"
        | "ps1" | "sh" | "xml" | "html" | "css" | "yaml" | "yml" => return File("代码文件"),
        "avi" | "webm" | "mp4" | "mkv" | "mov" | "m4v" | "wmv" | "flv" | "mpeg" | "mpg" | "3gp"
        | "rmvb" | "ogv" | "m2ts" | "mpkg" => return File("视频"),
        "mp3" | "flac" | "wav" | "aac" | "m4a" | "ogg" | "wma" | "opus" | "ape" | "aiff"
        | "mid" | "midi" => return File("音频"),
        "jpg" | "png" | "svg" | "jpeg" | "webp" | "gif" | "heic" | "bmp" | "ico" | "tiff"
        | "tif" | "avif" | "jfif" | "heif" | "raw" => return File("图片"),
        "psd" | "psb" | "ai" | "blend" | "fig" | "aep" | "prproj" | "indd" | "cdr" | "dwg"
        | "sketch" => return File("设计文件"),
        "zip" | "7z" | "rar" | "iso" | "tar" | "gz" | "bz2" | "xz" | "zst" => {
            return File("压缩包")
        }
        "msi" | "appx" | "msix" | "appxbundle" | "msixbundle" | "apk" | "dmg" => {
            return File("安装包")
        }
        "url" | "website" | "webloc" => return File("网页链接"),
        _ => return File("其他文件"),
    }
    let parent = target
        .parent()
        .and_then(|p| p.file_name())
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if game_alias(&exe) || game_alias(&lower) {
        return App("游戏");
    }
    if dev_alias(&exe) || dev_alias(&lower) {
        return App("开发工具");
    }
    if matches!(
        exe.as_str(),
        "winword" | "powerpnt" | "excel" | "wps" | "et" | "wpp"
    ) {
        return App("办公学习");
    }
    if matches!(exe.as_str(), "wallpaper32" | "wallpaper64" | "geek")
        || lower.contains("wallpaper engine")
    {
        return App("系统工具");
    }
    if matches!(exe.as_str(), "launcher" | "start" | "update") {
        if game_alias(&parent) {
            return App("游戏");
        }
        if dev_alias(&parent) {
            return App("开发工具");
        }
    }
    if matches!(
        exe.as_str(),
        "code"
            | "idea"
            | "idea64"
            | "devenv"
            | "wt"
            | "cmd"
            | "git"
            | "cursor"
            | "studio64"
            | "powershell"
            | "pwsh"
            | "python"
            | "codex"
    ) {
        return Category::App(APP_GROUPS[1]);
    }
    if matches!(
        exe.as_str(),
        "qq" | "tim" | "zoom" | "lark" | "teams" | "weixin" | "wxwork"
    ) {
        return Category::App(APP_GROUPS[3]);
    }
    if matches!(
        exe.as_str(),
        "ps" | "pr" | "ae" | "au" | "ai" | "blender" | "jianyingpro"
    ) {
        return Category::App(APP_GROUPS[5]);
    }
    if target
        .to_string_lossy()
        .to_lowercase()
        .contains(r"\steamapps\common\")
    {
        return Category::App(APP_GROUPS[4]);
    }
    let rules: [(usize, &[&str]); 8] = [
        (
            3,
            &[
                "微信",
                "weixin",
                "wechat",
                "钉钉",
                "dingtalk",
                "飞书",
                "feishu",
                "telegram",
                "discord",
                "腾讯会议",
                "腾讯qq",
                "slack",
                "whatsapp",
                "qqnt",
                "skype",
                "yy语音",
                "teams",
            ],
        ),
        (
            6,
            &[
                "浏览器",
                "chrome",
                "firefox",
                "msedge",
                "microsoft edge",
                "vivaldi",
                "brave",
                "opera",
                "chromium",
                "waterfox",
            ],
        ),
        (
            1,
            &[
                "visual studio",
                "vscode",
                "codex",
                "cursor",
                "gitkraken",
                "github",
                "docker",
                "postman",
                "jetbrains",
                "webstorm",
                "clion",
                "pycharm",
                "android studio",
                "git bash",
                "terminal",
                "终端",
                "notepad++",
                "sublime",
                "rustrover",
                "rider",
                "goland",
                "intellij",
                "navicat",
                "devtools",
                "trae",
                "eclipse",
                "windsurf",
                "unity hub",
            ],
        ),
        (
            5,
            &[
                "live2d",
                "cubism editor",
                "photoshop",
                "illustrator",
                "figma",
                "adobe premiere",
                "after effects",
                "lightroom",
                "indesign",
                "blender",
                "剪映",
                "capcut",
                "davinci",
                "affinity",
                "cinema 4d",
                "coreldraw",
                "autocad",
                "画图",
                "sketch",
                "像素",
                "krita",
                "gimp",
                "设计",
            ],
        ),
        (
            4,
            &[
                "steam",
                "epicgames",
                "epic games",
                "battle.net",
                "wegame",
                "游戏",
                "原神",
                "崩坏",
                "星穹铁道",
                "英雄联盟",
                "minecraft",
                "起动器",
                "启动器",
                "riot client",
                "xbox",
                "ubisoft",
                "hoyoplay",
                "米哈游",
                "战网",
                "gog galaxy",
            ],
        ),
        (
            2,
            &[
                "音乐",
                "视频",
                "影音",
                "播放器",
                "哔哩哔哩",
                "抖音",
                "bilibili",
                "vlc",
                "spotify",
                "cloudmusic",
                "potplayer",
                "mpv",
                "qqmusic",
                "网易云",
                "酷狗",
                "爱奇艺",
                "iqiyi",
                "虎牙直播",
                "腾讯视频",
                "obs64",
                "obs studio",
                "酷我",
                "foobar2000",
            ],
        ),
        (
            0,
            &[
                "word",
                "powerpnt",
                "powerpoint",
                "office",
                "excel",
                "outlook",
                "onenote",
                "wps",
                "notion",
                "obsidian",
                "acrobat",
                "reader",
                "笔记",
                "词典",
                "文档",
                "网课",
                "课堂",
                "有道",
                "翻译",
                "邮箱",
                "邮件",
                "拾课",
                "电子税务局",
                "网银助手",
                "腾讯文档",
                "xmind",
            ],
        ),
        (
            7,
            &[
                "设置",
                "控制面板",
                "资源管理器",
                "驱动",
                "安全",
                "卫士",
                "管家",
                "压缩",
                "解压",
                "工具",
                "网盘",
                "下载",
                "迅雷",
                "easytier",
                "localsend",
                "simpletools",
                "uu远程",
                "wiztree",
                "xiberia x hub",
                "小米互联服务",
                "campus link",
                "snipaste",
                "winrar",
                "7-zip",
                "7zfm",
                "bandizip",
                "everything",
                "powertoys",
                "wallpaper",
                "stardesk",
                "v2ray",
                "clash",
                "remote",
                "todesk",
                "向日葵",
                "rustdesk",
                "nvidia",
                "geforce",
                "calculator",
                "计算器",
                "磁盘",
                "回收站",
                "截图",
                "百度网盘",
                "onedrive",
            ],
        ),
    ];
    for label in [&exe, &lower, &parent] {
        for (idx, words) in rules {
            if words.iter().any(|word| label.contains(word)) {
                return Category::App(APP_GROUPS[idx]);
            }
        }
    }
    App("其他应用")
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

fn shell_icon(path: &Path) -> Option<String> {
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

pub fn scan(cfg: &Config) -> Vec<Entry> {
    use std::os::windows::fs::MetadataExt;
    let mut seen = HashSet::new();
    let mut paths = vec![];
    for id in [&FOLDERID_Desktop, &FOLDERID_PublicDesktop] {
        if let Some(dir) = known_dir(id) {
            for e in fs::read_dir(dir).into_iter().flatten().flatten() {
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
            .filter(|p| p.exists())
            .map(|p| (p.clone(), true)),
    );
    let mut entries = vec![];
    for (path, added) in paths {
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

#[cfg(test)]
mod tests {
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
