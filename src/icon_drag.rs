//! Desktop icons are sibling child windows of Explorer. While the source has
//! mouse capture, release coordinates still belong to that source, so resolve
//! the actual drop window in screen pixels on both movement and release.
use super::*;
use gpu::{DARK, WHITE};

const HOLD: Duration = Duration::from_millis(280);
pub struct IconPress {
    pub source: HWND,
    pub id: String,
    pub dragging: bool,
    pub target: Option<HWND>,
    start: POINT,
    pub at: POINT,
    pub since: Instant,
    pub repaint: bool,
}

impl IconPress {
    pub fn delay(&self) -> u32 {
        if self.dragging {
            16
        } else {
            HOLD.saturating_sub(self.since.elapsed()).as_millis() as u32
        }
    }
}

pub fn screen_point(h: HWND, v: &Value, p: [f32; 2]) -> Result<POINT> {
    if let (Some(x), Some(y)) = (v["sx"].as_i64(), v["sy"].as_i64()) {
        return Ok(POINT {
            x: x as i32,
            y: y as i32,
        });
    }
    let bounds = native::bounds(h)?;
    let dpi = unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.;
    Ok(POINT {
        x: bounds.left + (p[0] * dpi).round() as i32,
        y: bounds.top + (p[1] * dpi).round() as i32,
    })
}

impl Desk {
    pub fn set_file_hover(&mut self, target: Option<(HWND, String)>) {
        if self.panel.file_hover == target {
            return;
        }
        for (hwnd, _) in self.panel.file_hover.iter().chain(target.iter()) {
            if *hwnd == self.main.hwnd {
                self.dirty = true;
            } else {
                self.pointer_dirty.insert(hwnd.0 as usize);
            }
        }
        self.panel.file_hover = target;
        if let Some(p) = &mut self.panel.icon_press {
            p.repaint = true;
        }
    }
    fn file_target(&self, id: &str, hwnd: HWND, point: [f32; 2]) -> Option<(HWND, String)> {
        let hit = view::hit_at(self.panel.hits.get(&(hwnd.0 as usize))?, point)?;
        (hit.accepts_files && self.entries.iter().any(|e| e.id == id && !e.is_app()))
            .then(|| (hwnd, hit.id.clone()))
    }
    pub fn organizer_target(&self, id: &str, point: [f32; 2]) -> Option<(HWND, String)> {
        let main = self.main.hwnd;
        if view::contains([0., 0., self.main.width, self.main.height], point) {
            return self.file_target(id, main, point);
        }
        // Capture remains on the organizer when the pointer leaves it.
        let pt = screen_point(main, &Value::Null, point).ok()?;
        let hwnd = self.icon_window_at(pt)?;
        self.file_target(id, hwnd, file_drop::client_point(hwnd, pt)?)
    }
    pub fn open_dropped_files(&self, id: &str, files: &[PathBuf]) -> Result<()> {
        let app = self
            .entries
            .iter()
            .find(|e| e.id == id)
            .context("应用已移除，请重新扫描图标")?;
        apps::open_files(app, files).with_context(|| format!("无法用 {} 打开", app.title))
    }
    pub fn open_dragged_item(&self, id: &str, target: &str) -> Result<()> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.id == id && !e.is_app())
            .context("找不到原文件")?;
        self.open_dropped_files(target, std::slice::from_ref(&entry.path))
    }
    pub fn hover_widget(&mut self, h: HWND, p: Option<[f32; 2]>) {
        if let Some((last, _)) = self.panel.widget_mouse {
            if p.is_none() && last != h {
                return;
            }
            self.pointer_dirty.insert(last.0 as usize);
        }
        self.panel.widget_mouse = p.map(|p| (h, p));
        self.pointer_dirty.insert(h.0 as usize);
    }
    pub fn press_icon(&mut self, source: HWND, id: String, pt: POINT) {
        self.cancel_icon();
        self.pressed = None;
        self.pointer_dirty.insert(source.0 as usize);
        self.panel.icon_press = Some(IconPress {
            source,
            id,
            dragging: false,
            target: None,
            start: pt,
            at: pt,
            since: Instant::now(),
            repaint: true,
        });
    }
    fn icon_window_at(&self, pt: POINT) -> Option<HWND> {
        // Isolated tests run behind the user's windows without moving their cursor.
        let top = unsafe { WindowFromPoint(pt) };
        if self.visible && top == self.main.hwnd {
            return Some(top);
        }
        if self.hidden {
            return None;
        }
        self.widgets.iter().find_map(|(key, s)| {
            if (group_name(key).is_none() && key != "custom")
                || !unsafe { IsWindowVisible(s.hwnd).as_bool() }
            {
                return None;
            }
            if cfg!(test) {
                let r = native::bounds(s.hwnd).ok()?;
                return (pt.x >= r.left && pt.y >= r.top && pt.x < r.right && pt.y < r.bottom)
                    .then_some(s.hwnd);
            }
            (s.hwnd == top).then_some(s.hwnd)
        })
    }
    fn widget_group(&self, h: HWND) -> Option<&str> {
        self.widgets
            .iter()
            .find(|(_, s)| s.hwnd == h)
            .and_then(|(key, _)| group_name(key))
    }
    pub fn track_icon(&mut self, pt: POINT) {
        let Some(p) = self.panel.icon_press.as_mut() else {
            return;
        };
        p.at = pt;
        if !p.dragging {
            let distance = (pt.x - p.start.x).abs().max((pt.y - p.start.y).abs());
            if p.since.elapsed() < HOLD && distance < (6. * native::scale()).round() as i32 {
                return;
            }
            p.dragging = true;
            self.pointer_dirty.insert(p.source.0 as usize);
        }
        let source = p.source;
        let under = self.icon_window_at(pt);
        let open = under.and_then(|h| {
            let point = file_drop::client_point(h, pt)?;
            self.file_target(&self.panel.icon_press.as_ref()?.id, h, point)
        });
        let target =
            under.filter(|&h| open.is_none() && h != source && self.widget_group(h).is_some());
        self.set_file_hover(open);
        let p = self.panel.icon_press.as_mut().unwrap();
        if target != p.target {
            for h in [p.target, target].into_iter().flatten() {
                self.pointer_dirty.insert(h.0 as usize);
            }
            p.target = target;
            p.repaint = true;
        }
    }
    pub fn cancel_icon(&mut self) {
        if let Some(p) = self.panel.icon_press.take() {
            self.set_file_hover(None);
            self.pointer_dirty.insert(p.source.0 as usize);
            if let Some(h) = p.target {
                self.pointer_dirty.insert(h.0 as usize);
            }
        }
        self.drag_preview = None;
    }
    pub fn finish_icon(&mut self, h: HWND, pt: POINT, point: [f32; 2]) -> Result<()> {
        self.track_icon(pt);
        let Some(p) = &self.panel.icon_press else {
            return Ok(());
        };
        let (id, source, dragging) = (p.id.clone(), p.source, p.dragging);
        let open = self.panel.file_hover.clone();
        let group = p
            .target
            .and_then(|target| self.widget_group(target))
            .map(str::to_owned);
        self.cancel_icon();
        if dragging {
            self.hover_widget(source, None);
            if let Some((_, app)) = open {
                self.open_dragged_item(&id, &app)?;
            } else if let Some(group) = group {
                self.app_action("assign", &id, &group)?;
                // Reveal the newly moved entry even when the target is paginated.
                let key = group_key(&group);
                if let Some(s) = self.widgets.get(&key) {
                    let mut items = self.entries.iter().filter(|e| e.group == group);
                    let count = items.clone().count();
                    let capacity = self.cfg.group_capacity(&key, s.width, s.height, count);
                    if let Some(i) = items.position(|e| e.id == id) {
                        self.panel.group_pages.insert(group, i / capacity);
                    }
                }
            }
        } else if source == h {
            let hit = self.panel.hit(h, point);
            if matches!(hit.name, "launch" | "tileLaunch") && hit.id == id {
                self.action(h, hit)?;
            }
        }
        Ok(())
    }

    pub fn refresh_icon_drag(&mut self) -> Result<()> {
        let Some(p) = &self.panel.icon_press else {
            return Ok(());
        };
        if self.hidden
            || !self.widgets.values().any(|s| s.hwnd == p.source)
            || !self.entries.iter().any(|e| e.id == p.id)
        {
            self.cancel_icon();
            return Ok(());
        }
        if !p.dragging && p.since.elapsed() < HOLD {
            return Ok(());
        }
        let mut pt = p.at;
        if !cfg!(test) {
            unsafe {
                GetCursorPos(&mut pt)?;
                if GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0 {
                    // WM_LBUTTONUP may still be waiting for the next pump.
                    // Only that message can commit a drop, never polling.
                    if GetCapture() != p.source {
                        self.cancel_icon();
                    }
                    return Ok(());
                }
            }
        }
        self.track_icon(pt);
        let p = self.panel.icon_press.as_ref().unwrap();
        let item = self.entries.iter().find(|e| e.id == p.id).unwrap();
        let label = if let Some((_, id)) = &self.panel.file_hover {
            self.entries
                .iter()
                .find(|e| &e.id == id)
                .map(|e| format!("用 {} 打开", e.title))
        } else {
            p.target
                .and_then(|t| self.widget_group(t))
                .map(|key| format!("移到 {}", self.cfg.group_label(key)))
        };
        let valid = label.is_some();
        let label = label.unwrap_or_else(|| {
            if item.is_app() {
                "拖到其他分组"
            } else {
                "拖到应用或分组"
            }
            .to_owned()
        });
        if self.drag_preview.is_none() {
            let hwnd = native::group_popup(pt, (172, 54), true)?;
            self.drag_preview = Some(Screen::new(&self.gpu, hwnd).inspect_err(|_| unsafe {
                let _ = DestroyWindow(hwnd);
            })?);
        }
        let s = self.drag_preview.as_mut().unwrap();
        native::follow_pointer(s.hwnd, pt)?;
        if p.repaint {
            let done = s.frame(&mut self.gpu, false, |g, s| {
                g.begin(s);
                g.fill([0., 0., s.width, s.height], 0., DARK, 1.);
                g.fill(
                    [0., 0., s.width, s.height],
                    0.,
                    if valid { 0x51bba4 } else { 0x857bf5 },
                    0.28,
                );
                g.border(
                    [1., 1., s.width - 2., s.height - 2.],
                    20.,
                    if valid { 0x9effdc } else { 0xcfc7ff },
                    0.9,
                );
                if item.icon.is_empty() {
                    g.icon("app-window", 13., 13., 28., WHITE);
                } else {
                    g.app_icon(&item.id, &item.icon, [13., 13., 28., 28.]);
                }
                g.text([51., 6., 108., 21.], &item.title, 12, 1, WHITE, 1.);
                g.text(
                    [51., 26., 108., 21.],
                    &label,
                    11,
                    0,
                    if valid { 0x9effdc } else { WHITE },
                    0.92,
                );
                g.end()
            })?;
            self.panel.icon_press.as_mut().unwrap().repaint = !done;
        }
        Ok(())
    }
}
