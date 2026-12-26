use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};
use windows::{core::HSTRING, Win32::Storage::FileSystem::*};

const ASSETS: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/assets.rs"));
pub const CARD_TITLE: &str = "自定义卡片";
pub const WIDGETS: [(&str, i32, i32, i32, i32); 5] = [
    ("clock", 296, 150, 0, 0),
    ("calendar", 296, 304, 0, 166),
    ("system", 296, 272, 0, 486),
    ("note", 296, 222, 314, 0),
    ("custom", 296, 272, 314, 238),
];

pub const GROUP_COLUMNS: usize = 4;
pub const GROUP_PAGE: usize = GROUP_COLUMNS * 4;
pub fn group_key(name: &str) -> String {
    format!("apps:{name}")
}
pub fn group_name(key: &str) -> Option<&str> {
    key.strip_prefix("apps:").filter(|name| !name.is_empty())
}
/// Number of columns and visible items, keeping space for page controls.
pub fn group_grid(width: f32, height: f32, count: usize) -> (usize, usize) {
    let columns = ((width - 22.) / 76.).floor().max(2.) as usize;
    let rows = |footer: f32| ((height - 57. - footer) / 59.).floor().max(1.) as usize;
    let footer = if count > columns * rows(0.) { 32. } else { 0. };
    (columns, columns * rows(footer))
}
pub fn group_height(count: usize) -> i32 {
    let rows = count.clamp(1, GROUP_PAGE).div_ceil(GROUP_COLUMNS);
    58 + rows as i32 * 59 + if count > GROUP_PAGE { 32 } else { 0 }
}

#[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconMode {
    #[default]
    Auto,
    Hide,
    Show,
}

#[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateSource {
    #[default]
    Auto,
    Mainland,
    GitHub,
}

#[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupLevel {
    #[default]
    Highest,
    Normal,
}

#[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuStyle {
    #[default]
    Auto,
    Classic,
    Compact,
}
impl MenuStyle {
    pub fn compact(self, build: u32) -> bool {
        self == Self::Compact || (self == Self::Auto && build >= 22000)
    }
}
impl IconMode {
    /// None releases our override and restores the original Explorer state.
    pub fn requested(self, has_visible_group: bool) -> Option<bool> {
        match self {
            Self::Auto => has_visible_group.then_some(true),
            Self::Hide => Some(true),
            Self::Show => Some(false),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GroupStyle {
    pub name: String,
    pub icon: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub key: String,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub imports: Vec<PathBuf>,
    pub favorites: Vec<String>,
    pub current: Option<String>,
    pub widgets: Vec<String>,
    /// The custom card never changes the standalone "system" monitor.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub custom_layout: Vec<Tile>,
    pub positions: BTreeMap<String, (i32, i32)>,
    pub sizes: BTreeMap<String, (i32, i32)>,
    pub collapsed: std::collections::BTreeSet<String>,
    pub groups: Vec<String>,
    // Keys remain stable for automatic classification, saved positions and overrides.
    pub group_styles: BTreeMap<String, GroupStyle>,
    pub additions: Vec<PathBuf>,
    pub assignments: BTreeMap<String, String>,
    pub note: String,
    pub locked: bool,
    pub tray: bool,
    // Only the preferred privilege level lives in settings. Windows owns the
    // actual switch, so copying a profile can never enable a logon task.
    pub startup_level: StartupLevel,
    pub auto_update_check: bool,
    pub update_source: UpdateSource,
    pub glass: bool,
    pub follow: bool,
    pub system_accent: bool,
    pub menu_style: MenuStyle,
    pub auto_scan: bool,
    pub desktop_icons: IconMode,
    pub extension: bool,
    pub opacity: u8,
    pub muted: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            imports: vec![],
            favorites: vec![],
            current: None,
            widgets: vec![],
            custom_layout: vec![],
            positions: Default::default(),
            sizes: Default::default(),
            collapsed: Default::default(),
            groups: vec![],
            group_styles: BTreeMap::new(),
            additions: vec![],
            assignments: Default::default(),
            note: String::new(),
            locked: false,
            tray: true,
            startup_level: StartupLevel::default(),
            auto_update_check: true,
            update_source: UpdateSource::Auto,
            glass: true,
            follow: true,
            system_accent: false,
            menu_style: MenuStyle::Auto,
            auto_scan: true,
            desktop_icons: IconMode::Auto,
            extension: true,
            opacity: 88,
            muted: true,
        }
    }
}

pub fn data_dir() -> Result<PathBuf> {
    let p =
        PathBuf::from(env::var_os("LOCALAPPDATA").context("缺少用户数据目录")?).join("StarDesk");
    let p = if cfg!(test) {
        env::current_dir()?.join(format!(".tools/test-{}", std::process::id()))
    } else {
        p
    };
    Ok(p)
}

pub fn install_ui(data: &Path) -> Result<PathBuf> {
    let ui = data.join("ui");
    // Compare the installed assets in chunks, without allocating a second 4K video.
    let mut buffer = vec![0; 64 * 1024];
    for &(name, bytes) in ASSETS {
        let p = ui.join(name);
        let installed = fs::File::open(&p).is_ok_and(|mut file| {
            file.metadata().is_ok_and(|m| m.len() == bytes.len() as u64)
                && bytes.chunks(buffer.len()).all(|chunk| {
                    let part = &mut buffer[..chunk.len()];
                    file.read_exact(part).is_ok() && part == chunk
                })
        });
        if !installed {
            fs::create_dir_all(p.parent().context("内置资源目录无效")?)?;
            fs::write(p, bytes)?;
        }
    }
    Ok(ui)
}

impl Config {
    // A folded card only measures 48 DIPs tall. Pagination must still use
    // the expanded grid so that a drop reveals the correct page on reopen.
    pub fn group_capacity(&self, key: &str, width: f32, height: f32, count: usize) -> usize {
        let height = if self.collapsed.contains(key) {
            self.sizes
                .get(key)
                .map_or_else(|| group_height(count), |s| s.1) as f32
        } else {
            height
        };
        group_grid(width, height, count).1
    }
    pub fn group_label<'a>(&'a self, key: &'a str) -> &'a str {
        self.group_styles.get(key).map_or(key, |s| s.name.as_str())
    }
    pub fn pinned(&self, group: &str) -> bool {
        self.widgets
            .iter()
            .any(|key| group_name(key) == Some(group))
    }
    pub fn pinned_groups(&self) -> impl Iterator<Item = &str> {
        self.widgets.iter().filter_map(|k| group_name(k))
    }
    pub fn read(data: &Path) -> Result<Self> {
        let p = data.join("settings.json");
        if !p.exists() {
            return Ok(Self::default());
        }
        serde_json::from_slice(&fs::read(&p)?)
            .with_context(|| format!("无法读取 {}，请检查配置内容", p.display()))
    }
    pub fn save(&self, data: &Path) -> Result<()> {
        let tmp = data.join("settings.next");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        unsafe {
            MoveFileExW(
                &HSTRING::from(tmp.as_os_str()),
                &HSTRING::from(data.join("settings.json").as_os_str()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )?
        }
        Ok(())
    }
}
