//! Desktop controls shared by the sidebar, tray menu and global shortcuts.
mod actions;
mod automation;
pub mod places;
use crate::{
    apps,
    config::{self, Config, DisplayMode, Order, Rotation},
    dashboard, native, shortcuts, view, Desk,
};
use anyhow::{bail, ensure, Context, Result};
pub use automation::Scheduler;

#[derive(Default)]
pub struct Pane {
    pub tab: usize,
    pub editing: bool,
    pub input: Input,
    pub city: places::CityPicker,
    pub style_key: String,
    pub picker: String,
    pub key_status: Option<String>,
    pub onboarding: usize,
    pub todos_page: usize,
}
#[derive(Default)]
pub struct Input {
    pub action: String,
    pub label: String,
    pub hint: String,
    pub text: String,
    pub focus: bool,
}

pub const TABS: [&str; 8] = [
    "方案",
    "播放",
    "屏幕",
    "外观",
    "快捷键",
    "组件",
    "备份",
    "工具",
];
pub fn time_text(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}
fn parse_time(value: &str) -> Result<u16> {
    let (h, m) = value
        .trim()
        .split_once([':', '：'])
        .context("请输入 24 小时制时间，例如 08:30")?;
    let (h, m) = (h.parse::<u16>()?, m.parse::<u16>()?);
    ensure!(h < 24 && m < 60, "时间应在 00:00 至 23:59 之间");
    Ok(h * 60 + m)
}
fn palette(text: &str) -> Result<Option<u32>> {
    if text.is_empty() {
        return Ok(None);
    }
    let s = text.trim_start_matches('#');
    ensure!(
        s.len() == 6 && s.bytes().all(|v| v.is_ascii_hexdigit()),
        "请输入六位颜色值，例如 #8977FF"
    );
    Ok(Some(u32::from_str_radix(s, 16)?))
}
pub fn theme_targets(cfg: &Config) -> Vec<(&str, String)> {
    let mut keys: Vec<_> = config::WIDGETS
        .iter()
        .enumerate()
        .map(|(i, w)| (w.0, view::WIDGET_NAMES[i].1.into()))
        .collect();
    for id in cfg.widgets.iter() {
        if let Some(name) = config::group_name(id) {
            keys.push((id, cfg.group_label(name).into()));
        }
    }
    keys
}
impl Desk {
    pub fn open_tab(&mut self, tab: usize) -> Result<()> {
        self.end_edit()?;
        self.panel.modal = None;
        self.panel.studio.tab = tab.min(TABS.len() - 1);
        self.panel.reset_scroll();
        self.change_page(view::STUDIO)?;
        if !self.visible {
            self.visible = true;
            self.main.wake();
            native::show(self.main.hwnd);
        }
        self.dirty = true;
        Ok(())
    }
    fn ask(&mut self, action: &str, label: &str, hint: &str, text: impl Into<String>) {
        self.panel.studio.input = Input {
            action: action.into(),
            label: label.into(),
            hint: hint.into(),
            text: text.into(),
            focus: true,
        };
        self.panel.modal = Some(("input", String::new()));
        self.dirty = true;
    }
    pub fn focus_prompt(&mut self) {
        if self.panel.studio.input.focus && matches!(self.panel.modal, Some(("input", _))) {
            if let Some(hit) = self
                .panel
                .hits
                .get(&(self.main.hwnd.0 as usize))
                .and_then(|hits| hits.iter().find(|h| h.name == "input"))
                .cloned()
            {
                self.panel.studio.input.focus = false;
                if let Err(e) = self.edit(self.main.hwnd, &hit) {
                    self.toast(&e.to_string(), true);
                }
            }
        }
    }
    pub fn configure_keys(&mut self) {
        let status = shortcuts::register(self.main.hwnd, &self.cfg.studio)
            .err()
            .map(|e| e.to_string());
        if let Some(msg) = &status {
            self.toast(msg, true);
        }
        self.panel.studio.key_status = status;
    }
    pub(crate) fn save_keys(&mut self, next: Config) -> Result<()> {
        let h = self.main.hwnd;
        let changed =
            |i| shortcuts::binding(&self.cfg.studio, i) != shortcuts::binding(&next.studio, i);
        let desktop = self.cfg.studio.hotkeys != next.studio.hotkeys
            || (0..shortcuts::CLIPBOARD).any(changed);
        let tools = (shortcuts::CLIPBOARD..shortcuts::ACTIONS.len()).any(changed);
        let apply = || -> Result<()> {
            if desktop {
                shortcuts::register(h, &next.studio)?;
            }
            if tools {
                shortcuts::register_tools(h, &next.studio, next.utilities)?;
            }
            next.save(&self.data)
        };
        if let Err(error) = apply() {
            if desktop {
                self.configure_keys();
            }
            if tools {
                shortcuts::register_tools(h, &self.cfg.studio, self.cfg.utilities)?;
            }
            return Err(error);
        }
        self.cfg = next;
        if desktop {
            self.panel.studio.key_status = None;
        }
        Ok(())
    }
    pub fn tray(&mut self) -> Result<bool> {
        let h = self.main.hwnd;
        let id = native::tray_menu(h, &self.cfg, self.paused, self.hidden)?;
        let cmd = match id {
            1 => {
                native::show(h);
                return Ok(true);
            }
            2 => "hide",
            3 => return self.request_exit(self.cfg.exit_behavior),
            4 => "prev",
            5 => "next",
            6 => "random",
            7 => "pause",
            8 => {
                self.open_tab(0)?;
                native::show(h);
                return Ok(true);
            }
            9 => {
                self.change_page(1)?;
                native::show(h);
                if !self.panel.studio.editing {
                    self.edit_layout()?;
                }
                return Ok(true);
            }
            10 | 11 => {
                let result = if id == 10 {
                    self.open_capture(false)
                } else {
                    self.open_clipboard(false)
                };
                if let Err(e) = result {
                    self.utility_notice(&format!("{e:#}"), true);
                }
                return Ok(true);
            }
            12 => {
                self.open_tab(7)?;
                native::show(h);
                return Ok(true);
            }
            i if i >= 100 => {
                self.quick(&format!("use|{}", i - 100))?;
                return Ok(true);
            }
            _ => return Ok(true),
        };
        self.quick(cmd)?;
        Ok(true)
    }
    pub fn quick(&mut self, cmd: &str) -> Result<()> {
        ensure!(self.can_switch(), "请先完成编辑或导入");
        self.dirty = true;
        match cmd {
            "prev" | "next" | "random" => self.step_wall(cmd),
            "hide" => {
                self.hidden = !self.hidden;
                self.widget_sync()
            }
            "pause" => {
                if self.live.is_none() && self.engine.running.is_some() {
                    self.engine
                        .send(if self.paused { "play" } else { "pause" }, None)?;
                } else {
                    ensure!(self.player.is_some(), "请先应用动态壁纸");
                }
                self.set_paused(!self.paused);
                Ok(())
            }
            "cycle" => {
                let list = &self.cfg.studio.profiles;
                ensure!(!list.is_empty(), "请先保存一个桌面方案");
                let next = list
                    .iter()
                    .position(|p| Some(&p.name) == self.cfg.studio.active.as_ref())
                    .map_or(0, |i| (i + 1) % list.len());
                self.switch_profile(next)
            }
            _ => self.switch_profile(cmd.strip_prefix("use|").context("操作无效")?.parse()?),
        }
    }
    fn rebuild_widgets(&mut self) -> Result<()> {
        self.regroup();
        self.cursor = None;
        self.panel.group_pages.clear();
        self.panel.tile_pages.clear();
        self.panel.desktop_board = dashboard::Viewport::default();
        self.panel.preview_board = dashboard::Viewport::default();
        for window in self.widgets.values() {
            self.panel.hits.remove(&(window.hwnd.0 as usize));
        }
        self.widgets.clear();
        self.widget_sync()
    }
    fn restore_desktop(&mut self, hidden: bool) -> Result<()> {
        self.starting = None;
        self.panel.selection = None;
        self.acrylic = native::acrylic(self.main.hwnd, self.cfg.glass);
        self.hidden = hidden;
        self.panel.studio.editing = false;
        self.panel.files.invalidate();
        self.rebuild_widgets()?;
        if let Some(id) = &self.cfg.current {
            let wall = self
                .walls
                .iter()
                .find(|w| &w.id == id && w.local())
                .context("本地壁纸已移动，重新导入后再试")?
                .clone();
            self.play_local(&wall)?;
        } else {
            self.player = None;
            self.outputs.clear();
            self.live = None;
            self.paused = false;
            self.sync_preview()?;
        }
        self.scheduler.reset();
        self.widget_dirty = true;
        self.dirty = true;
        Ok(())
    }
    pub fn switch_profile(&mut self, index: usize) -> Result<()> {
        ensure!(!self.panel.studio.editing, "请先完成桌面编辑");
        let mut next = self.cfg.clone();
        next.apply_profile(index)?;
        self.apply_desktop(next)?;
        self.toast(
            &format!("已切换到「{}」", self.cfg.studio.profiles[index].name),
            false,
        );
        Ok(())
    }
    fn apply_desktop(&mut self, next: Config) -> Result<()> {
        ensure!(
            dashboard::valid(&next.custom_layout),
            "该方案的自定义卡片布局无效"
        );
        if let Some(id) = &next.current {
            ensure!(
                self.walls
                    .iter()
                    .any(|w| &w.id == id && w.local() && w.file.is_file()),
                "找不到此方案的本地壁纸，请先恢复文件或更新方案"
            );
        }
        if next.current.is_some() && next.studio.screens.mode == DisplayMode::Separate {
            for display in self.outputs.devices.iter().filter(|d| !d.primary) {
                if let Some(id) = next.studio.screens.assignments.get(&display.id) {
                    ensure!(
                        self.walls
                            .iter()
                            .any(|w| &w.id == id && w.local() && w.file.is_file()),
                        "找不到此方案的副屏壁纸，请先恢复文件或更新方案"
                    );
                }
            }
        }
        let (hidden, paused) = (self.hidden, self.paused);
        let previous = std::mem::replace(&mut self.cfg, next);
        if let Err(err) = self.restore_desktop(false).and_then(|_| self.save()) {
            self.cfg = previous;
            let _ = self.restore_desktop(hidden);
            self.set_paused(paused);
            return Err(err);
        }
        Ok(())
    }
    pub fn edit_layout(&mut self) -> Result<()> {
        if !self.panel.studio.editing {
            self.cfg.checkpoint();
            self.hidden = false;
        }
        self.panel.studio.editing = !self.panel.studio.editing;
        self.widget_sync()?;
        self.save()
    }
    fn undo_layout(&mut self, index: usize) -> Result<()> {
        ensure!(index < self.cfg.studio.history.len(), "暂无可恢复的布局");
        let mut next = self.cfg.clone();
        let layout = next.studio.history.remove(index);
        ensure!(dashboard::valid(&layout.custom_layout), "历史布局无效");
        if index > 0 {
            next.checkpoint();
        }
        next.restore_layout(layout);
        let old = std::mem::replace(&mut self.cfg, next);
        self.panel.studio.editing = false;
        self.hidden = false;
        if let Err(e) = self.rebuild_widgets().and_then(|_| self.save()) {
            self.cfg = old;
            let _ = self.rebuild_widgets();
            return Err(e);
        }
        self.toast("已恢复组件布局", false);
        Ok(())
    }
    pub(crate) fn restore_backup(&mut self, mut cfg: Config) -> Result<()> {
        // A backup must not silently start collecting another user's clipboard,
        // intercept Windows keys, or shorten retention of existing local history.
        cfg.utilities = self.cfg.utilities;
        for (name, _, _) in &shortcuts::ACTIONS[shortcuts::CLIPBOARD..] {
            cfg.studio.bindings.remove(*name);
            if let Some(binding) = self.cfg.studio.bindings.get(*name) {
                cfg.studio.bindings.insert((*name).into(), binding.clone());
            }
        }
        cfg.validate()?;
        shortcuts::validate(&cfg.studio)?;
        ensure!(
            dashboard::valid(&cfg.custom_layout)
                && cfg
                    .studio
                    .history
                    .iter()
                    .all(|l| dashboard::valid(&l.custom_layout))
                && cfg
                    .studio
                    .profiles
                    .iter()
                    .all(|p| dashboard::valid(&p.desktop.layout.custom_layout)),
            "备份中存在无效的卡片布局"
        );
        cfg.initialized_defaults
            .clone_from(&self.cfg.initialized_defaults);
        cfg.studio.welcomed = true;
        apps::upgrade_groups(&mut cfg);
        let old_walls = self.walls.clone();
        let mut walls = crate::wallpaper::Engine::default().catalogue(&self.defaults, &cfg.imports);
        let missing = cfg
            .current
            .as_ref()
            .is_some_and(|id| !walls.iter().any(|w| &w.id == id && w.local()));
        if missing {
            cfg.current = None;
        }
        let (hidden, paused) = (self.hidden, self.paused);
        let prev = std::mem::replace(&mut self.cfg, cfg);
        if prev.system_accent && !self.cfg.system_accent {
            if let Err(e) = self.accent.restore() {
                self.cfg = prev;
                return Err(e);
            }
        }
        std::mem::swap(&mut walls, &mut self.walls);
        if let Err(e) = self.restore_desktop(false).and_then(|_| self.save()) {
            self.cfg = prev;
            self.walls = old_walls;
            let _ = self.restore_desktop(hidden);
            self.set_paused(paused);
            return Err(e);
        }
        self.updates.auto_changed(self.cfg.auto_install_updates);
        self.scheduler.rules_changed();
        self.configure_keys();
        self.scan();
        self.panel.files.refresh();
        self.gpu.images.clear();
        self.catalog.request(&self.cfg, true);
        self.toast(
            if missing {
                "设置已恢复，原壁纸文件不在本机，请重新选择"
            } else {
                "已恢复桌面、组件、收藏和设置"
            },
            false,
        );
        Ok(())
    }
    fn backup(&mut self, save: bool) -> Result<()> {
        ensure!(
            self.importing.is_none()
                && self.fetching_defaults.is_none()
                && !self.updates.installing(),
            "请等待当前操作完成"
        );
        let Some(path) = native::backup_dialog(self.main.hwnd, save)? else {
            return Ok(());
        };
        if save {
            ensure!(
                crate::wallpaper::extension(&path) == "json",
                "备份请保存为 JSON 文件"
            );
            let absolute = std::path::absolute(&path)?;
            ensure!(
                !absolute.starts_with(&self.data),
                "请选择 StarDesk 数据目录以外的位置"
            );
            self.cfg.export(&path)?;
            self.toast("配置已导出，请妥善保管包含便签的备份", false);
        } else {
            let cfg = Config::import(&path)?;
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            self.review_backup(cfg, name);
        }
        Ok(())
    }
    pub fn show_details(&mut self, id: &str) -> Result<()> {
        ensure!(self.walls.iter().any(|w| w.id == id), "壁纸已移除");
        self.panel.modal = Some(("details", id.into()));
        self.dirty = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_validation() {
        assert_eq!(parse_time("07：35").unwrap(), 455);
        assert!(parse_time("09:60").is_err() && parse_time("24:00").is_err());
        assert_eq!(palette("#efccAA").unwrap(), Some(0xefccaa));
        assert!(palette("AA").is_err());
    }
}
