use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};
use windows::{core::HSTRING, Win32::Storage::FileSystem::*};

mod studio;
pub use studio::*;

pub const CARD_TITLE: &str = "自定义卡片";
pub const WIDGETS: [(&str, i32, i32, i32, i32); 11] = [
    ("clock", 296, 150, 0, 0),
    ("calendar", 296, 304, 0, 166),
    ("system", 296, 272, 0, 486),
    ("note", 296, 222, 314, 0),
    ("custom", 296, 272, 314, 238),
    ("weather", 296, 196, 628, 0),
    ("todo", 296, 252, 628, 212),
    ("countdown", 296, 198, 628, 480),
    ("pomodoro", 296, 198, 942, 0),
    ("music", 296, 161, 942, 214),
    ("gpu", 296, 173, 942, 391),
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
pub enum ExitBehavior {
    #[default]
    Ask,
    Stop,
    Keep,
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

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Smooth,
    Standard,
    #[default]
    High,
    Ultra,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Utilities {
    pub clipboard: bool,
    pub snip: bool,
    /// Zero keeps history until manually cleared or the storage limit is reached.
    pub retention_minutes: u32,
    pub gif: bool,
    pub quality: Quality,
}
impl Default for Utilities {
    fn default() -> Self {
        Self {
            clipboard: false,
            snip: false,
            retention_minutes: 7 * 1440,
            gif: false,
            quality: Quality::High,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub utilities: Utilities,
    pub studio: Studio,
    pub imports: Vec<PathBuf>,
    /// Also remember the last library outside Wallpapers, in case it is deleted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initialized_defaults: Option<PathBuf>,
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
    pub exit_behavior: ExitBehavior,
    // Only the preferred privilege level lives in settings. Windows owns the
    // actual switch, so copying a profile can never enable a logon task.
    pub startup_level: StartupLevel,
    pub auto_update_check: bool,
    pub auto_install_updates: bool,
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
            utilities: Utilities::default(),
            studio: Studio::default(),
            imports: vec![],
            initialized_defaults: None,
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
            exit_behavior: ExitBehavior::Ask,
            startup_level: StartupLevel::default(),
            auto_update_check: true,
            auto_install_updates: true,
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
        // A long test run can reuse a PID. Never load an earlier run's profile.
        static RUN: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
        let run = RUN.get_or_init(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        });
        env::current_dir()?.join(format!(".tools/test-{}-{run}", std::process::id()))
    } else {
        p
    };
    fs::create_dir_all(&p).context("无法创建用户数据目录")?;
    Ok(p)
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
    fn decode(bytes: &[u8]) -> Result<Self> {
        let mut cfg: Self = serde_json::from_slice(bytes)?;
        cfg.auto_install_updates &= cfg.auto_update_check;
        cfg.validate()?;
        Ok(cfg)
    }
    #[cfg(test)]
    pub fn read(data: &Path) -> Result<Self> {
        let path = data.join("settings.json");
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        Self::decode(&read_limited(&path)?)
            .with_context(|| format!("无法读取 {}，请检查配置内容", path.display()))
    }
    /// Only recover parse errors. An unreadable profile must not be replaced.
    pub fn recover(data: &Path) -> Result<(Self, Option<String>)> {
        let path = data.join("settings.json");
        if !path.try_exists()? {
            return Ok((Self::default(), None));
        }
        let raw = read_limited(&path)?;
        match Self::decode(&raw) {
            Ok(cfg) => {
                // The rolling previous file changes after every save. Keep the
                // original bytes, including unknown keys, for a one-time rollback.
                #[derive(Deserialize)]
                struct Header {
                    studio: Option<serde::de::IgnoredAny>,
                }
                let original = data.join("settings.before-studio.json");
                if !original.try_exists()?
                    && serde_json::from_slice::<Header>(&raw)?.studio.is_none()
                {
                    atomic_with_flags(&original, &raw, MOVEFILE_WRITE_THROUGH)
                        .context("无法保留升级前的配置，原文件未修改")?;
                }
                Ok((cfg, None))
            }
            Err(error) => {
                let backup = read_limited(&data.join("settings.previous.json"))
                    .ok()
                    .and_then(|raw| Self::decode(&raw).ok());
                let damaged = data.join(format!(
                    "settings.damaged-{:032x}.json",
                    windows::core::GUID::new()?.to_u128()
                ));
                atomic(&damaged, &raw).context("无法保留受损配置，已中止恢复")?;
                let (cfg, msg) = if let Some(previous) = backup {
                    (
                        previous,
                        "配置已损坏，已恢复上次可用的设置。原文件已保留。".to_string(),
                    )
                } else {
                    (
                        Self::default(),
                        format!("{error}。原文件已保留，可从桌面方案导入备份。"),
                    )
                };
                cfg.save(data)?;
                Ok((cfg, Some(msg)))
            }
        }
    }
    pub fn save(&self, data: &Path) -> Result<()> {
        let path = data.join("settings.json");
        let bytes = serde_json::to_vec_pretty(self)?;
        anyhow::ensure!(bytes.len() <= MAX_SETTINGS, "设置大于 32 MiB，无法保存");
        if path.try_exists()? {
            let previous = read_limited(&path)?;
            if previous == bytes {
                return Ok(());
            }
            if Self::decode(&previous).is_ok() {
                atomic(&data.join("settings.previous.json"), &previous)?;
            }
        } else {
            atomic(&data.join("settings.previous.json"), &bytes)?;
        }
        atomic(&path, &bytes)
    }
}

const MAX_SETTINGS: usize = 32 * 1024 * 1024;
fn read_limited(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(MAX_SETTINGS as u64 + 1)
        .read_to_end(&mut data)?;
    anyhow::ensure!(data.len() <= MAX_SETTINGS, "配置文件大于 32 MiB");
    Ok(data)
}
pub(crate) fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_with_flags(
        path,
        bytes,
        MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
    )
}
fn atomic_with_flags(path: &Path, bytes: &[u8], flags: MOVE_FILE_FLAGS) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_file_name(format!(
        ".stardesk-{:032x}.tmp",
        windows::core::GUID::new()?.to_u128()
    ));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        unsafe {
            MoveFileExW(
                &HSTRING::from(tmp.as_os_str()),
                &HSTRING::from(path.as_os_str()),
                flags,
            )?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
