mod history;
mod import;
pub mod system;
mod windows_history;

use super::*;
use crate::config::Utilities;
use history::{Command, Entry, Worker};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::Win32::{
    System::DataExchange::*,
    UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const ROW: f32 = 74.;
const TOP: f32 = 60.;
const CLEAR: Rect = [225., 13., 102., 34.];
const CLOSE: Rect = [335., 13., 32., 34.];

const EMPTY: usize = 1;
const CLEARABLE: usize = 2;

fn draggable(pt: Point, state: usize) -> bool {
    (pt[1] < TOP || state == EMPTY)
        && !inside(CLOSE, pt)
        && !(state == CLEARABLE && inside(CLEAR, pt))
}

fn panel_bounds(pt: POINT, work: RECT, scale: f32) -> RECT {
    let width = ((380. * scale).round() as i32).min(work.right - work.left);
    let height = ((548. * scale).round() as i32).min(work.bottom - work.top);
    let left = pt.x.clamp(work.left, work.right - width);
    let top = pt.y.clamp(work.top, work.bottom - height);
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

#[cfg(test)]
#[test]
fn drag_handle_respects_visible_controls() {
    for state in [EMPTY, CLEARABLE, 0] {
        assert!(draggable([52., 29.], state));
        assert!(draggable([195., 29.], state));
        assert!(!draggable([350., 29.], state));
        assert_eq!(draggable([260., 29.], state), state != CLEARABLE);
        assert_eq!(draggable([95., TOP], state), state == EMPTY);
        assert_eq!(draggable([310., 140.], state), state == EMPTY);
    }
}

#[cfg(test)]
#[test]
fn panel_stays_in_the_pointer_work_area() {
    let left = RECT {
        left: -2560,
        top: -160,
        right: 0,
        bottom: 1400,
    };
    assert_eq!(
        panel_bounds(POINT { x: -1, y: 1439 }, left, 1.5),
        RECT {
            left: -570,
            top: 578,
            right: 0,
            bottom: 1400
        }
    );
    let upper = RECT {
        left: 80,
        top: -720,
        right: 1366,
        bottom: -54,
    };
    assert_eq!(
        panel_bounds(POINT { x: 20, y: -220 }, upper, 1.25),
        RECT {
            left: 80,
            top: -720,
            right: 555,
            bottom: -54
        }
    );
}

#[cfg(test)]
#[test]
#[ignore = "Moves a hidden clipboard panel across connected displays without moving the cursor"]
fn clipboard_monitors_roundtrip() -> Result<()> {
    let _runtime = crate::Runtime::new()?;
    native::register()?;
    let mut gpu = Gpu::new()?;
    let displays = crate::display::displays();
    let mut panel = Panel::show(&gpu, POINT::default(), true, &[])?;
    let h = panel.window.screen.hwnd;
    let target = panel.target;
    for display in displays.iter().chain(displays.first()) {
        let b = display.bounds;
        let pt = POINT {
            x: b.right - 1,
            y: b.bottom - 1,
        };
        let (work, scale) = monitor(pt);
        panel.follow(pt)?;
        let r = native::bounds(h)?;
        assert_eq!(
            r,
            panel_bounds(
                POINT {
                    x: r.left,
                    y: r.top
                },
                work,
                scale
            )
        );
        assert_eq!(panel.target, target);
        panel.render(&mut gpu, &[], true, false)?;
        assert_eq!(panel.window.screen.dpi, scale * 96.);
        panel.follow(POINT {
            x: b.left,
            y: b.top,
        })?;
        assert_eq!(native::bounds(h)?, r);
    }
    Ok(())
}

// Let Windows run its native move loop before the popup takes mouse capture.
// The callback only needs a copy of the visible controls, never a Panel pointer.
unsafe extern "system" fn panel_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    state: usize,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        let mut pt = POINT {
            x: l.0 as i16 as i32,
            y: (l.0 >> 16) as i16 as i32,
        };
        let scale = GetDpiForWindow(h).max(96) as f32 / 96.;
        if ScreenToClient(h, &mut pt).as_bool()
            && draggable([pt.x as f32 / scale, pt.y as f32 / scale], state)
        {
            return LRESULT(HTCAPTION as isize);
        }
    } else if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(h, Some(panel_proc), id);
    }
    DefSubclassProc(h, msg, w, l)
}

pub struct Panel {
    pub window: Window,
    target: HWND,
    offset: usize,
    selected: usize,
    confirm: bool,
}
impl Panel {
    fn show(g: &Gpu, pt: POINT, paste: bool, items: &[Entry]) -> Result<Self> {
        let target = if paste {
            unsafe { GetForegroundWindow() }
        } else {
            HWND::default()
        };
        let (work, dpi) = monitor(pt);
        let window = Window::new(g, "StarDesk 剪贴板", panel_bounds(pt, work, dpi), true)?;
        let panel = Self {
            window,
            target,
            offset: 0,
            selected: 0,
            confirm: false,
        };
        panel.sync_drag_area(items)?;
        if !cfg!(test) {
            let h = panel.window.screen.hwnd;
            native::show(h);
            // The pointer can cross monitors without sending this popup mouse messages.
            // The timer belongs to the popup and is destroyed with it.
            unsafe {
                if GetSystemMetrics(SM_CMONITORS) > 1 {
                    SetTimer(Some(h), 1, 50, None);
                }
            }
        }
        Ok(panel)
    }
    fn follow(&mut self, pt: POINT) -> Result<()> {
        let h = self.window.screen.hwnd;
        unsafe {
            if MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)
                == MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
            {
                return Ok(());
            }
            let (work, dpi) = monitor(pt);
            let r = panel_bounds(pt, work, dpi);
            // WM_DPICHANGED scales the old size during a move. Passing the new
            // dimensions at the same time would apply the DPI change twice.
            let flags = SWP_NOACTIVATE | SWP_NOZORDER;
            SetWindowPos(h, None, r.left, r.top, 0, 0, flags | SWP_NOSIZE)?;
            if native::bounds(h)? != r {
                SetWindowPos(
                    h,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    flags,
                )?;
            }
        }
        self.confirm = false;
        self.window.mouse = [-1., -1.];
        self.window.screen.wake();
        self.window.dirty = true;
        Ok(())
    }
    fn sync_drag_area(&self, items: &[Entry]) -> Result<()> {
        let state = if items.is_empty() {
            EMPTY
        } else if items.iter().any(|e| !e.favorite) {
            CLEARABLE
        } else {
            0
        };
        unsafe {
            SetWindowSubclass(self.window.screen.hwnd, Some(panel_proc), 1, state)
                .ok()
                .context("无法启用剪贴板窗口拖动")
        }
    }
    fn rows(&self) -> usize {
        (((self.window.screen.height - TOP - 36.) / ROW) as usize).max(1)
    }
    fn reconcile(&mut self, len: usize) {
        let rows = self.rows();
        self.selected = self.selected.min(len.saturating_sub(1));
        self.offset = self
            .offset
            .min(len.saturating_sub(rows))
            .min(self.selected)
            .max((self.selected + 1).saturating_sub(rows));
        self.window.dirty = true;
    }
    fn row(&self, pt: Point) -> Option<usize> {
        if pt[1] < TOP || pt[0] < 12. || pt[0] > 368. {
            return None;
        }
        let i = ((pt[1] - TOP) / ROW) as usize;
        (i < self.rows() && (pt[1] - TOP) % ROW < ROW - 6.).then_some(i + self.offset)
    }
    fn render(
        &mut self,
        g: &mut Gpu,
        items: &[Entry],
        enabled: bool,
        importing: bool,
    ) -> Result<()> {
        let rows = self.rows();
        let hover = self.row(self.window.mouse);
        self.window.paint(g, |g, s, mouse| {
            g.fill([0., 0., s.width, s.height], 0., BASE, 1.);
            g.border([0.5, 0.5, s.width - 1., s.height - 1.], 8., WHITE, 0.18);
            g.icon("copy", 18., 20., 19., WHITE);
            g.text(
                [46., 9., 138., 40.],
                &format!("剪贴板   {}", items.len()),
                17,
                1,
                WHITE,
                1.,
            );
            g.icon("grip-horizontal", 186., 20., 20., SUB);
            if items.iter().any(|e| !e.favorite) {
                button(
                    g,
                    CLEAR,
                    mouse,
                    "",
                    if self.confirm {
                        "确认清空？"
                    } else {
                        "清空未收藏"
                    },
                    self.confirm,
                );
            }
            button(g, CLOSE, mouse, "x", "", false);
            if items.is_empty() {
                let y = s.height / 2.;
                g.icon("square-stack", s.width / 2. - 24., y - 65., 48., SUB);
                g.text(
                    [0., y, s.width, 30.],
                    if importing {
                        "正在导入 Windows 剪贴板"
                    } else if enabled {
                        "暂无复制记录"
                    } else {
                        "剪贴板历史已关闭"
                    },
                    16,
                    3,
                    WHITE,
                    1.,
                );
                g.text(
                    [0., y + 32., s.width, 24.],
                    if importing {
                        "固定项会自动收藏并置顶"
                    } else if enabled {
                        "复制文字或图片后，会出现在这里"
                    } else {
                        "在「设置 → 剪贴板与截图」中开启"
                    },
                    13,
                    2,
                    SUB,
                    1.,
                );
            }
            let time = history::now();
            for (i, e) in items.iter().enumerate().skip(self.offset).take(rows) {
                let y = TOP + (i - self.offset) as f32 * ROW;
                let rect = [12., y, 356., ROW - 6.];
                g.fill(rect, 12., TILE, 1.);
                if hover == Some(i) {
                    g.fill(rect, 12., WHITE, 0.07);
                }
                if self.selected == i {
                    g.border(rect, 12., 0xb0abff, 1.);
                }
                let mut x = 25.;
                if let Some(p) = &e.preview.thumb {
                    let k = (68. / p.w as f32).min(44. / p.h as f32);
                    let (w, h) = (p.w as f32 * k, p.h as f32 * k);
                    let image = g.capture_bitmap(p.w, p.h, &p.bytes)?;
                    g.draw_capture(&image, [x + 34. - w / 2., y + 34. - h / 2., w, h]);
                    x += 79.;
                }
                g.private_text([x, y + 8., 286. - x, 26.], &e.preview.label, 14, 0, WHITE);
                let age = match time.saturating_sub(e.at) / 60_000 {
                    0 => "刚刚".into(),
                    n @ 1..=59 => format!("{n} 分钟前"),
                    n @ 60..=1439 => format!("{} 小时前", n / 60),
                    n => format!("{} 天前", n / 1440),
                };
                let caption = if e.favorite {
                    format!("已收藏  ·  {age}")
                } else {
                    age
                };
                g.text(
                    [x, y + 36., 215., 21.],
                    &caption,
                    12,
                    0,
                    if e.favorite { GOLD } else { SUB },
                    1.,
                );
                if e.favorite {
                    if (290.0..326.).contains(&mouse[0]) && hover == Some(i) {
                        g.fill([290., y + 17., 36., 34.], 9., WHITE, 0.1);
                    }
                    g.icon("star", 299., y + 25., 18., GOLD);
                    g.icon("lock", 336., y + 26., 15., SUB);
                } else {
                    button(g, [290., y + 17., 36., 34.], mouse, "star", "", false);
                    button(g, [326., y + 17., 36., 34.], mouse, "trash-2", "", false);
                }
            }
            if items.len() > rows {
                let h = rows as f32 * ROW;
                let bar = (h * rows as f32 / items.len() as f32).max(16.);
                let y = TOP + (h - bar) * self.offset as f32 / (items.len() - rows) as f32;
                g.fill([373., y, 3., bar], 1.5, SUB, 0.7);
            }
            let footer = if self.target.is_invalid() {
                "点击复制  ·  星标置顶  ·  取消收藏后可删除"
            } else {
                "点击或回车粘贴  ·  Ctrl+C 复制  ·  星标置顶"
            };
            g.text([0., s.height - 40., s.width, 30.], footer, 12, 2, SUB, 1.);
            Ok(())
        })?;
        // Screen::frame picks up the new client size during painting.
        if self.rows() != rows {
            self.reconcile(items.len());
        }
        Ok(())
    }
}

struct Paste {
    target: HWND,
    sequence: u32,
    started: Instant,
}
impl Paste {
    fn poll(&self) -> Result<bool> {
        unsafe {
            ensure!(
                GetClipboardSequenceNumber() == self.sequence,
                "剪贴板内容已更改，未自动粘贴"
            );
            if self.started.elapsed() < Duration::from_millis(24)
                || [
                    VK_LWIN, VK_RWIN, VK_SHIFT, VK_CONTROL, VK_MENU, VK_RETURN, VK_V, VK_LBUTTON,
                ]
                .into_iter()
                .any(keys::pressed)
            {
                ensure!(
                    self.started.elapsed() < Duration::from_secs(2),
                    "内容已复制，请按 Ctrl+V 粘贴"
                );
                return Ok(false);
            }
            ensure!(
                GetForegroundWindow() == self.target,
                "内容已复制，请按 Ctrl+V 粘贴"
            );
            let input = [
                keys::input(VK_CONTROL, false),
                keys::input(VK_V, false),
                keys::input(VK_V, true),
                keys::input(VK_CONTROL, true),
            ];
            ensure!(
                SendInput(&input, size_of::<INPUT>() as i32) == 4,
                "内容已复制，请按 Ctrl+V 粘贴"
            );
            Ok(true)
        }
    }
}

#[derive(Default)]
pub struct Clipboard {
    pub panel: Option<Panel>,
    listener: Option<HWND>,
    native_history: windows_history::WindowsHistory,
    importing: Option<mpsc::Receiver<()>>,
    worker: Option<Worker>,
    items: Vec<Entry>,
    paste: Option<Paste>,
    seen: Option<u32>,
}

impl Clipboard {
    pub fn configure(&mut self, main: HWND, data: &Path, options: Utilities) -> Result<()> {
        let dir = data.join("Clipboard");
        if self.worker.is_none() && (options.clipboard || dir.exists()) {
            self.worker = Some(Worker::start(main, dir, options.retention_minutes)?);
        }
        if let Some(worker) = &self.worker {
            worker
                .commands
                .send(Command::Retention(options.retention_minutes))?;
        }
        let listen = options.clipboard && self.listener.is_none() && !cfg!(test);
        if listen {
            unsafe {
                AddClipboardFormatListener(main).context("无法开启剪贴板历史")?;
            }
            self.listener = Some(main);
            // Listen first so new copies aren't lost while WinRT enumerates
            // older items. Only a successful import may pause system history.
            let (done, importing) = mpsc::channel();
            if let Err(e) = self.send(Command::Import(done)) {
                self.unlisten();
                return Err(e);
            }
            self.importing = Some(importing);
        }
        if !options.clipboard {
            self.release_history(data)?;
            self.unlisten();
        }
        Ok(())
    }
    pub fn release_history(&mut self, data: &Path) -> Result<()> {
        self.native_history.configure(data, false)
    }
    pub fn unlisten(&mut self) {
        if let Some(h) = self.listener.take() {
            unsafe {
                let _ = RemoveClipboardFormatListener(h);
            }
        }
        self.panel = None;
        self.importing = None;
        self.paste = None;
        self.seen = None;
    }
    pub fn updated(&mut self) -> Result<()> {
        if self.listener.is_some() {
            let sequence = unsafe { GetClipboardSequenceNumber() };
            if self.seen != Some(sequence) {
                self.send(Command::Read(sequence))?;
                self.seen = Some(sequence);
            }
        }
        Ok(())
    }
    fn send(&self, cmd: Command) -> Result<()> {
        self.worker
            .as_ref()
            .context("请先开启剪贴板历史")?
            .commands
            .send(cmd)?;
        Ok(())
    }
    pub fn toggle(&mut self, g: &Gpu, paste: bool) -> Result<()> {
        self.paste = None;
        if self.panel.take().is_none() {
            self.panel = Some(Panel::show(g, cursor_position()?, paste, &self.items)?);
        }
        Ok(())
    }
    fn choose(&mut self, owner: HWND, i: usize, copy_only: bool) -> Result<()> {
        let Some(item) = self.items.get(i) else {
            return Ok(());
        };
        let dir = &self.worker.as_ref().context("剪贴板历史不可用")?.dir;
        let content = history::load(&item.path(dir))?;
        let sequence = system::copy(owner, &content)?;
        // Do not let the history worker lock the clipboard to read back a
        // large bitmap just as the foreground application tries to paste it.
        if self.listener.is_some() {
            self.seen = Some(sequence);
            self.send(Command::Reuse(item.id))?;
        }
        let target = self.panel.take().context("面板已关闭")?.target;
        if !copy_only && !target.is_invalid() && !cfg!(test) {
            unsafe {
                ensure!(
                    IsWindow(Some(target)).as_bool(),
                    "目标窗口已关闭，内容已复制"
                );
                let _ = SetForegroundWindow(target);
                self.paste = Some(Paste {
                    target,
                    sequence,
                    started: Instant::now(),
                });
            }
        }
        Ok(())
    }
    pub fn key(&mut self, owner: HWND, key: VIRTUAL_KEY, ctrl: bool) -> Result<()> {
        let Some(panel) = self.panel.as_mut() else {
            return Ok(());
        };
        let i = panel.selected;
        panel.confirm = false;
        match key {
            VK_ESCAPE => self.panel = None,
            VK_RETURN => self.choose(owner, i, false)?,
            VK_C if ctrl => self.choose(owner, i, true)?,
            VK_UP | VK_DOWN | VK_HOME | VK_END => {
                panel.selected = match key {
                    VK_UP => i.saturating_sub(1),
                    VK_DOWN => i + 1,
                    VK_HOME => 0,
                    _ => self.items.len(),
                };
                panel.reconcile(self.items.len());
            }
            VK_DELETE | VK_SPACE => {
                if let Some(item) = self.items.get(i) {
                    self.send(if key == VK_DELETE {
                        Command::Remove(item.id)
                    } else {
                        Command::Star(item.id)
                    })?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn event(&mut self, owner: HWND, name: &str, pt: Point, amount: i16) -> Result<()> {
        let Some(panel) = &mut self.panel else {
            return Ok(());
        };
        panel.window.track(name, pt);
        match name {
            "dismissEditor" | "close" | "display" => self.panel = None,
            "tick" => {
                if let Ok(pos) = cursor_position() {
                    panel.follow(pos)?;
                }
            }
            "wheel" => {
                let limit = self.items.len().saturating_sub(panel.rows());
                panel.offset = if amount > 0 {
                    panel.offset.saturating_sub(1)
                } else {
                    (panel.offset + 1).min(limit)
                };
                panel.selected = panel
                    .selected
                    .clamp(panel.offset, panel.offset + panel.rows() - 1);
                panel.window.dirty = true;
            }
            "down" => {
                let clear = std::mem::take(&mut panel.confirm);
                if inside(CLOSE, pt) {
                    self.panel = None;
                } else if inside(CLEAR, pt) && self.items.iter().any(|e| !e.favorite) {
                    if clear {
                        self.send(Command::Clean)?;
                    } else {
                        panel.confirm = true;
                    }
                } else if let Some(i) = panel.row(pt) {
                    if let Some(item) = self.items.get(i) {
                        if pt[0] < 290. {
                            self.choose(owner, i, false)?;
                        } else if pt[0] < 326. {
                            self.send(Command::Star(item.id))?;
                        } else if !item.favorite {
                            self.send(Command::Remove(item.id))?;
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn poll(&mut self, g: &mut Gpu, enabled: bool, data: &Path) -> Result<()> {
        if let Some(importing) = self.importing.take() {
            match importing.try_recv() {
                Ok(()) if enabled => self.native_history.configure(data, true)?,
                Err(mpsc::TryRecvError::Empty) => self.importing = Some(importing),
                _ => {}
            }
        }
        if let Some(worker) = &self.worker {
            while let Ok((items, error)) = worker.replies.try_recv() {
                self.items = items;
                if let Some(panel) = &mut self.panel {
                    panel.selected = 0;
                    panel.reconcile(self.items.len());
                    panel.sync_drag_area(&self.items)?;
                }
                if let Some(e) = error {
                    anyhow::bail!("{e}");
                }
            }
        }
        if let Some(paste) = self.paste.take() {
            if !paste.poll()? {
                self.paste = Some(paste);
            }
        }
        if let Some(panel) = &mut self.panel {
            panel
                .render(g, &self.items, enabled, self.importing.is_some())
                .inspect_err(|_| self.panel = None)?;
        }
        Ok(())
    }
    pub fn waiting(&self) -> bool {
        self.paste.is_some()
    }
}
