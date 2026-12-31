//! Independent, portable desktop presets. Content (notes, tasks, files) is
//! shared. Switching a layout must never roll back a document or an update.
use super::*;
use anyhow::{bail, ensure};
use std::collections::BTreeSet;

#[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    #[default]
    Primary,
    Mirror,
    Span,
    Separate,
}
#[derive(Default, Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screens {
    pub mode: DisplayMode,
    /// Device name -> wallpaper ID. Never index by enumeration order.
    pub assignments: BTreeMap<String, String>,
}
#[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Battery {
    #[default]
    Normal,
    Slow,
    Pause,
}
#[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Power {
    pub fullscreen: bool,
    pub lock: bool,
    pub battery: Battery,
    /// 0 follows the source.
    pub fps: u8,
    pub preview_fps: u8,
}
#[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    Library,
    Recent,
    Imported,
    Title,
    Resolution,
}
#[derive(Default, Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    /// None inherits the global opacity.
    pub opacity: Option<u8>,
    pub radius: Option<u8>,
    pub tint: Option<u32>,
    pub text: Option<u32>,
    pub font: u8,
    pub glass: Option<u8>,
}
impl Theme {
    pub fn radius(&self) -> u8 {
        self.radius.unwrap_or(20).min(40)
    }
    pub fn alpha(&self, inherited: u8) -> u8 {
        ((self.opacity.unwrap_or(inherited).clamp(50, 100) as u16 * 255 + 50) / 100) as u8
    }
}
#[derive(Default, Debug, Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rotation {
    #[default]
    Off,
    Sequence,
    Random,
    DayNight,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    pub mode: Rotation,
    pub minutes: u16,
    /// Empty uses available local favorites, then the whole local library.
    pub items: Vec<String>,
    pub day: Option<String>,
    pub night: Option<String>,
    pub sunrise: u16,
    pub sunset: u16,
}
impl Default for Playlist {
    fn default() -> Self {
        Self {
            mode: Rotation::Off,
            minutes: 30,
            items: vec![],
            day: None,
            night: None,
            sunrise: 7 * 60,
            sunset: 19 * 60,
        }
    }
}

pub fn in_period(now: u16, from: u16, until: u16) -> bool {
    if from <= until {
        (from..until).contains(&now)
    } else {
        now >= from || now < until
    }
}
impl Playlist {
    pub fn scheduled(&self, minutes: u16) -> Option<&str> {
        if in_period(minutes, self.sunrise, self.sunset) {
            self.day.as_deref()
        } else {
            self.night.as_deref()
        }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=1440).contains(&self.minutes),
            "轮播间隔应为 1 至 1440 分钟"
        );
        ensure!(
            self.sunrise < 1440 && self.sunset < 1440 && self.sunrise != self.sunset,
            "昼夜起始时间无效"
        );
        Ok(())
    }
}
#[derive(Default, Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grouping {
    pub groups: Vec<String>,
    pub styles: BTreeMap<String, GroupStyle>,
    pub assignments: BTreeMap<String, String>,
}
#[derive(Default, Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    // Ordinary move/resize undo should not undo later changes to group membership.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grouping: Option<Grouping>,
    pub widgets: Vec<String>,
    pub custom_layout: Vec<Tile>,
    pub positions: BTreeMap<String, (i32, i32)>,
    pub sizes: BTreeMap<String, (i32, i32)>,
    pub collapsed: BTreeSet<String>,
    pub styles: BTreeMap<String, Theme>,
    pub locked: bool,
    pub opacity: u8,
    pub desktop_icons: IconMode,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Desktop {
    pub layout: Layout,
    pub wallpaper: Option<String>,
    pub muted: bool,
    pub screens: Screens,
    pub power: Power,
    pub playlist: Playlist,
    pub glass: bool,
    pub follow: bool,
}
#[derive(Default, Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    /// Local minute of day. A process rule wins over a time rule.
    pub time: Option<u16>,
    pub process: String,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub desktop: Desktop,
    #[serde(default)]
    pub rule: Rule,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub text: String,
    pub done: bool,
}

#[derive(Default, Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Studio {
    pub profiles: Vec<Profile>,
    pub active: Option<String>,
    pub automation: bool,
    pub history: Vec<Layout>,
    pub styles: BTreeMap<String, Theme>,
    pub screens: Screens,
    pub power: Power,
    pub playlist: Playlist,
    pub order: Order,
    pub tags: BTreeMap<String, Vec<String>>,
    pub recent: Vec<String>,
    pub hover: bool,
    pub hotkeys: bool,
    pub bindings: BTreeMap<String, String>,
    pub tasks: Vec<Task>,
    pub countdown: Option<u16>,
    pub focus: Option<u16>,
    pub rest: Option<u16>,
    pub city: String,
    /// Latitude and longitude in 0.0001 degrees. Older profiles only have a city name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city_point: Option<[i32; 2]>,
    /// False in new and pre-switch profiles. Keep the manual city as a fallback.
    pub manual_weather: bool,
    pub welcomed: bool,
}

impl Studio {
    pub fn remember(&mut self, id: &str) {
        self.recent.retain(|v| v != id);
        self.recent.insert(0, id.into());
        self.recent.truncate(256);
    }
    pub fn style(&self, key: &str) -> Theme {
        self.styles.get(key).cloned().unwrap_or_default()
    }
    pub fn forget(&mut self, id: &str) {
        self.tags.remove(id);
        self.recent.retain(|v| v != id);
        self.screens.assignments.retain(|_, v| v != id);
        fn remove(list: &mut Playlist, id: &str) {
            list.items.retain(|v| v != id);
            if list.day.as_deref() == Some(id) {
                list.day = None;
            }
            if list.night.as_deref() == Some(id) {
                list.night = None;
            }
            if list.mode == Rotation::DayNight && (list.day.is_none() || list.night.is_none()) {
                list.mode = Rotation::Off;
            }
        }
        remove(&mut self.playlist, id);
        for p in &mut self.profiles {
            remove(&mut p.desktop.playlist, id);
            p.desktop.screens.assignments.retain(|_, v| v != id);
            if p.desktop.wallpaper.as_deref() == Some(id) {
                p.desktop.wallpaper = None;
            }
        }
    }
    pub fn automatic_profile(&self, minute: u16, running: &BTreeSet<String>) -> Option<usize> {
        if !self.automation {
            return None;
        }
        let proc = self.profiles.iter().position(|p| {
            !p.rule.process.is_empty() && running.contains(&p.rule.process.to_lowercase())
        });
        proc.or_else(|| {
            self.profiles
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    p.rule
                        .time
                        .map(|start| (((minute as u32 + 1440 - start as u32 % 1440) % 1440), i))
                })
                .min()
                .map(|(_, i)| i)
        })
    }
}
impl Config {
    // If a legacy import is copied into Wallpapers, references to the old
    // external path must move together. Keep list order when merging items.
    pub fn relink_wall(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        let replace = |key: &mut String| {
            if key == old {
                *key = new.into()
            }
        };
        let list = |items: &mut Vec<String>| {
            let mut seen = false;
            items.retain_mut(|id| {
                replace(id);
                id != new || !std::mem::replace(&mut seen, true)
            });
        };
        let update =
            |current: &mut Option<String>, screens: &mut Screens, playlist: &mut Playlist| {
                for key in [current, &mut playlist.day, &mut playlist.night]
                    .into_iter()
                    .flatten()
                {
                    replace(key);
                }
                list(&mut playlist.items);
                for key in screens.assignments.values_mut() {
                    replace(key);
                }
            };
        list(&mut self.favorites);
        list(&mut self.studio.recent);
        if let Some(tags) = self.studio.tags.remove(old) {
            let target = self.studio.tags.entry(new.into()).or_default();
            for tag in tags {
                if target.len() < 12 && !target.contains(&tag) {
                    target.push(tag);
                }
            }
        }
        update(
            &mut self.current,
            &mut self.studio.screens,
            &mut self.studio.playlist,
        );
        for profile in &mut self.studio.profiles {
            let d = &mut profile.desktop;
            update(&mut d.wallpaper, &mut d.screens, &mut d.playlist);
        }
    }
    pub fn layout(&self) -> Layout {
        Layout {
            grouping: None,
            widgets: self.widgets.clone(),
            custom_layout: self.custom_layout.clone(),
            positions: self.positions.clone(),
            sizes: self.sizes.clone(),
            collapsed: self.collapsed.clone(),
            styles: self.studio.styles.clone(),
            locked: self.locked,
            opacity: self.opacity,
            desktop_icons: self.desktop_icons,
        }
    }
    fn layout_with_groups(&self) -> Layout {
        let mut layout = self.layout();
        layout.grouping = Some(Grouping {
            groups: self.groups.clone(),
            styles: self.group_styles.clone(),
            assignments: self.assignments.clone(),
        });
        layout
    }
    pub fn checkpoint(&mut self) {
        self.record(self.layout());
    }
    pub fn checkpoint_groups(&mut self) {
        self.record(self.layout_with_groups());
    }
    fn record(&mut self, snapshot: Layout) {
        let history = &mut self.studio.history;
        if history.first() != Some(&snapshot) {
            history.insert(0, snapshot);
            history.truncate(10);
        }
    }
    pub fn restore_layout(&mut self, layout: Layout) {
        if let Some(grouping) = layout.grouping {
            self.groups = grouping.groups;
            self.group_styles = grouping.styles;
            self.assignments = grouping.assignments;
        }
        self.widgets = layout.widgets;
        self.custom_layout = layout.custom_layout;
        self.positions = layout.positions;
        self.sizes = layout.sizes;
        self.collapsed = layout.collapsed;
        self.studio.styles = layout.styles;
        self.locked = layout.locked;
        self.opacity = layout.opacity.clamp(50, 100);
        self.desktop_icons = layout.desktop_icons;
    }
    pub fn snapshot(&self) -> Desktop {
        Desktop {
            layout: self.layout_with_groups(),
            wallpaper: self.current.clone(),
            muted: self.muted,
            screens: self.studio.screens.clone(),
            power: self.studio.power,
            playlist: self.studio.playlist.clone(),
            glass: self.glass,
            follow: self.follow,
        }
    }
    pub fn store_profile(&mut self, name: &str, replace: bool) -> Result<()> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 32 && !name.contains(char::is_control),
            "请输入 1 至 32 个字符的方案名称"
        );
        let desktop = self.snapshot();
        let list = &mut self.studio.profiles;
        if let Some(item) = list.iter_mut().find(|p| p.name == name) {
            ensure!(replace, "同名方案已存在，点击「覆盖」可保存当前桌面");
            item.desktop = desktop;
        } else {
            ensure!(list.len() < 64, "最多可保存 64 个方案");
            list.push(Profile {
                name: name.into(),
                desktop,
                rule: Rule::default(),
            });
        }
        self.studio.active = Some(name.into());
        Ok(())
    }
    pub fn apply_profile(&mut self, index: usize) -> Result<()> {
        let p = self
            .studio
            .profiles
            .get(index)
            .context("方案已移除")?
            .clone();
        self.restore_snapshot(p.desktop, Some(p.name));
        Ok(())
    }
    pub fn restore_snapshot(&mut self, desktop: Desktop, name: Option<String>) {
        self.checkpoint_groups();
        self.restore_layout(desktop.layout);
        self.current = desktop.wallpaper;
        self.muted = desktop.muted;
        self.glass = desktop.glass;
        self.follow = desktop.follow;
        self.studio.power = desktop.power;
        self.studio.screens = desktop.screens;
        self.studio.playlist = desktop.playlist;
        self.studio.active = name;
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.studio.profiles.len() <= 64 && self.studio.history.len() <= 10,
            "方案或历史记录数量过多"
        );
        ensure!(
            self.studio.tasks.len() <= 512 && self.studio.city.chars().count() <= 80,
            "组件配置过长"
        );
        if let Some([lat, lon]) = self.studio.city_point {
            ensure!(
                !self.studio.city.is_empty()
                    && (-900_000..=900_000).contains(&lat)
                    && (-1_800_000..=1_800_000).contains(&lon),
                "天气城市坐标无效"
            );
        }
        let valid_power = |p: Power| {
            [p.fps, p.preview_fps]
                .into_iter()
                .all(|rate| matches!(rate, 0 | 15 | 30 | 60))
        };
        ensure!(valid_power(self.studio.power), "帧率上限无效");
        ensure!(
            [self.studio.countdown, self.studio.rest, self.studio.focus]
                .into_iter()
                .flatten()
                .all(|v| (1..=1440).contains(&v)),
            "计时时长无效"
        );
        ensure!(
            self.studio
                .tasks
                .iter()
                .all(|t| !t.text.trim().is_empty() && t.text.chars().count() <= 100),
            "待办事项内容无效"
        );
        ensure!(
            self.studio
                .tags
                .values()
                .all(|tags| tags.len() <= 12 && tags.iter().all(|t| t.chars().count() <= 24)),
            "标签内容无效"
        );
        self.studio.playlist.validate()?;
        let check = |l: &Layout| -> Result<()> {
            ensure!(
                l.custom_layout.len() <= 1024 && l.widgets.len() <= 1024,
                "组件数量过多"
            );
            ensure!(
                l.positions
                    .values()
                    .all(|&(x, y)| x.unsigned_abs() <= 1_000_000 && y.unsigned_abs() <= 1_000_000),
                "组件位置无效"
            );
            ensure!(
                l.sizes
                    .values()
                    .all(|&(x, y)| (1..=100_000).contains(&x) && (1..=100_000).contains(&y)),
                "组件大小无效"
            );
            for s in l.styles.values() {
                ensure!(
                    s.opacity.is_none_or(|a| (50..=100).contains(&a))
                        && s.radius.unwrap_or(0) <= 40
                        && s.glass.unwrap_or(0) <= 100
                        && s.font <= 3
                        && s.tint.is_none_or(|v| v <= 0xffffff)
                        && s.text.is_none_or(|v| v <= 0xffffff),
                    "组件外观无效"
                );
            }
            Ok(())
        };
        check(&self.layout())?;
        for h in &self.studio.history {
            check(h)?;
        }
        let mut names = BTreeSet::new();
        for p in &self.studio.profiles {
            ensure!(
                !p.name.trim().is_empty() && p.name.chars().count() <= 32 && names.insert(&p.name),
                "方案名无效或重复"
            );
            ensure!(p.rule.time.is_none_or(|v| v < 1440), "方案时间无效");
            ensure!(valid_power(p.desktop.power), "方案帧率上限无效");
            check(&p.desktop.layout)?;
            p.desktop.playlist.validate()?;
        }
        Ok(())
    }
    pub fn export(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let data = serde_json::to_vec_pretty(&serde_json::json!({
            "format":"StarDesk.Windows", "version":1, "settings":self
        }))?;
        ensure!(data.len() <= MAX_SETTINGS, "备份大于 32 MiB");
        atomic(path, &data)
    }
    pub fn import(path: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct Backup {
            format: String,
            version: u32,
            settings: serde_json::Value,
        }
        let b: Backup = serde_json::from_slice(&read_limited(path)?)
            .context("请选择 StarDesk 导出的配置备份")?;
        ensure!(
            b.format == "StarDesk.Windows" && b.version == 1,
            "不支持此备份版本或平台"
        );
        for key in [
            "widgets",
            "note",
            "favorites",
            "groups",
            "positions",
            "studio",
        ] {
            if b.settings.get(key).is_none() {
                bail!("备份缺少 {key}");
            }
        }
        let mut cfg: Self = serde_json::from_value(b.settings)?;
        cfg.validate()?;
        cfg.auto_install_updates &= cfg.auto_update_check;
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles_restore_group_membership_and_share_source_files() -> Result<()> {
        let mut c = Config::default();
        c.groups.push("课程".into());
        c.assignments.insert("editor".into(), "课程".into());
        c.store_profile("学习", false)?;
        c.groups = vec!["绘画".into()];
        c.assignments.insert("editor".into(), "绘画".into());
        c.additions.push("manual.lnk".into());
        c.store_profile("设计", false)?;
        c.apply_profile(0)?;
        assert_eq!(c.groups, ["课程"]);
        assert_eq!(c.assignments["editor"], "课程");
        assert_eq!(c.additions.len(), 1);
        let layout = c.studio.history.remove(0);
        c.restore_layout(layout);
        assert_eq!(c.assignments["editor"], "绘画");
        c.checkpoint();
        c.assignments.remove("editor");
        let layout = c.studio.history.remove(0);
        c.restore_layout(layout);
        assert!(c.assignments.is_empty());
        Ok(())
    }

    #[test]
    fn invalid_playback_and_theme_options_cannot_be_imported() -> Result<()> {
        let mut c = Config::default();
        c.studio.countdown = Some(0);
        assert!(c.validate().is_err());
        c.studio.countdown = None;
        c.studio.styles.insert(
            "clock".into(),
            Theme {
                tint: Some(0xff00ff00),
                ..Default::default()
            },
        );
        assert!(c.validate().is_err());
        c.studio.styles.clear();
        c.store_profile("学习", false)?;
        c.studio.profiles[0].desktop.power.fps = 255;
        assert!(c.validate().is_err());
        Ok(())
    }
    #[test]
    fn old_and_new_profiles_share_content() -> Result<()> {
        let mut c: Config =
            serde_json::from_str(r#"{"widgets":["clock","apps:文档"],"note":"v1"}"#)?;
        c.current = Some("morning".into());
        c.positions.insert("clock".into(), (-30, 24));
        c.store_profile("工作", false)?;
        assert!(c.store_profile(" 工作 ", false).is_err());
        c.widgets.clear();
        c.current = None;
        c.note = "v2".into();
        c.muted = false;
        c.studio.power.fullscreen = true;
        c.store_profile("游戏", false)?;
        c.apply_profile(0)?;
        assert_eq!(c.note, "v2");
        assert_eq!(c.current.as_deref(), Some("morning"));
        assert!(c.pinned("文档") && c.muted && !c.studio.power.fullscreen);
        c.apply_profile(1)?;
        assert!(
            c.current.is_none() && c.widgets.is_empty() && !c.muted && c.studio.power.fullscreen
        );
        for i in 0..25 {
            c.opacity = i + 60;
            c.checkpoint();
        }
        assert_eq!(c.studio.history.len(), 10);
        Ok(())
    }
    #[test]
    fn automation_wraps_at_midnight_and_prioritizes_processes() -> Result<()> {
        assert!(in_period(2, 1200, 90));
        assert!(!in_period(90, 1200, 90));
        let mut c = Config::default();
        for name in ["day", "night", "game"] {
            c.store_profile(name, false)?;
        }
        let s = &mut c.studio;
        s.profiles[0].rule.time = Some(480);
        s.profiles[1].rule.time = Some(1320);
        s.profiles[2].rule.process = "Game.exe".into();
        let empty = BTreeSet::new();
        assert_eq!(s.automatic_profile(10, &empty), None);
        s.automation = true;
        assert_eq!(s.automatic_profile(10, &empty), Some(1));
        assert_eq!(s.automatic_profile(480, &empty), Some(0));
        assert_eq!(
            s.automatic_profile(900, &BTreeSet::from(["game.exe".into()])),
            Some(2)
        );
        Ok(())
    }
    #[test]
    fn upgrading_preserves_the_exact_original_once() -> Result<()> {
        let dir = data_dir()?.join("upgrade");
        fs::create_dir_all(&dir)?;
        let path = dir.join("settings.json");
        let previous = dir.join("settings.before-studio.json");
        let old = r#"{ "note": "保留", "favorites": ["old"], "oldKey": "studio" }"#;
        let (fresh, _) = Config::recover(&dir)?;
        fresh.save(&dir)?;
        let _ = Config::recover(&dir)?;
        assert!(!previous.exists());
        fs::write(&path, old)?;
        let (mut cfg, msg) = Config::recover(&dir)?;
        assert!(msg.is_none());
        assert_eq!(cfg.note, "保留");
        assert_eq!(fs::read_to_string(&path)?, old);
        cfg.store_profile("新桌面", false)?;
        cfg.save(&dir)?;
        cfg.note = "更新".into();
        cfg.save(&dir)?;
        let _ = Config::recover(&dir)?;
        assert_eq!(fs::read_to_string(&previous)?, old);
        fs::write(&path, r#"{"note":"第二份旧配置"}"#)?;
        assert_eq!(Config::recover(&dir)?.0.note, "第二份旧配置");
        assert_eq!(fs::read_to_string(&previous)?, old);
        Ok(())
    }
    #[test]
    fn backup_is_versioned_and_bad_settings_are_preserved() -> Result<()> {
        let dir = data_dir()?.join("configuration-backup");
        fs::create_dir_all(&dir)?;
        let export = dir.join("test.json");
        let mut c = Config {
            note: "old".into(),
            ..Default::default()
        };
        c.store_profile("night", false)?;
        c.save(&dir)?;
        c.note = "new".into();
        c.save(&dir)?;
        c.export(&export)?;
        let loaded = Config::import(&export)?;
        assert_eq!(loaded.studio, c.studio);
        assert_eq!(loaded.note, "new");
        fs::write(
            &export,
            br#"{"format":"StarDesk.Windows","version":1,"settings":{}}"#,
        )?;
        assert!(Config::import(&export).is_err());
        fs::write(dir.join("settings.json"), b"{oops")?;
        let (recovered, warning) = Config::recover(&dir)?;
        assert!(warning.is_some());
        assert_eq!(recovered.note, "old");
        assert_eq!(Config::read(&dir)?.note, "old");
        assert!(fs::read_dir(&dir)?.flatten().any(|f| f
            .file_name()
            .to_string_lossy()
            .starts_with("settings.damaged-")));
        Ok(())
    }
}
