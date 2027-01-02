//! Freeze the virtual desktop before showing the overlay. Keep the selection
//! and annotations in the overlay window's DIPs even as the controls change DPI.
mod picker;
mod preview;
mod toolbar;
use super::*;
use crate::{
    config::{Quality, Utilities},
    gpu::{Pixels, Snapshot},
};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Graphics::Dwm::DwmFlush,
        System::Com::*,
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
};

const COLORS: [u32; 5] = [0xff425c, 0xffda36, 0x32dc9a, 0x388bff, 0xffffff];
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Pen,
    Marker,
    Arrow,
    Box,
    Text,
}
#[derive(Clone, Copy, PartialEq)]
enum Action {
    Mode(bool),
    Full,
    Reset,
    Cancel,
    Tool(Tool),
    Color,
    Undo,
    Redo,
    Copy,
    Save,
    Format(bool),
    Level(Quality),
    Start,
}

pub(super) enum Outcome {
    Stay,
    Close,
    Record(RECT, Utilities),
}

struct Mark {
    tool: Tool,
    color: u32,
    points: Vec<Point>,
    text: String,
}
fn between(a: Point, b: Point) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        (b[0] - a[0]).abs(),
        (b[1] - a[1]).abs(),
    ]
}
fn grips([x, y, w, h]: Rect) -> impl Iterator<Item = (Point, native::Edges)> {
    [
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
        (0, -1),
        (0, 1),
        (-1, 0),
        (1, 0),
    ]
    .into_iter()
    .map(move |(dx, dy)| {
        (
            [x + w * (dx + 1) as f32 / 2., y + h * (dy + 1) as f32 / 2.],
            native::Edges(dx, dy),
        )
    })
}
fn grip_at(selection: Rect, p: Point) -> Option<native::Edges> {
    grips(selection).find_map(|([x, y], edge)| {
        ((x - p[0]).abs() <= 6. && (y - p[1]).abs() <= 6.).then_some(edge)
    })
}
#[derive(Clone, Copy)]
enum Gesture {
    // A short click locks the window under the press. Once the drag threshold
    // is crossed, moving back to the origin must not turn it into a click.
    Press(Point, Option<Rect>),
    Select(Point),
    Resize(Rect, native::Edges),
}
fn resize([x, y, w, h]: Rect, native::Edges(dx, dy): native::Edges, p: Point) -> Rect {
    between(
        [if dx < 0 { p[0] } else { x }, if dy < 0 { p[1] } else { y }],
        [
            if dx > 0 { p[0] } else { x + w },
            if dy > 0 { p[1] } else { y + h },
        ],
    )
}
fn pixels([x, y, w, h]: Rect, scale: f32) -> RECT {
    let px = |n: f32| (n * scale).round() as i32;
    RECT {
        left: px(x),
        top: px(y),
        right: px(x + w),
        bottom: px(y + h),
    }
}

impl Mark {
    fn draw(&self, g: &mut Gpu, clip: Rect) {
        let a = self.points[0];
        let b = *self.points.last().unwrap();
        let c = self.color;
        match self.tool {
            Tool::Pen | Tool::Marker => {
                let (width, alpha) = if self.tool == Tool::Marker {
                    (15., 0.35)
                } else {
                    (3., 1.)
                };
                for pair in self.points.windows(2) {
                    g.stroke(pair[0], pair[1], width, c, alpha);
                }
                if self.tool == Tool::Pen || self.points.len() == 1 {
                    for [x, y] in &self.points {
                        g.fill(
                            [x - width / 2., y - width / 2., width, width],
                            width / 2.,
                            c,
                            alpha,
                        );
                    }
                }
            }
            Tool::Box => {
                let [x, y, w, h] = between(a, b);
                for dy in [y, y + h] {
                    g.stroke([x, dy], [x + w, dy], 3., c, 1.);
                }
                for dx in [x, x + w] {
                    g.stroke([dx, y], [dx, y + h], 3., c, 1.);
                }
            }
            Tool::Arrow => {
                g.stroke(a, b, 3., c, 1.);
                let angle = (a[1] - b[1]).atan2(a[0] - b[0]);
                for offset in [-0.48, 0.48] {
                    let (sin, cos) = (angle + offset).sin_cos();
                    g.stroke(b, [b[0] + cos * 15., b[1] + sin * 15.], 3., c, 1.);
                }
            }
            Tool::Text => {
                g.private_text(
                    [
                        a[0],
                        a[1],
                        clip[0] + clip[2] - a[0],
                        clip[1] + clip[3] - a[1],
                    ],
                    &self.text,
                    20,
                    5,
                    c,
                );
            }
        }
    }
}

pub(super) struct Snip {
    editor: Option<(Point, native::Editor)>,
    pub(super) window: Window,
    image: Snapshot,
    source: frame::Still,
    frames: Vec<RECT>,
    desktop: RECT,
    // Relative to the virtual desktop origin, in the active monitor's DIPs.
    work: Rect,
    ui_scale: f32,
    selection: Option<Rect>,
    gesture: Option<Gesture>,
    marks: Vec<Mark>,
    undone: Vec<Mark>,
    drawing: bool,
    tool: Tool,
    color: usize,
    pub(super) video: bool,
    options: Utilities,
    pressed: Option<Action>,
}
impl Snip {
    pub fn open(g: &Gpu, options: Utilities, video: bool) -> Result<Self> {
        let desktop = frame::bounds();
        let w = (desktop.right - desktop.left) as u32;
        let h = (desktop.bottom - desktop.top) as u32;
        let grab = frame::Grabber::new(desktop, w, h).context("创建截图缓冲区失败")?;
        unsafe {
            let _ = DwmFlush();
        }
        let frames = picker::windows_at_capture(desktop);
        let source = grab.freeze().context("读取桌面画面失败")?;
        let image = g
            .capture_bitmap(w, h, source.bytes())
            .context("载入桌面画面失败")?;
        let window =
            Window::new(g, "StarDesk 截图与录屏", desktop, false).context("创建截图窗口失败")?;
        let pt = cursor_position().context("获取选区起点失败")?;
        let mut session = Self::new(window, image, source, desktop, options);
        session.frames = frames;
        session.video = video;
        session.set_monitor(pt);
        session.window.mouse = [
            (pt.x - desktop.left) as f32 / session.scale(),
            (pt.y - desktop.top) as f32 / session.scale(),
        ];
        if !cfg!(test) {
            native::show(session.window.screen.hwnd);
        }
        Ok(session)
    }
    fn new(
        window: Window,
        image: Snapshot,
        source: frame::Still,
        desktop: RECT,
        options: Utilities,
    ) -> Self {
        let work = [0., 0., window.screen.width, window.screen.height];
        let ui_scale = window.screen.dpi / 96.;
        Self {
            window,
            image,
            source,
            frames: Vec::new(),
            desktop,
            work,
            ui_scale,
            selection: None,
            gesture: None,
            marks: vec![],
            undone: vec![],
            drawing: false,
            tool: Tool::Pen,
            color: 0,
            video: false,
            options,
            pressed: None,
            editor: None,
        }
    }
    fn set_monitor(&mut self, pt: POINT) {
        let (r, scale) = monitor(pt);
        self.ui_scale = scale;
        self.work = [
            r.left - self.desktop.left,
            r.top - self.desktop.top,
            r.right - r.left,
            r.bottom - r.top,
        ]
        .map(|v| v as f32 / scale);
    }
    fn ui_coords<const N: usize>(&self, coords: [f32; N]) -> [f32; N] {
        let ratio = self.scale() / self.ui_scale;
        coords.map(|v| v * ratio)
    }
    fn scale(&self) -> f32 {
        self.window.screen.dpi / 96.
    }
    fn screen_point(&self, p: Point) -> POINT {
        let (x, y) = picker::point(p, self.scale());
        POINT {
            x: self.desktop.left + x,
            y: self.desktop.top + y,
        }
    }
    fn candidate(&self, p: Point) -> Option<Rect> {
        picker::window_at(&self.frames, p, self.scale())
    }
    fn choose(&mut self, target: Option<Rect>, p: Point) {
        self.selection = target.filter(|r| r[2] >= 2. && r[3] >= 2.);
        if self.selection.is_none() {
            self.reset();
        }
        // Pin the controls to the release point even if most of a cross-screen
        // selection lies on another display.
        self.set_monitor(self.screen_point(p));
        self.window.dirty = true;
    }
    fn crop(&self) -> Result<RECT> {
        let r = pixels(self.selection.context("请先框选区域")?, self.scale());
        ensure!(r.right > r.left && r.bottom > r.top, "选区太小");
        Ok(r)
    }
    fn commit_text(&mut self, save: bool) {
        if let Some((origin, editor)) = self.editor.take() {
            let text = editor.text();
            drop(editor);
            if save && !text.trim().is_empty() {
                self.marks.push(Mark {
                    tool: Tool::Text,
                    points: vec![origin],
                    color: COLORS[self.color],
                    text,
                });
                self.undone.clear();
            }
            if !cfg!(test) {
                unsafe {
                    let _ = SetFocus(Some(self.window.screen.hwnd));
                }
            }
            self.window.dirty = true;
        }
    }
    fn reset(&mut self) {
        self.selection = None;
        self.gesture = None;
        self.marks.clear();
        self.undone.clear();
        self.drawing = false;
    }
    fn paint_image(
        g: &mut Gpu,
        s: &Screen,
        image: &Snapshot,
        selection: Option<Rect>,
        marks: &[Mark],
    ) {
        g.draw_capture(image, [0., 0., s.width, s.height]);
        if let Some(r) = selection {
            g.clip(r);
            for mark in marks {
                mark.draw(g, r);
            }
            g.unclip();
        }
    }
    fn export(&self, g: &mut Gpu) -> Result<Pixels> {
        let rect = self.crop()?;
        let screen = &self.window.screen;
        let texture = screen.texture()?;
        // Render only the frozen frame and the annotations into the back buffer.
        // The toolbar, selection border and dimming layer are never presented here.
        g.begin(screen);
        Self::paint_image(g, screen, &self.image, self.selection, &self.marks);
        g.end()?;
        g.read_region(&texture, 0, Some(rect))?
            .pixels(g, true)?
            .context("无法读取选区")
    }
    pub(super) fn set_mode(&mut self, video: bool) {
        self.commit_text(true);
        self.gesture = None;
        self.pressed = None;
        self.drawing = false;
        self.video = video;
        self.window.dirty = true;
    }
    fn perform(&mut self, g: &mut Gpu, owner: HWND, action: Action) -> Result<Outcome> {
        self.window.dirty = true;
        self.commit_text(true);
        match action {
            Action::Cancel => return Ok(Outcome::Close),
            Action::Mode(video) => self.set_mode(video),
            Action::Reset => self.reset(),
            Action::Full => {
                self.reset();
                self.selection =
                    Some([0., 0., self.window.screen.width, self.window.screen.height]);
            }
            Action::Tool(tool) => {
                self.tool = tool;
                if tool == Tool::Marker {
                    self.color = 1;
                }
            }
            Action::Color => self.color = (self.color + 1) % COLORS.len(),
            Action::Undo => {
                if let Some(m) = self.marks.pop() {
                    self.undone.push(m);
                }
            }
            Action::Redo => {
                if let Some(m) = self.undone.pop() {
                    self.marks.push(m);
                }
            }
            Action::Copy if !self.video => {
                let output = self.export(g)?;
                clipboard::system::copy(owner, &clipboard::system::Content::Image(output))?;
                return Ok(Outcome::Close);
            }
            Action::Save if !self.video => {
                if let Some(path) = choose_png(self.window.screen.hwnd)? {
                    save_png(&path, self.export(g)?)?;
                    return Ok(Outcome::Close);
                }
            }
            Action::Format(gif) => self.options.gif = gif,
            Action::Level(q) => self.options.quality = q,
            Action::Start if self.video => {
                let mut area = self.crop()?;
                ensure!(
                    area.right - area.left >= 32 && area.bottom - area.top >= 32,
                    "录屏选区的宽和高至少需要 32 像素"
                );
                area.left += self.desktop.left;
                area.right += self.desktop.left;
                area.top += self.desktop.top;
                area.bottom += self.desktop.top;
                return Ok(Outcome::Record(area, self.options));
            }
            _ => {}
        }
        Ok(Outcome::Stay)
    }
    fn drag(&mut self, p: Point) {
        if let Some(gesture) = self.gesture {
            self.selection = Some(match gesture {
                Gesture::Press(a, _) => {
                    if (a[0] - p[0]).abs().max((a[1] - p[1]).abs()) < 3. {
                        return;
                    }
                    self.gesture = Some(Gesture::Select(a));
                    between(a, p)
                }
                Gesture::Select(a) => between(a, p),
                Gesture::Resize(r, edge) => resize(r, edge, p),
            });
        } else if self.drawing {
            if let Some(mark) = self.marks.last_mut() {
                if matches!(mark.tool, Tool::Arrow | Tool::Box) {
                    mark.points.truncate(1);
                }
                if mark.points.last() != Some(&p) {
                    mark.points.push(p);
                }
            }
        }
    }
    pub fn event(&mut self, g: &mut Gpu, owner: HWND, name: &str, pt: Point) -> Result<Outcome> {
        self.window.track(name, pt);
        let screen = &self.window.screen;
        let p = [
            pt[0].clamp(0., screen.width),
            pt[1].clamp(0., screen.height),
        ];
        if matches!(name, "pointer" | "down" | "double")
            && (self.selection.is_none() || self.gesture.is_some())
            && !inside(self.work, self.ui_coords(p))
        {
            self.set_monitor(self.screen_point(p));
        }
        match name {
            "close" | "display" => return Ok(Outcome::Close),
            "dismissEditor" if unsafe { GetForegroundWindow() } != self.window.screen.hwnd => {
                return Ok(Outcome::Close)
            }
            "down" | "double" => {
                self.commit_text(true);
                let bar = self.toolbar();
                let ui_point = self.ui_coords(p);
                self.pressed = bar.hit(ui_point);
                if inside(bar.bounds, ui_point) {
                    return Ok(Outcome::Stay);
                }
                if let Some((r, edge)) = self
                    .selection
                    .and_then(|r| grip_at(self.ui_coords(r), ui_point).map(|edge| (r, edge)))
                {
                    self.gesture = Some(Gesture::Resize(r, edge));
                } else if self.selection.is_none_or(|r| !inside(r, p)) || self.video {
                    self.reset();
                    self.gesture = Some(Gesture::Press(p, self.candidate(p)));
                } else if self.tool == Tool::Text {
                    let width = 300_f32.min(self.window.screen.width);
                    let rect = [
                        p[0].min(self.window.screen.width - width),
                        p[1].min(self.window.screen.height - 30.),
                        width,
                        30.,
                    ];
                    self.editor = Some((
                        p,
                        native::Editor::new(self.window.screen.hwnd, "annotation", rect, "")?,
                    ));
                } else {
                    self.undone.clear();
                    self.drawing = true;
                    self.marks.push(Mark {
                        tool: self.tool,
                        points: vec![p],
                        color: COLORS[self.color],
                        text: String::new(),
                    });
                }
            }
            "pointer" => self.drag(p),
            "up" => {
                if let Some(action) = self.pressed.take() {
                    if self.toolbar().hit(self.ui_coords(p)) == Some(action) {
                        return self.perform(g, owner, action);
                    }
                } else {
                    self.drag(p);
                    self.drawing = false;
                    if let Some(gesture) = self.gesture.take() {
                        let target = match gesture {
                            Gesture::Press(_, r) => r,
                            _ => self.selection,
                        };
                        self.choose(target, p);
                    }
                }
            }
            "cancelDrag" => {
                self.drawing = false;
                self.gesture = None;
                self.pressed = None;
            }
            _ => {}
        }
        Ok(Outcome::Stay)
    }
    pub fn owns(&self, h: HWND) -> bool {
        self.window.screen.hwnd == h || self.editor.as_ref().is_some_and(|(_, e)| e.hwnd == h)
    }
    pub fn key(
        &mut self,
        g: &mut Gpu,
        owner: HWND,
        key: VIRTUAL_KEY,
        ctrl: bool,
    ) -> Result<Option<Outcome>> {
        if self.editor.is_some() {
            if matches!(key, VK_ESCAPE | VK_RETURN) {
                self.commit_text(key == VK_RETURN);
                return Ok(Some(Outcome::Stay));
            }
            return Ok(None);
        }
        let mouse = self.window.mouse;
        if self.selection.is_none()
            && self.gesture.is_none()
            && !inside(self.toolbar().bounds, self.ui_coords(mouse))
        {
            if key == VK_C && ctrl && !self.video {
                if let Some(rgb) = self.sample(mouse) {
                    clipboard::system::copy(
                        owner,
                        &clipboard::system::Content::Text(format!("#{rgb:06X}")),
                    )?;
                    return Ok(Some(Outcome::Close));
                }
            }
            if key == VK_RETURN {
                if let Some(r) = self.candidate(mouse) {
                    self.choose(Some(r), mouse);
                    return Ok(Some(Outcome::Stay));
                }
            }
        }
        let action = match key {
            VK_ESCAPE => Action::Cancel,
            VK_A if ctrl => Action::Full,
            _ if self.selection.is_none() => return Ok(Some(Outcome::Stay)),
            VK_Z if ctrl => Action::Undo,
            VK_Y if ctrl => Action::Redo,
            VK_C if ctrl && !self.video => Action::Copy,
            VK_S if ctrl && !self.video => Action::Save,
            VK_RETURN if self.video => Action::Start,
            VK_RETURN => Action::Copy,
            _ => return Ok(Some(Outcome::Stay)),
        };
        self.perform(g, owner, action).map(Some)
    }
    pub fn render(&mut self, g: &mut Gpu) -> Result<()> {
        if !self.window.dirty {
            return Ok(());
        }
        let bar = self.toolbar();
        let mouse = self.window.mouse;
        let ui_mouse = self.ui_coords(mouse);
        let selected = self.selection;
        let scale = self.ui_scale;
        let size = self.ui_coords([self.window.screen.width, self.window.screen.height]);
        let work = self.work;
        let video = self.video;
        let image = &self.image;
        let marks = &self.marks;
        let dragging = self.drawing
            || matches!(
                self.gesture,
                Some(Gesture::Select(_) | Gesture::Resize(_, _))
            );
        let over_bar = !dragging && inside(bar.bounds, ui_mouse);
        let picking = selected.is_none() && !over_bar && self.pressed.is_none();
        let preview = if picking {
            match self.gesture {
                Some(Gesture::Press(_, r)) => r,
                _ => self.candidate(mouse),
            }
        } else {
            None
        };
        let [bx, by, bw, bh] = bar.bounds;
        let hint_width = 386_f32.min(self.work[2] - 12.);
        let hint = [
            self.work[0] + (self.work[2] - hint_width) / 2.,
            by + bh + 9.,
            hint_width,
            31.,
        ];
        let avoid = if selected.is_some() {
            bar.bounds
        } else {
            [bx.min(hint[0]), by, bw.max(hint_width), bh + 40.]
        };
        let lens = if picking && !video {
            self.lens(mouse, avoid)
        } else {
            None
        };
        let cursor = if over_bar {
            IDC_ARROW
        } else {
            match self.gesture {
                Some(Gesture::Resize(_, edge)) => edge.cursor(),
                None if !dragging => selected
                    .and_then(|r| grip_at(self.ui_coords(r), ui_mouse))
                    .and_then(|edge| edge.cursor()),
                _ => None,
            }
            .unwrap_or(IDC_CROSS)
        };
        unsafe {
            if let Ok(cursor) = LoadCursorW(None, cursor) {
                let hwnd = self.window.screen.hwnd;
                let previous = SetWindowLongPtrW(hwnd, GWLP_USERDATA, cursor.0 as _);
                if !cfg!(test)
                    && previous as usize != cursor.0 as usize
                    && GetForegroundWindow() == hwnd
                {
                    SetCursor(Some(cursor));
                }
            }
        }
        let outline = selected.or(preview).map(|r| self.ui_coords(r));
        self.window.dirty = !self.window.screen.frame(g, false, |g, s| {
            g.begin(s);
            Self::paint_image(g, s, image, selected.filter(|_| !video), marks);
            g.set_draw_scale(scale);
            if let Some(r) = outline {
                let panels = [avoid, lens.as_ref().map_or(avoid, |l| l.bounds)];
                preview::outline(
                    g,
                    size,
                    work,
                    r,
                    scale,
                    !dragging,
                    if dragging { &[] } else { &panels },
                );
            } else {
                g.fill([0., 0., size[0], size[1]], 0., 0x060b19, 0.52);
            }
            if !dragging {
                if let Some(lens) = lens {
                    lens.paint(g, image);
                }
                bar.paint(g, ui_mouse);
                if selected.is_none() {
                    g.fill(hint, 16., BASE, 0.94);
                    g.text(
                        hint,
                        "单击选窗口  ·  拖动框选  ·  Ctrl+A 全屏  ·  Esc 退出",
                        13,
                        2,
                        WHITE,
                        1.,
                    );
                }
            }
            g.end()
        })?;
        Ok(())
    }
}

fn choose_png(owner: HWND) -> Result<Option<std::path::PathBuf>> {
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            FOS_FORCEFILESYSTEM
                | FOS_OVERWRITEPROMPT
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_STRICTFILETYPES,
        )?;
        dialog.SetTitle(w!("保存截图"))?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("PNG 图片"),
            pszSpec: w!("*.png"),
        }])?;
        dialog.SetDefaultExtension(w!("png"))?;
        dialog.SetFileName(&HSTRING::from(record::filename("png")))?;
        if let Err(e) = dialog.Show(Some(owner)) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(e.into());
        }
        Ok(Some(
            native::owned_path(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?).into(),
        ))
    }
}

fn save_png(path: &std::path::Path, mut img: Pixels) -> Result<()> {
    for px in img.bytes.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        px[3] = 255;
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, img.w, img.h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&img.bytes)?;
    writer.finish()?;
    crate::config::atomic(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{desktop_test, gpu};

    #[test]
    #[ignore = "Real desktop capture in memory only. No display, files or clipboard writes."]
    fn desktop_capture_roundtrip() -> Result<()> {
        let _runtime = crate::Runtime::new()?;
        native::register()?;
        let mut gpu = Gpu::new()?;
        let desktop = frame::bounds();
        println!("virtual desktop {desktop:?}");
        let mut session = Snip::open(&gpu, Utilities::default(), false)?;
        let owner = session.window.screen.hwnd;
        ensure!(!unsafe { IsWindowVisible(owner).as_bool() });
        for _ in 0..3 {
            session.window.dirty = true;
            session.window.screen.wake();
            session.render(&mut gpu).context("绘制截图工具栏失败")?;
        }
        let k = session.scale();
        let point = |x: i32, y: i32| [(x - desktop.left) as f32 / k, (y - desktop.top) as f32 / k];
        let displays = crate::display::displays();
        for (i, display) in displays.iter().enumerate() {
            let a = display.bounds;
            let b = displays[(i + 1) % displays.len()].bounds;
            let from = point(
                a.left + (a.right - a.left) / 3,
                a.top + (a.bottom - a.top) / 3,
            );
            let to = point(
                b.right - (b.right - b.left) / 3,
                b.bottom - (b.bottom - b.top) / 3,
            );
            session.event(&mut gpu, owner, "pointer", from)?;
            let (work, dpi) = monitor(session.screen_point(from));
            assert_eq!(session.ui_scale, dpi);
            let on_screen = |rect, scale, work: RECT| {
                let r = pixels(rect, scale);
                assert!(r.left + desktop.left >= work.left && r.right + desktop.left <= work.right);
                assert!(r.top + desktop.top >= work.top && r.bottom + desktop.top <= work.bottom);
            };
            let bar = session.toolbar().bounds;
            on_screen(bar, dpi, work);
            on_screen(session.lens(from, bar).unwrap().bounds, dpi, work);
            // A fast drag can end on the next monitor without a move message.
            session.event(&mut gpu, owner, "down", from)?;
            session.event(&mut gpu, owner, "up", to)?;
            let (work, dpi) = monitor(session.screen_point(to));
            let bar = session.toolbar().bounds;
            on_screen(bar, dpi, work);
            session.event(&mut gpu, owner, "pointer", from)?;
            assert_eq!(session.ui_scale, dpi);
            assert_eq!(session.toolbar().bounds, bar);
            assert_eq!(session.crop()?, pixels(between(from, to), k));
            session.window.screen.wake();
            session.render(&mut gpu)?;
            // Click the video mode button on the pinned bar in window coordinates.
            let video = [(bar[0] + 110.) * dpi / k, (bar[1] + 24.) * dpi / k];
            for name in ["down", "up"] {
                session.event(&mut gpu, owner, name, video)?;
            }
            assert!(session.video);
            session.set_mode(false);
            session.reset();
        }
        session.perform(&mut gpu, owner, Action::Full)?;
        let selected = session.crop()?;
        ensure!(
            selected.right == desktop.right - desktop.left
                && selected.bottom == desktop.bottom - desktop.top,
            "选区与虚拟桌面不匹配"
        );
        let pixels = session.export(&mut gpu)?;
        ensure!(pixels.w == selected.right as u32 && pixels.h == selected.bottom as u32);
        Ok(())
    }

    #[test]
    fn reverse_selection_rounds_edges_independently() {
        let r = between([200.4, 190.4], [33.2, 13.6]);
        let px = pixels(r, 1.25);
        assert_eq!((px.left, px.top, px.right, px.bottom), (42, 17, 251, 238));
        let r = [10., 30., 200., 120.];
        assert_eq!(grip_at(r, [9., 30.]), Some(native::Edges(-1, -1)));
        assert_eq!(grip_at(r, [210., 150.]), Some(native::Edges(1, 1)));
        assert_eq!(grip_at(r, [111., 90.]), None);
        assert_eq!(grip_at(r, [110., 30.]), Some(native::Edges(0, -1)));
        assert_eq!(
            resize(r, native::Edges(0, -1), [86., 70.]),
            [10., 70., 200., 80.]
        );
        assert_eq!(
            resize(r, native::Edges(1, 0), [260., 15.]),
            [10., 30., 250., 120.]
        );
        assert_eq!(
            resize(r, native::Edges(-1, 1), [240., 190.]),
            [210., 30., 30., 160.]
        );
    }

    #[test]
    #[ignore = "Hidden Direct2D popup, uses the bundled wallpaper and no desktop or clipboard contents"]
    fn overlay_roundtrip() -> Result<()> {
        let _runtime = crate::Runtime::new()?;
        native::register()?;
        let dir = crate::config::data_dir()?;
        println!("Overlay fixtures in {}", dir.display());
        let mut g = Gpu::new()?;
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/images/wind.png");
        let original = gpu::pixels(&g.wic, &gpu::decoder(&g.wic, &file)?, 0, 1620)?;
        let image = g.capture_bitmap(original.w, original.h, &original.bytes)?;
        let desktop = RECT {
            left: 0,
            top: 0,
            right: original.w as i32,
            bottom: original.h as i32,
        };
        let window = Window::new(&g, "Test selection", desktop, false)?;
        let mut snip = Snip::new(
            window,
            image,
            frame::Still::fixture(&original)?,
            desktop,
            Utilities::default(),
        );
        let owner = snip.window.screen.hwnd;
        let w = snip.window.screen.width;
        let h = snip.window.screen.height;
        let preview = |g: &mut Gpu, snip: &mut Snip, name: &str| -> Result<()> {
            snip.window.dirty = true;
            snip.window.screen.wake();
            snip.render(g)?;
            desktop_test::save_png(
                &dir.join(name),
                g.readback(&snip.window.screen.texture()?, 0)?,
            )
        };
        preview(&mut g, &mut snip, "select.png")?;
        let drag = |g: &mut Gpu, snip: &mut Snip, from: Point, to: Point| -> Result<()> {
            snip.event(g, owner, "down", from)?;
            snip.event(g, owner, "pointer", to)?;
            snip.event(g, owner, "up", to)?;
            Ok(())
        };
        let frame = RECT {
            left: 183,
            top: 181,
            right: original.w as i32 - 159,
            bottom: original.h as i32 - 103,
        };
        snip.frames = vec![frame, desktop];
        let p = [w * 0.45, h * 0.48];
        snip.event(&mut g, owner, "pointer", p)?;
        assert!(snip.selection.is_none());
        assert_eq!(pixels(snip.candidate(p).unwrap(), snip.scale()), frame);
        let (px, py) = picker::point(p, snip.scale());
        let offset = ((py * original.w as i32 + px) * 4) as usize;
        let rgb = u32::from_le_bytes(original.bytes[offset..offset + 4].try_into()?) & 0xffffff;
        assert_eq!(snip.sample(p), Some(rgb));
        assert_eq!(snip.sample([-1., -1.]), None);
        preview(&mut g, &mut snip, "window-hover.png")?;
        drag(&mut g, &mut snip, p, [p[0] + 1., p[1] - 1.])?;
        assert_eq!(snip.crop()?, frame);
        snip.event(&mut g, owner, "pointer", [24., 200.])?;
        assert_eq!(snip.crop()?, frame);
        snip.work = [0., 0., w, h];
        preview(&mut g, &mut snip, "window-locked.png")?;
        let clean = snip.export(&mut g)?;
        assert_eq!(clean.w, (frame.right - frame.left) as u32);
        assert_eq!(clean.h, (frame.bottom - frame.top) as u32);
        let start = ((frame.top * original.w as i32 + frame.left) * 4) as usize;
        assert_eq!(clean.bytes[..3], original.bytes[start..start + 3]);
        let [x, y, sw, sh] = snip.selection.unwrap();
        drag(
            &mut g,
            &mut snip,
            [x + sw, y + sh / 2.],
            [x + sw - 20., y + sh / 4.],
        )?;
        assert_eq!(
            snip.crop()?,
            RECT {
                right: frame.right - (20. * snip.scale()).round() as i32,
                ..frame
            }
        );
        snip.perform(&mut g, owner, Action::Reset)?;
        snip.work = [0., 0., w, h];
        snip.event(&mut g, owner, "pointer", [w - 1., h - 1.])?;
        preview(&mut g, &mut snip, "window-edge.png")?;
        snip.event(&mut g, owner, "pointer", p)?;
        snip.key(&mut g, owner, VK_RETURN, false)?;
        assert_eq!(snip.crop()?, frame);
        snip.perform(&mut g, owner, Action::Reset)?;
        snip.work = [0., 0., w, h];
        // A deliberate drag beginning over a window must override snapping.
        drag(
            &mut g,
            &mut snip,
            [w * 0.85, h * 0.72],
            [w * 0.15, h * 0.20],
        )?;
        snip.work = [0., 0., w, h];
        let area = snip.crop()?;
        assert_eq!(
            area,
            pixels(
                between([w * 0.85, h * 0.72], [w * 0.15, h * 0.20]),
                snip.scale()
            )
        );
        let before = snip.export(&mut g)?;
        assert_eq!(
            (before.w, before.h),
            (
                (area.right - area.left) as u32,
                (area.bottom - area.top) as u32
            )
        );
        for y in 0..before.h {
            let row = (y * before.w * 4) as usize;
            let src = (((area.top as u32 + y) * original.w + area.left as u32) * 4) as usize;
            let n = before.w as usize * 4;
            assert!(before.bytes[row..row + n]
                .as_chunks::<4>()
                .0
                .iter()
                .zip(original.bytes[src..src + n].as_chunks::<4>().0)
                .all(|(a, b)| a[..3] == b[..3]));
        }
        snip.perform(&mut g, owner, Action::Tool(Tool::Box))?;
        drag(
            &mut g,
            &mut snip,
            [w * 0.24, h * 0.29],
            [w * 0.43, h * 0.56],
        )?;
        snip.perform(&mut g, owner, Action::Tool(Tool::Arrow))?;
        drag(
            &mut g,
            &mut snip,
            [w * 0.61, h * 0.41],
            [w * 0.45, h * 0.43],
        )?;
        snip.perform(&mut g, owner, Action::Tool(Tool::Text))?;
        snip.event(&mut g, owner, "down", [w * 0.62, h * 0.36])?;
        let edit = snip.editor.as_ref().unwrap().1.hwnd;
        unsafe {
            SetWindowTextW(edit, w!("标注示例"))?;
        }
        snip.key(&mut g, owner, VK_RETURN, false)?;
        assert_eq!(snip.marks.len(), 3);
        preview(&mut g, &mut snip, "annotate.png")?;
        let output = snip.export(&mut g)?;
        assert_ne!(before.bytes, output.bytes);
        save_png(&dir.join("cropped.png"), output)?;
        for _ in 0..3 {
            snip.perform(&mut g, owner, Action::Undo)?;
        }
        assert_eq!(snip.export(&mut g)?.bytes, before.bytes);
        snip.perform(&mut g, owner, Action::Redo)?;
        assert_eq!(snip.marks.len(), 1);
        snip.perform(&mut g, owner, Action::Mode(true))?;
        snip.perform(&mut g, owner, Action::Format(true))?;
        snip.perform(&mut g, owner, Action::Level(Quality::Ultra))?;
        snip.desktop.left = -1920;
        snip.desktop.top = -36;
        preview(&mut g, &mut snip, "record.png")?;
        let Outcome::Record(region, opts) = snip.perform(&mut g, owner, Action::Start)? else {
            panic!("missing recording")
        };
        assert_eq!((region.left, region.top), (area.left - 1920, area.top - 36));
        assert!(opts.gif && opts.quality == Quality::Ultra);
        Ok(())
    }
}
