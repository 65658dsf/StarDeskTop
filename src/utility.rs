//! Transient Windows tools share the manager's GPU and native message queue.
mod clipboard;
mod frame;
mod keys;
pub(crate) mod record;
mod snip;

use crate::{
    gpu::{Gpu, Rect, Screen, WHITE},
    native,
};
use anyhow::{ensure, Context, Result};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

type Point = [f32; 2];
const BASE: u32 = 0x1c2033;
const TILE: u32 = 0x30364c;
const SUB: u32 = 0xb3bedb;
const ACCENT: u32 = 0x6862dc;
const RED: u32 = 0xff6375;
const GOLD: u32 = 0xffcf63;

fn inside([x, y, w, h]: Rect, [px, py]: Point) -> bool {
    x <= px && px < x + w && y <= py && py < y + h
}

fn cursor_position() -> Result<POINT> {
    let mut pt = POINT::default();
    unsafe { GetPhysicalCursorPos(&mut pt)? };
    Ok(pt)
}

fn monitor(p: POINT) -> (RECT, f32) {
    unsafe {
        let handle = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(handle, &mut info).as_bool() {
            info.rcWork
        } else {
            native::workarea()
        };
        let mut x = 96;
        let mut y = 96;
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        (work, x.max(96) as f32 / 96.)
    }
}

fn button(g: &mut Gpu, r: Rect, mouse: Point, icon: &str, label: &str, active: bool) {
    let [x, y, w, h] = r;
    let hover = inside(r, mouse);
    if active || hover {
        g.fill(
            r,
            9.,
            if active { ACCENT } else { WHITE },
            if active { 1. } else { 0.13 },
        );
        if active && hover {
            g.border(r, 9., WHITE, 0.65);
        }
    }
    let mut text = r;
    if !icon.is_empty() {
        g.icon(
            icon,
            x + if label.is_empty() {
                (w - 17.) * 0.5
            } else {
                9.
            },
            y + (h - 17.) * 0.5,
            17.,
            WHITE,
        );
        text[0] += 22.;
        text[2] -= 22.;
    }
    g.text(text, label, 13, 3, WHITE, 1.);
}

struct Window {
    screen: Screen,
    mouse: Point,
    dirty: bool,
}
impl Window {
    fn new(g: &Gpu, title: &str, r: RECT, rounded: bool) -> Result<Self> {
        let h = native::utility_popup(title, r, rounded)?;
        let screen = Screen::new(g, h).inspect_err(|_| unsafe {
            if IsWindow(Some(h)).as_bool() {
                let _ = DestroyWindow(h);
            }
        })?;
        Ok(Self {
            screen,
            mouse: [-1., -1.],
            dirty: true,
        })
    }
    fn track(&mut self, name: &str, pt: Point) {
        match name {
            "leave" => self.mouse = [-1., -1.],
            "pointer" | "down" | "up" | "double" => self.mouse = pt,
            "paint" | "resize" | "active" => self.screen.wake(),
            _ => return,
        }
        self.dirty = true;
    }
    fn paint(
        &mut self,
        g: &mut Gpu,
        draw: impl FnOnce(&mut Gpu, &Screen, Point) -> Result<()>,
    ) -> Result<()> {
        if self.dirty {
            let mouse = self.mouse;
            self.dirty = !self.screen.frame(g, false, |g, s| {
                g.begin(s);
                let result = draw(g, s, mouse);
                g.end()?;
                result
            })?;
        }
        Ok(())
    }
}

use crate::{config::Utilities, shortcuts, Desk};
use windows::core::{w, HSTRING};
use windows::Win32::UI::Shell::ShellExecuteW;

#[derive(Default)]
pub struct Controller {
    keys: Option<keys::Filter>,
    clipboard: clipboard::Clipboard,
    snip: Option<snip::Snip>,
    recording: Option<record::Recording>,
}
impl Controller {
    pub fn shutdown(&mut self, data: &std::path::Path) {
        self.keys = None;
        self.clipboard.unlisten();
        let _ = self.clipboard.release_history(data);
        self.snip = None;
        self.recording = None;
    }
    pub fn busy(&self) -> bool {
        self.snip.is_some() || self.recording.is_some()
    }
    pub fn delay(&self) -> u32 {
        if self.clipboard.waiting() {
            return 16;
        }
        let retries = [
            self.snip.as_ref().map(|s| &s.window),
            self.recording.as_ref().map(|s| &s.window),
            self.clipboard.panel.as_ref().map(|s| &s.window),
        ];
        retries
            .into_iter()
            .flatten()
            .filter(|w| w.dirty)
            .filter_map(|w| w.screen.retry_delay())
            .fold(if self.recording.is_some() { 100 } else { 500 }, u32::min)
    }
}

impl Desk {
    pub fn configure_utilities(&mut self, options: Utilities) -> Result<()> {
        let h = self.main.hwnd;
        let filter = keys::Filter::install(h, options)?;
        shortcuts::register_tools(h, &self.cfg.studio, options)?;
        self.utilities.clipboard.configure(h, &self.data, options)?;
        self.utilities.keys = filter;
        Ok(())
    }
    pub fn utility_options(&mut self, options: Utilities) -> Result<()> {
        let old = self.cfg.utilities;
        let mut next = self.cfg.clone();
        next.utilities = options;
        let rebind = (old.clipboard, old.snip) != (options.clipboard, options.snip);
        if rebind {
            if let Err(e) = self.configure_utilities(options) {
                shortcuts::register_tools(self.main.hwnd, &self.cfg.studio, old)?;
                return Err(e);
            }
        }
        if let Err(e) = next.save(&self.data) {
            if rebind {
                self.configure_utilities(old)?;
            }
            return Err(e);
        }
        self.cfg = next;
        self.dirty = true;
        if old.retention_minutes != options.retention_minutes {
            self.utilities
                .clipboard
                .configure(self.main.hwnd, &self.data, options)?;
        }
        Ok(())
    }
    pub fn utility_notice(&mut self, message: &str, error: bool) {
        if self.in_tray && (!self.visible || unsafe { GetForegroundWindow() } != self.main.hwnd) {
            native::notify(self.main.hwnd, message);
        }
        self.toast(message, error);
    }
    pub fn open_clipboard(&mut self, paste: bool) -> Result<()> {
        if self.utilities.snip.is_none() {
            self.utilities.clipboard.toggle(&self.gpu, paste)?;
        }
        Ok(())
    }
    pub fn open_capture(&mut self, video: bool) -> Result<()> {
        if let Some(rec) = &self.utilities.recording {
            native::show(rec.window.screen.hwnd);
        } else if let Some(snip) = &mut self.utilities.snip {
            if snip.video == video {
                self.utilities.snip = None;
            } else {
                snip.set_mode(video);
            }
        } else {
            self.utilities.clipboard.panel = None;
            self.utilities.snip = Some(snip::Snip::open(&self.gpu, self.cfg.utilities, video)?);
        }
        Ok(())
    }
    pub fn open_recordings(&self) -> Result<()> {
        let path = record::folder()?;
        let result = unsafe {
            ShellExecuteW(
                Some(self.main.hwnd),
                w!("open"),
                &HSTRING::from(path.as_os_str()),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        ensure!(result.0 as usize > 32, "无法打开录屏目录");
        Ok(())
    }
    fn snip_outcome(&mut self, action: snip::Outcome) -> Result<()> {
        match action {
            snip::Outcome::Stay => {}
            snip::Outcome::Close => self.utilities.snip = None,
            snip::Outcome::Record(area, options) => {
                let mut prefs = self.cfg.utilities;
                prefs.gif = options.gif;
                prefs.quality = options.quality;
                if prefs != self.cfg.utilities {
                    self.utility_options(prefs)?;
                }
                self.utilities.snip = None;
                unsafe {
                    let _ = windows::Win32::Graphics::Dwm::DwmFlush();
                }
                self.utilities.recording = Some(record::Recording::start(&self.gpu, area, prefs)?);
            }
        }
        Ok(())
    }
    pub(crate) fn system_shortcut(&mut self, id: usize) -> Result<()> {
        let i = match id {
            keys::CLIPBOARD => shortcuts::CLIPBOARD,
            keys::SNIP | keys::PRINT => shortcuts::SNIP,
            keys::VIDEO => shortcuts::VIDEO,
            _ => return Ok(()),
        };
        if !shortcuts::tool_enabled(self.cfg.utilities, i) {
            return Ok(());
        }
        if self.panel.reviewing() {
            if let Some(rec) = &mut self.panel.recording {
                if cfg!(test) || unsafe { GetForegroundWindow() } == self.main.hwnd {
                    if id == keys::PRINT {
                        rec.issue = Some("PrtSc 已用于截图，请按另一组组合键".into());
                    } else {
                        rec.system_chord(&self.cfg.studio, i);
                    }
                    self.panel.dialog_focus = None;
                    self.dirty = true;
                }
            }
            return Ok(());
        }
        // After a rebind the old Windows shortcut stays suppressed, but only
        // the new shortcut opens the tool. PrtSc remains a screenshot button.
        if id != keys::PRINT && !shortcuts::is_default(&self.cfg.studio, i) {
            return Ok(());
        }
        self.trigger_tool(i)
    }
    fn trigger_tool(&mut self, i: usize) -> Result<()> {
        match i {
            shortcuts::CLIPBOARD => self.open_clipboard(true),
            shortcuts::SNIP | shortcuts::VIDEO => self.open_capture(i == shortcuts::VIDEO),
            _ => Ok(()),
        }
    }
    pub fn utility_event(
        &mut self,
        h: HWND,
        name: &str,
        pt: Point,
        msg: &serde_json::Value,
    ) -> Result<bool> {
        let owner = self.main.hwnd;
        if h == owner {
            let id = msg["id"].as_u64().unwrap_or(0) as usize;
            match name {
                "clipboardUpdate" => self.utilities.clipboard.updated()?,
                "utilityKey" => self.system_shortcut(id)?,
                "hotkey" => {
                    let Some(i) = shortcuts::tool_index(id as i32) else {
                        return Ok(false);
                    };
                    if self.panel.reviewing() {
                        self.review_hotkey(id as i32);
                    } else if shortcuts::tool_enabled(self.cfg.utilities, i)
                        && !shortcuts::is_default(&self.cfg.studio, i)
                    {
                        self.trigger_tool(i)?;
                    }
                }
                _ => return Ok(false),
            }
        } else if let Some(snip) = self
            .utilities
            .snip
            .as_mut()
            .filter(|s| s.window.screen.hwnd == h)
        {
            let outcome = snip.event(&mut self.gpu, owner, name, pt)?;
            self.snip_outcome(outcome)?;
        } else if self
            .utilities
            .clipboard
            .panel
            .as_ref()
            .is_some_and(|p| p.window.screen.hwnd == h)
        {
            self.utilities.clipboard.event(
                owner,
                name,
                pt,
                msg["amount"].as_i64().unwrap_or(0) as i16,
            )?;
        } else if let Some(rec) = self
            .utilities
            .recording
            .as_mut()
            .filter(|s| s.window.screen.hwnd == h)
        {
            rec.event(name, pt);
        } else {
            return Ok(false);
        }
        Ok(true)
    }
    pub fn utility_key(&mut self, msg: &MSG) -> Result<Option<bool>> {
        let popup = self
            .utilities
            .clipboard
            .panel
            .as_ref()
            .is_some_and(|p| p.window.screen.hwnd == msg.hwnd);
        let snip = self.utilities.snip.as_mut().filter(|s| s.owns(msg.hwnd));
        let bar = self
            .utilities
            .recording
            .as_mut()
            .filter(|s| s.window.screen.hwnd == msg.hwnd);
        if !popup && snip.is_none() && bar.is_none() {
            return Ok(None);
        }
        if msg.message != WM_KEYDOWN {
            return Ok(Some(false));
        }
        let key = VIRTUAL_KEY(msg.wParam.0 as u16);
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
        if let Some(snip) = snip {
            let Some(outcome) = snip.key(&mut self.gpu, self.main.hwnd, key, ctrl)? else {
                return Ok(Some(false));
            };
            self.snip_outcome(outcome)?;
        } else if popup {
            self.utilities.clipboard.key(self.main.hwnd, key, ctrl)?;
        } else if let Some(bar) = bar {
            if key == VK_ESCAPE {
                bar.stop();
            }
        }
        Ok(Some(true))
    }
    pub fn poll_utilities(&mut self) -> Result<()> {
        if let Some(rec) = &mut self.utilities.recording {
            if let Some(result) = rec.poll() {
                self.utilities.recording = None;
                let path = result.context("录屏失败")?;
                self.utility_notice(&format!("录屏已保存到 {}", path.display()), false);
            } else if let Err(e) = rec.render(&mut self.gpu) {
                rec.stop();
                return Err(e);
            }
        }
        if let Some(snip) = &mut self.utilities.snip {
            if let Err(e) = snip.render(&mut self.gpu) {
                self.utilities.snip = None;
                return Err(e.context("绘制截图选区失败"));
            }
        }
        self.utilities
            .clipboard
            .poll(&mut self.gpu, self.cfg.utilities.clipboard, &self.data)
    }
}

#[cfg(test)]
#[test]
#[ignore = "Hidden manager and desktop captures in memory. No image or clipboard output."]
fn capture_hotkey_roundtrip() -> Result<()> {
    let _runtime = crate::Runtime::new()?;
    let mut desk = Desk::new()?;
    desk.cfg.utilities.snip = true;
    desk.cfg.utilities.clipboard = true;
    desk.cfg.studio.hotkeys = false;
    desk.panel.toast = None;
    desk.render()?;
    desk.visible = false;
    let send = |desk: &mut Desk, message: u32, id: usize| -> Result<()> {
        unsafe {
            PostMessageW(Some(desk.main.hwnd), message, WPARAM(id), LPARAM(0))?;
        }
        ensure!(desk.pump()?);
        ensure!(
            desk.panel.toast.is_none(),
            "message {id} failed: {:?}",
            desk.panel.toast
        );
        Ok(())
    };
    let system = |desk: &mut Desk, id| send(desk, native::UTILITY_KEY, id);
    let custom = |desk: &mut Desk, i: usize| send(desk, WM_HOTKEY, shortcuts::FIRST as usize + i);
    system(&mut desk, keys::CLIPBOARD)?;
    ensure!(desk.utilities.clipboard.panel.is_some());
    system(&mut desk, keys::SNIP)?;
    ensure!(desk.utilities.clipboard.panel.is_none());
    let h = desk
        .utilities
        .snip
        .as_ref()
        .context("no overlay")?
        .window
        .screen
        .hwnd;
    system(&mut desk, keys::VIDEO)?;
    ensure!(desk
        .utilities
        .snip
        .as_ref()
        .is_some_and(|s| s.video && s.window.screen.hwnd == h));
    system(&mut desk, keys::VIDEO)?;
    ensure!(desk.utilities.snip.is_none());
    system(&mut desk, keys::PRINT)?;
    ensure!(desk.utilities.snip.as_ref().is_some_and(|s| !s.video));
    system(&mut desk, keys::SNIP)?;
    for (index, bit, key) in [
        (shortcuts::SNIP, keys::SNIP, VK_F5),
        (shortcuts::VIDEO, keys::VIDEO, VK_F6),
        (shortcuts::CLIPBOARD, keys::CLIPBOARD, VK_F7),
    ] {
        desk.studio_action(&format!("key|{index}"))?;
        system(&mut desk, bit)?;
        assert_eq!(
            desk.panel.recording.as_ref().unwrap().value,
            shortcuts::ACTIONS[index].2
        );
        let recorder = desk.panel.recording.as_mut().unwrap();
        for vk in [VK_CONTROL, VK_SHIFT, key] {
            recorder.update(&desk.cfg.studio, vk, true);
        }
        ensure!(recorder.ready(), "{:?}", recorder.issue);
        desk.confirm_review(shortcuts::ACTIONS[index].0)?;
        ensure!(!desk.panel.reviewing());
        desk.panel.toast = None;
        let config = crate::config::Config::read(&desk.data)?;
        assert!(!shortcuts::is_default(&config.studio, index));
        system(&mut desk, bit)?;
        ensure!(desk.utilities.snip.is_none() && desk.utilities.clipboard.panel.is_none());
        custom(&mut desk, index)?;
        if index == shortcuts::CLIPBOARD {
            ensure!(desk.utilities.clipboard.panel.is_some());
        } else {
            ensure!(desk
                .utilities
                .snip
                .as_ref()
                .is_some_and(|s| s.video == (index == shortcuts::VIDEO)));
        }
        custom(&mut desk, index)?;
        ensure!(desk.utilities.snip.is_none() && desk.utilities.clipboard.panel.is_none());
    }
    desk.studio_action("keyReset")?;
    desk.confirm_review("all")?;
    ensure!(desk.cfg.studio.bindings.is_empty());
    Ok(())
}
