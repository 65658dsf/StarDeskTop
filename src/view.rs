//! Native Direct2D controls. Each frame uses the same coordinates for drawing
//! and hit testing. Persistent glass surfaces are independent of page content.
use crate::{
    apps::{self, Entry},
    config::{self, group_grid, group_name, Config, WIDGETS},
    dashboard,
    gpu::*,
    media::Background,
    wallpaper::Wall,
};
use anyhow::Result;
mod board;
mod meter;
mod review;
mod status;
mod studio;
mod tools;
mod updates;
use std::{collections::HashMap, rc::Rc, time::Instant};
use windows::Win32::{
    Foundation::HWND, System::SystemInformation::GetLocalTime, UI::WindowsAndMessaging::*,
};
pub const NAV: [(&str, &str); 7] = [
    ("wallpaper", "壁纸库"),
    ("layout-dashboard", "桌面组件"),
    ("grid-2x2", "图标整理"),
    ("heart", "我的收藏"),
    ("layers", "创意工坊"),
    ("settings", "设置"),
    ("panels-top-left", "桌面方案"),
];
pub const WORKSHOP: usize = 4;
pub const SETTINGS: usize = 5;
pub const STUDIO: usize = 6;
pub fn page_enabled(page: usize, cfg: &Config) -> bool {
    page < NAV.len() && (page != WORKSHOP || cfg.extension)
}
pub const WIDGET_NAMES: [(&str, &str); 12] = [
    ("clock-3", "时钟"),
    ("calendar-days", "日历"),
    ("activity", "系统状态"),
    ("sticky-note", "便签"),
    ("grid-2x2-plus", config::CARD_TITLE),
    ("sun", "天气"),
    ("list", "待办事项"),
    ("clock", "倒计时"),
    ("gauge", "番茄钟"),
    ("music", "媒体控制"),
    ("monitor-play", "GPU 监控"),
    ("layout-grid", "图标分组"),
];
use crate::group_edit::icon as group_icon;
pub fn library(page: usize) -> bool {
    matches!(page, 0 | 3 | WORKSHOP)
}
fn tools(page: usize) -> bool {
    library(page) || page == 2
}
pub fn contains([x, y, w, h]: Rect, [mx, my]: [f32; 2]) -> bool {
    mx >= x && my >= y && mx < x + w && my < y + h
}
fn inset([x, y, w, h]: Rect, d: f32) -> Rect {
    [x + d, y + d, w - 2. * d, h - 2. * d]
}
#[derive(Clone, Debug, Default)]
pub struct Hit {
    pub area: Rect,
    pub name: &'static str,
    pub id: String,
    pub accepts_files: bool,
}
pub fn hit_at(hits: &[Hit], point: [f32; 2]) -> Option<&Hit> {
    hits.iter().rev().find(|hit| contains(hit.area, point))
}
fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}
fn smooth(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

const INDICATOR_TIME: f32 = 0.170;
const FADE_TIME: f32 = 0.080;
const SHELF_TIME: f32 = 0.220;
struct Slide {
    start: Instant,
    from: f32,
    progress: f32,
}
impl Slide {
    fn new(start: Instant, from: f32) -> Self {
        Self {
            start,
            from,
            progress: 0.,
        }
    }
    fn advance(&mut self, now: Instant, seconds: f32) {
        self.progress = (now.saturating_duration_since(self.start).as_secs_f32() / seconds).min(1.);
    }
    fn indicator(&self, to: f32) -> f32 {
        lerp(self.from, to, 1. - (1. - self.progress).powi(3))
    }
}
enum Change {
    Page(usize),
    Filter,
}
struct Transition {
    change: Change,
    slide: Slide,
    previous: Option<Snapshot>,
}

// Use the same geometry for painting and input. The clickable track is
// wider than its visible line so the thumb is easy to grab at any DPI.
fn scroll_thumb([x, y, w, h]: Rect, offset: f32, limit: f32) -> Rect {
    let length = (h * h / (h + limit)).clamp(34f32.min(h * 0.5), (h - 12.).max(h * 0.5));
    let t = (offset / limit).clamp(0., 1.);
    [x, y + (h - length) * t, w, length]
}

struct ThumbDrag {
    dialog: bool,
    start: f32,
    offset: f32,
    ratio: f32,
}

pub struct Ui {
    pub files: crate::library::Library,
    pub studio: crate::studio::Pane,
    pub tools: crate::tools::Tools,
    pub page: usize,
    transition: Option<Transition>,
    viewport: [f32; 3],
    indicator: f32,
    filter_indicator: f32,
    pub mouse: [f32; 2],
    pub widget_mouse: Option<(HWND, [f32; 2])>,
    pub icon_press: Option<crate::icon_drag::IconPress>,
    pub hits: HashMap<usize, Rc<Vec<Hit>>>,
    pub file_hover: Option<(HWND, String)>,
    pub query: String,
    pub selection: Option<String>,
    filter: usize,
    expanded: bool,
    expansion: f32,
    expanding: Option<Slide>,
    pub full: bool,
    pub scroll: f32,
    pub goal: f32,
    pub limit: f32,
    pub toast: Option<(String, Instant)>,
    pub modal: Option<(&'static str, String)>,
    pub recording: Option<crate::shortcuts::Recorder>,
    pub restore: Option<Box<Config>>,
    pub dialog_focus: Option<usize>,
    pub drag: Option<String>,
    pub month: i32,
    pub desktop_disks: status::Pages,
    pub preview_disks: status::Pages,
    pub board: dashboard::Editor,
    pub desktop_board: dashboard::Viewport,
    pub preview_board: dashboard::Viewport,
    pub tile_pages: HashMap<String, usize>,
    pub group_pages: HashMap<String, usize>,
    pub group_scroll: f32,
    pub group_limit: f32,
    thumb_drag: Option<ThumbDrag>,
    pub motion: bool,
    pub manual_pause: bool,
    pub new_group: String,
    pub frame_time: Instant,
    pub meter: Option<meter::FrameMeter>,
}
impl Ui {
    pub fn new() -> Self {
        Self {
            files: Default::default(),
            studio: crate::studio::Pane {
                style_key: "clock".into(),
                ..Default::default()
            },
            tools: Default::default(),
            page: 0,
            transition: None,
            viewport: [0.; 3],
            indicator: 0.,
            filter_indicator: 0.,
            mouse: [-400.; 2],
            widget_mouse: None,
            icon_press: None,
            hits: HashMap::new(),
            file_hover: None,
            query: String::new(),
            selection: None,
            filter: 0,
            expanded: false,
            expansion: 0.,
            expanding: None,
            full: false,
            scroll: 0.,
            goal: 0.,
            limit: 0.,
            toast: None,
            modal: None,
            recording: None,
            restore: None,
            dialog_focus: None,
            drag: None,
            month: 0,
            desktop_disks: status::Pages::default(),
            preview_disks: status::Pages::default(),
            board: dashboard::Editor::default(),
            desktop_board: dashboard::Viewport::default(),
            preview_board: dashboard::Viewport::default(),
            tile_pages: HashMap::new(),
            group_pages: HashMap::new(),
            group_scroll: 0.,
            group_limit: 0.,
            thumb_drag: None,
            motion: true,
            manual_pause: false,
            new_group: String::new(),
            frame_time: Instant::now(),
            meter: None,
        }
    }
    pub fn jump(&mut self, page: usize) {
        self.transition = None;
        self.set_page(page);
    }
    fn set_page(&mut self, page: usize) {
        self.page = page;
        self.filter = 0;
        self.filter_indicator = 0.;
        self.full = false;
        self.expanded = false;
        self.expansion = 0.;
        self.expanding = None;
        self.selection = None;
        self.query.clear();
        self.manual_pause = false;
        self.reset_scroll();
        self.limit = 0.;
    }
    pub fn navigate(&mut self, page: usize, now: Instant) {
        self.thumb_drag = None;
        self.clear_review();
        self.modal = None;
        if !self.motion || self.full || (page == self.page && self.transition.is_none()) {
            self.jump(page);
            return;
        }
        if self.target() == page {
            return;
        }
        self.transition = Some(Transition {
            change: Change::Page(page),
            slide: Slide::new(now, self.indicator),
            previous: None,
        });
    }
    pub fn target(&self) -> usize {
        match &self.transition {
            Some(Transition {
                change: Change::Page(page),
                ..
            }) => *page,
            _ => self.page,
        }
    }
    pub fn select_filter(&mut self, filter: usize, now: Instant) {
        if self.page != self.target() {
            return;
        }
        if filter != self.filter {
            self.filter = filter;
            self.transition = self.motion.then(|| Transition {
                change: Change::Filter,
                slide: Slide::new(now, self.filter_indicator),
                previous: None,
            });
            if !self.motion {
                self.filter_indicator = filter as f32;
            }
        }
        self.reset_scroll();
    }
    pub fn toggle_shelf(&mut self, now: Instant) {
        self.set_expanded(!self.expanded, now);
        self.thumb_drag = None;
        self.goal = 0.;
        self.frame_time = now;
        if !self.motion {
            self.scroll = 0.;
        }
    }
    pub fn set_expanded(&mut self, expanded: bool, now: Instant) {
        if self.expanded == expanded {
            return;
        }
        self.expanded = expanded;
        let to = if expanded { 1. } else { 0. };
        self.expanding =
            (self.motion && self.expansion != to).then(|| Slide::new(now, self.expansion));
        if self.expanding.is_none() {
            self.expansion = to;
        }
    }
    // Change the live page once, before layout. The outgoing frame stays on
    // the GPU, so the incoming page never has to fade in from an empty wall.
    pub fn advance(&mut self, now: Instant) -> bool {
        let target = self.target();
        let changed = self.page != target;
        let close_preview = changed && self.selection.is_some();
        if changed {
            self.set_page(target);
        }
        if let Some(t) = &mut self.transition {
            t.slide.advance(now, INDICATOR_TIME);
            if matches!(t.change, Change::Filter) {
                self.filter_indicator = t.slide.indicator(self.filter as f32);
            }
            if t.slide.progress >= 1. {
                self.transition = None;
            }
        }
        if let Some(slide) = &mut self.expanding {
            slide.advance(now, SHELF_TIME);
            let t = slide.progress;
            let to = if self.expanded { 1. } else { 0. };
            self.expansion = lerp(slide.from, to, smooth(t));
            if t >= 1. {
                self.expansion = to;
                self.expanding = None;
            }
        }
        close_preview
    }
    pub fn reset_scroll(&mut self) {
        self.thumb_drag = None;
        self.scroll = 0.;
        self.goal = 0.;
    }
    fn scroll_to(&mut self, dialog: bool, value: f32, immediate: bool) {
        if dialog {
            self.group_scroll = value.clamp(0., self.group_limit);
        } else {
            self.goal = value.clamp(0., self.limit);
            if immediate {
                self.scroll = self.goal;
            }
        }
    }
    pub fn wheel(&mut self, delta: f32) {
        if self.thumb_drag.is_some() {
            return;
        }
        match self.modal.as_ref().map(|m| m.0) {
            Some("editCard")
                if contains(self.board.viewport.area, self.mouse) || self.board.dragging() =>
            {
                self.board.viewport.step(delta.signum() as i32);
                self.board.motion(self.mouse);
            }
            Some("pickGroups" | "assign" | "editCard" | "chooseWall" | "report" | "city") => {
                self.scroll_to(true, self.group_scroll + delta * 104., true)
            }
            None if self.page == 1
                && contains(self.preview_board.area, self.mouse)
                && self.preview_board.step(delta.signum() as i32) => {}
            None => self.scroll_to(false, self.goal + delta * 118., false),
            _ => {}
        }
    }
    pub fn press_scrollbar(&mut self, hit: &Hit, y: f32) {
        let dialog = hit.id == "dialog";
        let (offset, limit) = if dialog {
            (self.group_scroll, self.group_limit)
        } else {
            (self.scroll, self.limit)
        };
        if limit <= 0. || hit.area[3] <= 0. {
            return;
        }
        let thumb = scroll_thumb(hit.area, offset, limit);
        if y >= thumb[1] && y <= thumb[1] + thumb[3] {
            self.scroll_to(dialog, offset, true);
            self.thumb_drag = Some(ThumbDrag {
                dialog,
                start: y,
                offset,
                ratio: limit / (hit.area[3] - thumb[3]),
            });
        } else {
            let step = hit.area[3] * if y < thumb[1] { -0.9 } else { 0.9 };
            self.scroll_to(dialog, offset + step, false);
        }
    }
    pub fn drag_scrollbar(&mut self, y: f32) -> bool {
        let Some(d) = &self.thumb_drag else {
            return false;
        };
        self.scroll_to(d.dialog, d.offset + (y - d.start) * d.ratio, true);
        true
    }
    pub fn release_scrollbar(&mut self) -> bool {
        self.thumb_drag.take().is_some()
    }
    pub fn transitioning(&self) -> bool {
        self.transition.is_some() || self.expanding.is_some()
    }
    pub fn animating(&self) -> bool {
        // A long Present must never let the clock end the animation before
        // we actually submit an opaque, stationary frame of the new page.
        self.transitioning() || (self.goal - self.scroll).abs() > 0.25
    }
    pub fn hit(&self, h: HWND, p: [f32; 2]) -> Hit {
        self.hits
            .get(&(h.0 as usize))
            .and_then(|v| hit_at(v, p))
            .cloned()
            .unwrap_or_default()
    }
    // The title and the two small buttons belong to the same clipped card.
    // Ignore the separate favorite button in the large preview toolbar.
    pub fn wallpaper_at(&self, h: HWND, p: [f32; 2]) -> Option<&str> {
        if self.modal.is_some() || !library(self.page) || self.page != self.target() {
            return None;
        }
        self.hits
            .get(&(h.0 as usize))?
            .iter()
            .rev()
            .find(|v| v.name == "select" && contains(v.area, p))
            .map(|v| v.id.as_str())
    }
}
pub struct Model<'a> {
    pub accent: Option<u32>,
    pub autostart: &'a crate::autostart::Controller,
    pub updates: &'a crate::update::Controller,
    pub fetching_defaults: bool,
    pub displays: &'a [crate::display::Display],
    pub auto_pause: Option<&'static str>,
    pub scene_preview: Option<crate::media::ScenePreview>,
    pub cfg: &'a Config,
    pub walls: &'a [Wall],
    pub entries: &'a [Entry],
    pub active: Option<&'a str>,
    pub paused: bool,
    pub local: bool,
    pub keeping: bool,
    pub hidden: bool,
    pub engine: bool,
    pub acrylic: bool,
    pub stats: &'a crate::monitor::Stats,
}
impl Model<'_> {
    fn shown(&self, u: &Ui) -> Option<&Wall> {
        let id = u.selection.as_deref().or(self.active);
        self.walls.iter().find(|w| Some(w.id.as_str()) == id)
    }
    fn groups(&self) -> Vec<&str> {
        apps::groups(self.cfg).collect()
    }
    fn group_section(&self, name: &str) -> usize {
        if self.cfg.groups.iter().any(|s| s == name) {
            return 3;
        }
        let mut flags = 0;
        for e in self.entries.iter().filter(|e| e.group == name) {
            flags |= if e.is_app() { 1 } else { 2 };
        }
        match flags {
            1 => 0,
            2 => 1,
            3 => 2,
            _ => usize::from(apps::FILE_GROUPS.contains(&name)),
        }
    }
    fn controls(&self, u: &Ui) -> Vec<(&'static str, &'static str)> {
        let mut actions = vec![];
        if let Some(w) = self.shown(u) {
            let active = Some(w.id.as_str()) == self.active;
            if !active {
                actions.push(("back", "undo-2"));
            }
            if matches!(w.kind, "video" | "gif")
                || (!active
                    && w.kind == "scene"
                    && self.scene_preview == Some(crate::media::ScenePreview::Video))
                || (active && self.engine && matches!(w.kind, "web" | "scene"))
            {
                actions.push((
                    "pause",
                    if if active { self.paused } else { u.manual_pause } {
                        "play"
                    } else {
                        "pause"
                    },
                ));
            }
            if active && self.local {
                if w.kind == "video" {
                    actions.push((
                        "mute",
                        if self.cfg.muted {
                            "volume-x"
                        } else {
                            "volume-2"
                        },
                    ));
                }
                actions.push(("reset", "rotate-ccw"));
            }
            actions.push(("favorite", "heart"));
            actions.push(("details", "info"));
        }
        actions.push(("full", if u.full { "minimize" } else { "expand" }));
        actions
    }
}
struct IconGroup<'a> {
    name: &'a str,
    custom: bool,
    entries: Vec<&'a Entry>,
    rect: Rect,
}

#[derive(Default)]
struct IconFlow<'a> {
    groups: Vec<IconGroup<'a>>,
    items_per_row: usize,
    height: f32,
}

impl<'a> IconFlow<'a> {
    const GAP: f32 = 16.;
    const MIN_CARD: f32 = 376.;
    const MIN_ITEM: f32 = 172.;
    const ROW: f32 = 48.;

    fn new(width: f32, cfg: &'a Config, entries: &'a [Entry], filter: usize, query: &str) -> Self {
        let query = query.trim().to_lowercase();
        let mut by_group: HashMap<&str, Vec<&Entry>> = HashMap::new();
        for entry in entries {
            if filter != 0 && (filter == 1) != entry.is_app() {
                continue;
            }
            if !query.is_empty()
                && !format!(
                    "{} {} {}",
                    entry.title,
                    entry.group,
                    cfg.group_label(&entry.group)
                )
                .to_lowercase()
                .contains(&query)
            {
                continue;
            }
            by_group.entry(&entry.group).or_default().push(entry);
        }
        let mut groups: Vec<_> = apps::groups(cfg)
            .filter_map(|name| {
                let custom = cfg.groups.iter().any(|g| g == name);
                let entries = by_group.remove(name).unwrap_or_default();
                if entries.is_empty() && (!custom || filter != 0 || !query.is_empty()) {
                    return None;
                }
                Some(IconGroup {
                    name,
                    custom,
                    entries,
                    rect: [0.; 4],
                })
            })
            .collect();
        if groups.is_empty() {
            return Self::default();
        }
        // Keep the configured group order. Equal-height columns fill left to right.
        let columns =
            (((width + Self::GAP) / (Self::MIN_CARD + Self::GAP)) as usize).clamp(1, groups.len());
        let pitch = (width + Self::GAP) / columns as f32;
        let card_width = pitch - Self::GAP;
        let items_per_row = (((card_width - 30.) / Self::MIN_ITEM) as usize).max(1);
        let mut next = vec![0f32; columns];
        let mut height = 0f32;
        for group in &mut groups {
            let col = (0..columns)
                .min_by(|&a, &b| next[a].total_cmp(&next[b]))
                .unwrap();
            let rows = group.entries.len().div_ceil(items_per_row).max(1);
            let card_height = 74. + rows as f32 * Self::ROW;
            group.rect = [col as f32 * pitch, next[col], card_width, card_height];
            let bottom = next[col] + card_height;
            height = height.max(bottom);
            next[col] = bottom + Self::GAP;
        }
        Self {
            groups,
            items_per_row,
            height,
        }
    }
}

struct Shelf {
    rect: Rect,
    area: Rect,
    cols: usize,
    card_width: f32,
    step: f32,
}
impl Shelf {
    fn new(x: f32, width: f32, h: f32, margin: f32, header: f32, expansion: f32) -> Self {
        let compact = if h < 700. {
            242.
        } else {
            (h * 0.34).clamp(259., 322.)
        };
        let height = lerp(compact, h - margin - header - 122., expansion);
        let y = h - margin - height;
        let area = [x + 21., y + 69., width - 42., height - 82.];
        let cols = if width < 720. {
            3
        } else if width < 1130. {
            4
        } else {
            5
        };
        let card_width = (area[2] + 16.) / cols as f32 - 16.;
        // Interpolate from the original single row, not the growing viewport.
        let step = lerp(compact - 82. + 10., card_width * 0.6 + 46., expansion);
        Self {
            rect: [x, y, width, height],
            area,
            cols,
            card_width,
            step,
        }
    }
}
struct Layout<'a> {
    page: usize,
    workshop: bool,
    w: f32,
    h: f32,
    m: f32,
    x: f32,
    wide: f32,
    side: Rect,
    search: Rect,
    add: Rect,
    shelf: Shelf,
    hero: Rect,
    header: f32,
    icons: IconFlow<'a>,
}
impl<'a> Layout<'a> {
    fn new(s: &Screen, u: &Ui, m: &Model<'a>) -> Self {
        let (w, h) = (s.width, s.height);
        let gap = if w < 1110. { 16. } else { 24. };
        let margin = if w < 1110. { 15. } else { 20. };
        let nav = if w < 1110. { 177. } else { 202. };
        let x = margin + gap + nav;
        let wide = w - x - margin;
        let add = [w - margin - 234., margin + 3., 112., 38.];
        let sw = (w * 0.2).clamp(155., 266.);
        let search = [add[0] - 12. - sw, add[1], sw, 38.];
        let header = margin + 64.;
        let shelf = Shelf::new(x, wide, h, margin, header, u.expansion);
        let apply = m.shown(u).is_some_and(|s| Some(s.id.as_str()) != m.active);
        let bw = m.controls(u).len() as f32 * 39. + 10. + if apply { 132. } else { 0. };
        let hero = if u.full {
            [(w - bw) / 2., h - 72., bw, 48.]
        } else {
            [w - margin - 8. - bw, shelf.rect[1] - 72., bw, 48.]
        };
        Self {
            page: u.page,
            workshop: m.cfg.extension,
            w,
            h,
            m: margin,
            x,
            wide,
            side: [margin, margin, nav, h - 2. * margin],
            search,
            add,
            shelf,
            hero,
            header,
            // Both glass and controls must use exactly the same measured rectangles.
            icons: if u.page == 2 {
                IconFlow::new(wide, m.cfg, m.entries, u.filter, &u.query)
            } else {
                IconFlow::default()
            },
        }
    }
    fn nav_y(&self, index: usize) -> f32 {
        if index == SETTINGS {
            return self.h - self.m - 59.;
        }
        let index = if index == STUDIO {
            4 + usize::from(self.workshop)
        } else {
            index
        };
        self.m
            + if self.h < 700. { 77. } else { 94. }
            + index as f32 * 50.
            + if index >= 3 { 64. } else { 0. }
    }
    fn apps_area(&self) -> Rect {
        let y = self.header + 103.;
        [self.x, y, self.wide, self.h - self.m - y]
    }
}
impl Transition {
    fn opacity(&self) -> f32 {
        // Finish blending text before the selection marker finishes sliding.
        1. - smooth((self.slide.progress * INDICATOR_TIME / FADE_TIME).min(1.))
    }
    fn blend(&self, g: &Gpu, l: &Layout, hits: &mut Vec<Hit>) {
        let Some(frame) = &self.previous else { return };
        let opacity = self.opacity();
        match self.change {
            Change::Page(_) => {
                // Keep the moving sidebar marker live. Include the margins
                // around it, so changing wallpaper blur has no visible seam.
                let [x, y, w, h] = inset(l.side, 10.);
                for r in [
                    [0., 0., x, l.h],
                    [x, 0., w, y],
                    [x, y + h, w, l.h - y - h],
                    [x + w, 0., l.w - x - w, l.h],
                ] {
                    g.blend(frame, r, opacity);
                }
                if opacity > 0.5 {
                    hits.retain(|h| matches!(h.name, "nav" | "drag" | "min" | "max" | "close"));
                }
            }
            Change::Filter => {
                let mut area = if library(l.page) {
                    l.shelf.area
                } else {
                    l.apps_area()
                };
                area[2] += 14.; // scrollbar
                g.blend(frame, area, opacity);
                if opacity > 0.5 {
                    hits.retain(|h| !contains(area, [h.area[0], h.area[1]]));
                }
            }
        }
    }
}
pub fn draw(g: &mut Gpu, s: &Screen, u: &mut Ui, m: &Model, b: &Background) -> Result<()> {
    let now = Instant::now();
    let dt = now.duration_since(u.frame_time).as_secs_f32().min(0.045);
    u.frame_time = now;
    u.goal = u.goal.clamp(0., u.limit);
    u.scroll += (u.goal - u.scroll) * if u.motion { 1. - (-20. * dt).exp() } else { 1. };
    if (u.goal - u.scroll).abs() < 0.3 {
        u.scroll = u.goal;
    }
    let l = Layout::new(s, u, m);
    let page = u.page;
    let viewport = [s.width, s.height, s.dpi];
    if u.viewport != viewport || u.full || u.modal.is_some() {
        u.transition = None;
    }
    if let Some(t) = &mut u.transition {
        // Copy once, before overwriting the last complete frame. Retargeting
        // therefore starts with the exact composite that was on screen.
        if t.opacity() <= 0. || (matches!(t.change, Change::Filter) && u.expanding.is_some()) {
            t.previous = None;
        } else if t.previous.is_none() {
            t.previous = s.snapshot(g).ok();
            if t.previous.is_none() {
                u.transition = None;
            }
        }
    }
    u.indicator = l.nav_y(page);
    if let Some(Transition {
        change: Change::Page(_),
        slide,
        ..
    }) = &u.transition
    {
        u.indicator = slide.indicator(u.indicator);
    }
    if u.transition.is_none() {
        u.filter_indicator = u.filter as f32;
    }

    g.wallpaper(
        s,
        &b.tex,
        u.mouse,
        Backdrop {
            dim: if u.full {
                -1.
            } else if library(page) {
                0.
            } else {
                1.
            },
            glass: m.cfg.glass,
            follow: m.cfg.follow,
        },
    );
    if !u.full {
        g.panel(l.side, 26., 1.);
        if tools(page) {
            g.panel(l.search, 19., 1.);
        }
        if library(page) {
            g.panel(l.shelf.rect, 26., 1.);
        }
    }
    if library(page) {
        g.panel(l.hero, 24., 1.);
    } else if m.cfg.glass && !u.full {
        let mut layer = Painter {
            g,
            m,
            u,
            hwnd: s.hwnd,
            hits: Vec::new(),
            active: false,
            clip: None,
            glass_pass: true,
        };
        layer.page(&l);
    }
    g.begin(s);
    let mut p = Painter {
        g,
        m,
        u,
        hwnd: s.hwnd,
        hits: vec![],
        active: true,
        clip: None,
        glass_pass: false,
    };
    if !p.u.full {
        p.chrome(&l, unsafe { IsZoomed(s.hwnd).as_bool() });
    }
    p.page(&l);
    if let Some(t) = &p.u.transition {
        t.blend(p.g, &l, &mut p.hits);
    }
    if let Some((key, id)) = p.u.modal.clone() {
        if p.u.reviewing() {
            p.review_dialog(&l, s, &b.tex, key, &id)?;
        } else {
            p.dialog(&l, key, &id);
        }
    }
    if let Some(id) = &p.u.drag {
        if let Some(e) = m.entries.iter().find(|e| &e.id == id) {
            let r = [p.u.mouse[0] + 8., p.u.mouse[1] + 8., 175., 42.];
            p.g.fill(r, 14., DARK, 0.95);
            let target =
                p.u.file_hover
                    .as_ref()
                    .and_then(|(_, id)| m.entries.iter().find(|a| &a.id == id));
            if let Some(app) = target {
                p.g.text(
                    inset(r, 9.),
                    &format!("用 {} 打开", app.title),
                    12,
                    0,
                    0x9effdc,
                    1.,
                );
            } else {
                p.g.text(inset(r, 9.), &e.title, 12, 0, WHITE, 1.);
            }
        }
    }
    if let Some(meter) = &p.u.meter {
        if library(page) && p.u.modal.is_none() {
            let label = if b.still() {
                "静态壁纸   ·   窗口按需刷新"
            } else if !b.animated() {
                "预览已暂停   ·   窗口按需刷新"
            } else {
                meter.label(&b.id)
            };
            let width = if label.contains("FPS") { 316. } else { 216. };
            let x = if p.u.full {
                (l.w - width) / 2.
            } else {
                l.x + 4.
            };
            let area = [x, if p.u.full { 18. } else { l.header }, width, 32.];
            p.g.fill(area, 16., DARK, 0.86);
            p.g.border(area, 16., WHITE, 0.24);
            p.g.text(area, label, 12, 2, WHITE, 1.);
        }
    }
    if let Some((text, time)) = &p.u.toast {
        if time.elapsed().as_secs_f32() < 3.4 {
            let w = (text.chars().count() as f32 * 14. + 50.).min(l.w - 100.);
            let r = [(l.w - w) / 2., l.h - 82., w, 42.];
            p.g.fill(r, 21., DARK, 0.94);
            p.g.text(inset(r, 8.), text, 13, 2, WHITE, 1.);
        } else {
            p.u.toast = None;
        }
    }
    p.u.hits.insert(s.hwnd.0 as usize, Rc::new(p.hits));
    p.g.end()?;
    p.u.viewport = viewport;
    Ok(())
}

struct Painter<'a, 'm> {
    g: &'a mut Gpu,
    m: &'a Model<'m>,
    u: &'a mut Ui,
    hwnd: HWND,
    hits: Vec<Hit>,
    active: bool,
    clip: Option<Rect>,
    glass_pass: bool,
}
impl Painter<'_, '_> {
    fn highlight_drop(&mut self, area: Rect, entry: &Entry) -> bool {
        if !self.active
            || !entry.accepts_files
            || !self
                .u
                .file_hover
                .as_ref()
                .is_some_and(|(h, id)| *h == self.hwnd && *id == entry.id)
        {
            return false;
        }
        let r = inset(area, 1.);
        self.g.fill(r, 10., 0x38d5ad, 0.26);
        self.g.border(r, 10., 0xa3ffdf, 1.);
        self.g.border(inset(r, 1.), 9., 0xa3ffdf, 0.55);
        true
    }
    fn drop_badge(&mut self, [x, y, w, h]: Rect) {
        let width = w.min(56.);
        let tag = [x + (w - width) * 0.5, y + (h - 18.) * 0.5, width, 18.];
        self.g.fill(tag, 9., 0x103c39, 0.98);
        self.g.text(
            tag,
            if width < 46. {
                "打开"
            } else {
                "松开打开"
            },
            10,
            3,
            0xc2ffef,
            1.,
        );
    }
    fn hit(&mut self, r: Rect, name: &'static str, id: &str) {
        self.add_hit(r, name, id, false);
    }
    fn entry_hit(&mut self, r: Rect, name: &'static str, entry: &Entry) {
        self.add_hit(r, name, &entry.id, entry.accepts_files);
    }
    fn add_hit(&mut self, mut r: Rect, name: &'static str, id: &str, accepts_files: bool) {
        if !self.active {
            return;
        }
        if let Some(c) = self.clip {
            let left = r[0].max(c[0]);
            let top = r[1].max(c[1]);
            r = [
                left,
                top,
                (r[0] + r[2]).min(c[0] + c[2]) - left,
                (r[1] + r[3]).min(c[1] + c[3]) - top,
            ];
            if r[2] <= 0. || r[3] <= 0. {
                return;
            }
        }
        self.hits.push(Hit {
            area: r,
            name,
            id: id.to_owned(),
            accepts_files,
        })
    }
    fn clip(&mut self, r: Rect) {
        if !self.glass_pass {
            self.g.clip(r);
        }
        self.clip = Some(r);
    }
    fn unclip(&mut self) {
        if !self.glass_pass {
            self.g.unclip();
        }
        self.clip = None;
    }
    fn label(&mut self, r: Rect, text: &str, size: u16, flags: u8) {
        self.g.text(r, text, size, flags, self.g.fg, 1.);
    }
    fn soft(&mut self, r: Rect, text: &str) {
        self.g.text(r, text, 12, 0, self.g.fg, 0.76);
    }
    fn button(&mut self, r: Rect, name: &'static str, id: &str, icon: &str) {
        let hover = contains(r, self.u.mouse);
        let liked = name == "favorite" && self.m.cfg.favorites.iter().any(|f| f == id);
        let color = if liked { PINK } else { self.g.fg };
        if hover {
            self.g.fill(
                r,
                r[3] * 0.5,
                if name == "close" { 0xdd3557 } else { self.g.fg },
                if name == "close" { 0.95 } else { 0.13 },
            );
        }
        let size = if r[2] < 32. { 15. } else { 18. };
        self.g.icon(
            icon,
            r[0] + (r[2] - size) * 0.5,
            r[1] + (r[3] - size) * 0.5,
            size,
            color,
        );
        self.hit(r, name, id);
    }
    fn pill(&mut self, r: Rect, name: &'static str, id: &str, text: &str, main: bool) {
        let hover = contains(r, self.u.mouse);
        self.g.fill(
            r,
            r[3] * 0.5,
            self.g.fg,
            if main {
                if hover {
                    1.
                } else {
                    0.94
                }
            } else if hover {
                0.21
            } else {
                0.09
            },
        );
        self.g.border(r, r[3] * 0.5, WHITE, 0.21);
        let txt = if !main {
            self.g.fg
        } else if self.g.fg == DARK {
            WHITE
        } else {
            DARK
        };
        self.g.text(r, text, 13, 3, txt, 1.);
        self.hit(r, name, id);
    }
    fn card(&mut self, r: Rect) {
        if self.glass_pass {
            self.g.clipped_panel(r, 21., 1., self.clip);
            return;
        }
        if self.m.cfg.glass {
            self.g.border(r, 21., WHITE, 0.18);
            return;
        }
        self.g.fill(
            r,
            21.,
            if self.g.fg == WHITE { 0x242844 } else { WHITE },
            0.48,
        );
        self.g.fill(r, 21., WHITE, 0.085);
        self.g.border(r, 21., WHITE, 0.25);
    }
    fn toggle(&mut self, x: f32, y: f32, on: bool, name: &'static str, id: &str) {
        let r = [x, y, 42., 24.];
        self.g.fill(
            r,
            12.,
            if on { 0x8378ec } else { 0x11152e },
            if on { 1. } else { 0.36 },
        );
        self.g.border(r, 12., WHITE, 0.23);
        self.g.fill(
            [x + if on { 21. } else { 3. }, y + 3., 18., 18.],
            9.,
            WHITE,
            1.,
        );
        self.hit(inset(r, -5.), name, id);
    }
    fn chrome(&mut self, l: &Layout, max: bool) {
        let m = l.m;
        let x = m + 13.;
        let width = l.side[2] - 26.;
        let fg = self.g.fg;
        self.g.icon("logo", x + 10., m + 24., 38., WHITE);
        self.label(
            [x + 56., m + 20., width - 56., 44.],
            "StarDesk",
            if width > 155. { 21 } else { 18 },
            1,
        );
        let target = self.u.target();
        let chosen = [x, self.u.indicator, width, 46.];
        self.g.fill(chosen, 15., WHITE, 0.16);
        self.g.border(chosen, 15., WHITE, 0.3);
        for (idx, (icon, title)) in NAV.iter().enumerate() {
            if !page_enabled(idx, self.m.cfg) {
                continue;
            }
            let y = l.nav_y(idx);
            let r = [x, y, width, 46.];
            if idx != target && contains(r, self.u.mouse) {
                self.g.fill(r, 15., WHITE, 0.09);
            }
            self.g.icon(icon, x + 17., y + 13., 20., fg);
            self.label(
                [x + 49., y, width - 51., 46.],
                title,
                14,
                (idx == target) as u8,
            );
            self.hit(r, "nav", &idx.to_string());
        }
        let d = l.nav_y(3);
        self.g
            .fill([x + 13., d - 48., width - 26., 1.], 0., fg, 0.18);
        self.soft([x + 16., d - 33., 100., 22.], "我的空间");
        if !self.m.cfg.favorites.is_empty() {
            self.soft(
                [x + width - 30., d, 27., 46.],
                &self.m.cfg.favorites.len().to_string(),
            );
        }
        let bottom = l.nav_y(SETTINGS);
        let has_update = self.m.updates.available();
        if has_update {
            let badge = [x + width - 64., bottom + 12., 52., 22.];
            self.g.fill(badge, 11., 0x86ffdc, 1.);
            self.g.text(badge, "有更新", 12, 3, DARK, 1.);
        }
        self.g
            .fill([x + 13., bottom - 12., width - 26., 1.], 0., fg, 0.17);
        let last = STUDIO;
        if l.nav_y(last) + 51. < bottom - 79. {
            self.g
                .fill([x + 15., bottom - 68., 35., 35.], 11., WHITE, 0.1);
            self.g.icon("monitor", x + 22., bottom - 60., 21., fg);
            self.g
                .fill([x + 40., bottom - 65., 6., 6.], 3., 0x80ffd3, 1.);
            self.label([x + 61., bottom - 71., 100., 22.], "主显示器", 13, 1);
            self.soft(
                [x + 61., bottom - 49., 105., 18.],
                &format!(
                    "{} × {}",
                    unsafe { GetSystemMetrics(SM_CXSCREEN) },
                    unsafe { GetSystemMetrics(SM_CYSCREEN) }
                ),
            );
        }
        self.hit([m, m, l.side[2], 72.], "drag", "");
        self.hit([l.x, 0., l.w - l.x, 64.], "drag", "");
        self.label([l.x + 5., m, 195., 44.], NAV[self.u.page].1, 24, 1);
        if library(l.page) {
            let import = &self.u.files.import;
            let download = &self.u.files.download;
            let badge = if import.running
                || !import.errors.is_empty()
                || import.total > 1 && !download.running && download.errors.is_empty()
            {
                Some(import.status("导入"))
            } else if download.running || !download.errors.is_empty() {
                Some(download.status("下载"))
            } else {
                None
            };
            if let Some(text) = badge {
                let bw = (l.search[0] - l.x - 130.).clamp(90., 154.);
                self.pill(
                    [l.search[0] - bw - 12., m + 5., bw, 34.],
                    "studio",
                    "report",
                    &text,
                    false,
                );
            }
        }
        if self.u.page == 1 {
            let editing = self.u.studio.editing;
            self.pill(
                l.add,
                "studio",
                "edit",
                if editing {
                    "完成编辑"
                } else {
                    "编辑桌面"
                },
                editing,
            );
            if !self.m.cfg.studio.history.is_empty() {
                self.pill(
                    [l.add[0] - 108., l.add[1], 98., l.add[3]],
                    "studio",
                    "undo|0",
                    "撤销布局",
                    false,
                );
            }
        }
        if self.u.page == STUDIO {
            if self.u.studio.tab == 0 {
                self.pill(l.add, "studio", "onboard|0", "使用指南", false);
            } else {
                self.pill(l.add, "studio", "save", "＋  保存方案", true);
            }
        }
        if self.u.page == SETTINGS {
            self.pill(
                l.add,
                "update",
                "show",
                if has_update {
                    "发现新版本"
                } else {
                    "软件更新"
                },
                has_update,
            );
        }
        if tools(l.page) {
            let [x, y, w, h] = l.search;
            self.g.icon("search", x + 14., y + 10., 18., fg);
            let text = if self.u.query.is_empty() {
                if self.u.page == 2 {
                    "搜索图标"
                } else {
                    "搜索壁纸"
                }
            } else {
                &self.u.query
            };
            self.g.text([x + 41., y, w - 50., h], text, 13, 0, fg, 0.83);
            if w >= 205. && self.u.query.is_empty() {
                self.g.border([x + w - 51., y + 9., 40., 20.], 6., fg, 0.18);
                self.g
                    .text([x + w - 51., y + 9., 40., 20.], "Ctrl K", 11, 2, fg, 0.78);
            }
            self.hit(l.search, "search", "");
            if self.u.page == 2 {
                self.pill(l.add, "add", "", "＋  手动添加", true);
            } else {
                self.pill(l.add, "import", "", "＋  导入壁纸", true);
            }
        }
        for (n, (name, icon)) in [
            ("min", "minus"),
            ("max", if max { "copy" } else { "square" }),
            ("close", "x"),
        ]
        .into_iter()
        .enumerate()
        {
            self.button(
                [l.w - m - 104. + n as f32 * 36., m + 6., 32., 32.],
                name,
                "",
                icon,
            );
        }
    }
    fn page(&mut self, l: &Layout) {
        let page = l.page;
        if library(page) {
            self.library(l);
            return;
        }
        let [x, y, w, h] = [l.x, l.header, l.wide, l.h - l.header - l.m];
        if page == STUDIO {
            self.studio([x, y, w, h]);
            return;
        }
        if page == 1 || page == 2 {
            self.card([x, y, w, 62.]);
            if self.glass_pass {
                if page == 1 {
                    self.widgets([x, y + 78., w, h - 78.]);
                } else {
                    self.apps(l.apps_area(), &l.icons);
                }
                return;
            }
            if page == 1 {
                let hint = (!self.m.cfg.locked || self.u.studio.editing) && w >= 790.;
                self.label(
                    [
                        x + 20.,
                        y + if hint { 6. } else { 0. },
                        w - 390.,
                        if hint { 27. } else { 62. },
                    ],
                    &format!("桌面上有 {} 个组件", self.m.cfg.widgets.len()),
                    15,
                    1,
                );
                if hint {
                    self.soft(
                        [x + 20., y + 31., w - 380., 23.],
                        "拖标题栏移动，拖边角缩放。按住 Alt 可暂时关闭吸附",
                    );
                }
                self.pill(
                    [x + w - 336., y + 13., 98., 36.],
                    if self.u.studio.editing {
                        "studio"
                    } else {
                        "lock"
                    },
                    if self.u.studio.editing { "edit" } else { "" },
                    if self.u.studio.editing {
                        "完成编辑"
                    } else if self.m.cfg.locked {
                        "已锁定"
                    } else {
                        "可拖动"
                    },
                    false,
                );
                self.pill(
                    [x + w - 226., y + 13., 98., 36.],
                    "resetWidgets",
                    "",
                    "重置布局",
                    false,
                );
                self.pill(
                    [x + w - 116., y + 13., 98., 36.],
                    "toggleAll",
                    "",
                    if self.m.hidden {
                        "显示全部"
                    } else {
                        "隐藏全部"
                    },
                    false,
                );
                self.widgets([x, y + 78., w, h - 78.]);
            } else {
                let apps = self.m.entries.iter().filter(|e| e.is_app()).count();
                let total = self.m.entries.len();
                let fw = ((w - 389.) / 3.).clamp(70., 100.);
                self.filter_bar([x + 13., y + 11., fw * 3., 40.], 3, WHITE, 0.22);
                for (i, (title, amount)) in
                    [("全部", total), ("应用", apps), ("文件", total - apps)]
                        .iter()
                        .enumerate()
                {
                    let tab = [x + 13. + i as f32 * fw, y + 11., fw, 40.];
                    self.filter_tab(tab, i, &format!("{title}  {amount}"), 13);
                }
                self.pill(
                    [x + w - 348., y + 13., 92., 36.],
                    "rescan",
                    "",
                    "重新扫描",
                    false,
                );
                self.pill(
                    [x + w - 246., y + 13., 92., 36.],
                    "newGroup",
                    "",
                    "新建分组",
                    false,
                );
                self.pill(
                    [x + w - 144., y + 13., 126., 36.],
                    "pickGroups",
                    "",
                    &format!("桌面分组  {}", self.m.cfg.pinned_groups().count()),
                    false,
                );
                self.soft(
                    [x + 6., y + 68., w - 12., 28.],
                    "可将多个分组同时放到桌面。拖动图标可调整分组，原文件保留在原位置。",
                );
                self.apps(l.apps_area(), &l.icons);
            }
        } else {
            self.settings([x, y, w, h]);
        }
    }
    fn filter_bar(&mut self, r: Rect, count: usize, color: u32, alpha: f32) {
        let [x, y, w, h] = r;
        let width = w / count as f32;
        self.g.fill(r, h / 2., DARK, 0.21);
        let marker = [x + width * self.u.filter_indicator, y, width, h];
        self.g.fill(inset(marker, 3.), h / 2. - 3., color, alpha);
    }
    fn filter_tab(&mut self, tab: Rect, i: usize, title: &str, size: u16) {
        let selected = self.u.filter == i;
        if !selected && contains(tab, self.u.mouse) {
            self.g
                .fill(inset(tab, 3.), tab[3] / 2. - 3., self.g.fg, 0.09);
        }
        self.label(tab, title, size, if selected { 3 } else { 2 });
        self.hit(tab, "filter", &i.to_string());
    }
    fn scroll_limit(&mut self, v: f32) -> f32 {
        let limit = v.max(0.);
        if self.active {
            self.u.limit = limit;
            self.u.scroll = self.u.scroll.min(limit);
            self.u.goal = self.u.goal.min(limit);
        }
        self.u.scroll.min(limit)
    }
    fn scrollbar(&mut self, [x, y, w, h]: Rect, dialog: bool) {
        let (offset, limit) = if dialog {
            (self.u.group_scroll, self.u.group_limit)
        } else {
            (self.u.scroll, self.u.limit)
        };
        if self.glass_pass || limit <= 0.5 || h < 20. {
            return;
        }
        let track = [x + w, y + 1., 14., h - 2.];
        let thumb = scroll_thumb(track, offset, limit);
        let held = self
            .u
            .thumb_drag
            .as_ref()
            .is_some_and(|d| d.dialog == dialog);
        let hover = contains(track, self.u.mouse) && self.u.modal.is_some() == dialog;
        let rail = [track[0] + 2., track[1], 10., track[3]];
        self.g
            .fill(rail, 5., DARK, if held || hover { 0.42 } else { 0.26 });
        self.g.border(rail, 5., WHITE, 0.17);
        let radius = if held || hover { 4. } else { 3. };
        self.g.fill(
            [
                track[0] + 7. - radius,
                thumb[1] + 1.,
                radius * 2.,
                thumb[3] - 2.,
            ],
            radius,
            if held { 0xcac6ff } else { WHITE },
            if held || hover { 1. } else { 0.78 },
        );
        self.hit(track, "scrollbar", if dialog { "dialog" } else { "" });
    }
    fn library(&mut self, l: &Layout) {
        let hero = l.hero;
        let wall = self.m.shown(self.u);
        let id = wall.map_or("", |w| &w.id);
        let active = Some(id) == self.m.active;
        let mut xx = hero[0] + 5.;
        if !active && wall.is_some() {
            let external = wall.is_some_and(|w| matches!(w.kind, "scene" | "web"));
            self.pill(
                [xx, hero[1] + 6., 126., 36.],
                "apply",
                id,
                if external {
                    "通过扩展打开"
                } else {
                    "应用到桌面"
                },
                true,
            );
            xx += 132.;
        }
        for (key, icon) in self.m.controls(self.u) {
            self.button([xx + 1., hero[1] + 6., 36., 36.], key, id, icon);
            xx += 39.;
        }
        if self.u.full {
            return;
        }
        let [x, y, w, _] = l.shelf.rect;
        let paused = if active {
            self.m.paused
        } else {
            self.u.manual_pause
        };
        let status = if paused {
            "已暂停"
        } else if let Some(reason) = self.m.auto_pause {
            reason
        } else if active {
            "正在使用"
        } else {
            "预览中"
        };
        let source = match wall.map(|w| w.source) {
            Some("workshop") => "创意工坊",
            Some("import") => "本地导入",
            Some("builtin") => "内置壁纸",
            Some("engine") => "Wallpaper Engine",
            _ => "系统背景",
        };
        let kind = match wall.map(|w| w.kind) {
            Some("video") if wall.is_some_and(|w| crate::mpkg::is_package(&w.file)) => "MPKG 视频",
            Some("video") => "视频",
            Some("gif") => "动图",
            Some("scene") => match self.m.scene_preview {
                Some(crate::media::ScenePreview::Video) => "场景 · 视频预览",
                Some(crate::media::ScenePreview::Image) => "场景 · 静态预览",
                _ => "场景 · 封面预览",
            },
            Some("web") => "网页",
            _ => "静态",
        };
        let title = wall.map_or("系统桌面", |w| w.title.as_str());
        let caption = format!("{status}   |   {source} · {kind}");
        let width = caption
            .chars()
            .map(|c| match c {
                ' ' | '|' => 4.,
                '·' => 5.,
                c if c.is_ascii() => 7.,
                _ => 13.,
            })
            .sum::<f32>()
            + 38.;
        let badge = width.min(w - 12.);
        self.g.fill([x, y - 102., badge, 28.], 14., DARK, 0.56);
        self.g.fill(
            [x + 10., y - 91., 7., 7.],
            3.5,
            if paused || self.m.auto_pause.is_some() {
                0xfec880
            } else {
                0x8affd7
            },
            1.,
        );
        self.g.text(
            [x + 24., y - 100., badge - 30., 24.],
            &caption,
            13,
            0,
            WHITE,
            1.,
        );
        let tw = hero[0] - x - 20.;
        let size = if w > 820. { 36 } else { 28 };
        self.g
            .text([x + 9., y - 71., tw, 55.], title, size, 1, DARK, 0.56);
        self.g
            .text([x + 8., y - 73., tw, 55.], title, size, 1, WHITE, 1.);
        self.shelf_content(l.page, &l.shelf);
    }
    fn shelf_content(&mut self, page: usize, shelf: &Shelf) {
        let [x, y, w, _] = shelf.rect;
        let fg = self.g.fg;
        let id = self.m.shown(self.u).map_or("", |wall| &wall.id);
        let query = self.u.query.to_lowercase();
        let walls = self
            .u
            .files
            .listing(self.m.walls, self.m.cfg, page, self.u.filter, &query)
            .to_vec();
        self.label(
            [x + 21., y, 110., 66.],
            match page {
                3 => "我的收藏",
                WORKSHOP => "本地订阅",
                _ => "我的壁纸",
            },
            18,
            1,
        );
        self.g.fill([x + 104., y + 22., 28., 22.], 11., fg, 0.1);
        self.label(
            [x + 104., y + 22., 28., 22.],
            &walls.len().to_string(),
            11,
            2,
        );
        let filters = if page == 0 { 4 } else { 3 };
        let fw = if w < 730. { 59. } else { 65. };
        let fx = x + w - 116. - fw * filters as f32;
        let order = match self.m.cfg.studio.order {
            config::Order::Library => "默认",
            config::Order::Recent => "最近使用",
            config::Order::Imported => "导入时间",
            config::Order::Title => "名称",
            config::Order::Resolution => "分辨率",
        };
        self.g
            .icon("arrow-down-wide-narrow", fx - 102., y + 25., 16., fg);
        self.label([fx - 82., y + 16., 74., 34.], order, 12, 2);
        self.hit([fx - 110., y + 16., 104., 34.], "studio", "order");
        self.filter_bar([fx, y + 16., fw * filters as f32, 34.], filters, fg, 0.19);
        for (idx, text) in ["全部", "动态", "静态", "本地导入"]
            .iter()
            .take(filters)
            .enumerate()
        {
            let r = [fx + fw * idx as f32, y + 16., fw, 34.];
            self.filter_tab(r, idx, text, 12);
        }
        self.g.fill([x + w - 101., y + 22., 1., 22.], 0., fg, 0.18);
        self.button(
            [x + w - 91., y + 17., 32., 32.],
            "expand",
            "",
            if self.u.expanded {
                "minimize"
            } else {
                "grid-2x2"
            },
        );
        self.button(
            [x + w - 53., y + 17., 32., 32.],
            "refresh",
            "",
            "refresh-cw",
        );
        let Shelf {
            area,
            cols,
            card_width: cw,
            step,
            ..
        } = *shelf;
        let rows = walls.len().div_ceil(cols);
        let scroll = self.scroll_limit(rows as f32 * step - area[3] - 10.);
        self.clip(area);
        if walls.is_empty() && page == 0 && query.is_empty() && self.u.filter == 0 {
            let cx = area[0] + area[2] * 0.5;
            let cy = area[1] + area[3] * 0.5;
            if self.m.fetching_defaults {
                self.label(area, "正在下载默认壁纸，也可以直接导入本地文件", 14, 2);
            } else {
                self.label(
                    [area[0], cy - 42., area[2], 30.],
                    "这里还没有壁纸，可以导入本地文件或下载默认壁纸",
                    14,
                    2,
                );
                self.pill(
                    [cx - 85., cy + 4., 170., 36.],
                    "fetchDefaults",
                    "",
                    "下载默认壁纸",
                    true,
                );
            }
        } else if walls.is_empty() {
            self.label(
                area,
                if query.is_empty() {
                    "这里还没有壁纸"
                } else {
                    "没有找到匹配的壁纸"
                },
                15,
                2,
            );
        }
        for (idx, index) in walls.into_iter().enumerate() {
            let v = &self.m.walls[index];
            let xx = area[0] + (idx % cols) as f32 * (cw + 16.);
            let yy = area[1] + (idx / cols) as f32 * step - scroll;
            if yy + step < area[1] || yy > area[1] + area[3] {
                continue;
            }
            let pic = [xx + 2., yy + 2., cw - 4., step - 49.];
            let key = if self.u.files.hover.as_ref() == Some(&v.id) {
                crate::library::HOVER_KEY
            } else {
                &v.id
            };
            if !self.g.image(key, pic, 15.) {
                self.g.fill(pic, 15., DARK, 0.38);
                self.g.icon(
                    if v.kind == "video" { "play" } else { "image" },
                    xx + cw / 2. - 15.,
                    yy + step / 2. - 39.,
                    30.,
                    fg,
                );
            }
            self.g.border(
                pic,
                15.,
                WHITE,
                if id == v.id || contains(pic, self.u.mouse) {
                    0.96
                } else {
                    0.18
                },
            );
            if v.kind != "image" {
                self.g.fill([xx + 10., yy + 10., 49., 21.], 11., DARK, 0.62);
                self.g.text(
                    [xx + 10., yy + 10., 49., 21.],
                    match v.kind {
                        "video" if crate::mpkg::is_package(&v.file) => "MPKG",
                        "video" => "视频",
                        "web" => "网页",
                        "scene" => "场景",
                        _ => "动图",
                    },
                    11,
                    2,
                    WHITE,
                    1.,
                );
            }
            let foot = yy + step - 46.;
            self.label(
                [
                    xx + 3.,
                    foot,
                    cw - if v.source == "import" { 68. } else { 36. },
                    35.,
                ],
                &v.title,
                13,
                0,
            );
            self.hit([xx, yy, cw, step - 10.], "select", &v.id);
            self.button([xx + cw - 32., foot, 31., 32.], "favorite", &v.id, "heart");
            if v.source == "import" {
                self.button(
                    [xx + cw - 62., foot, 30., 32.],
                    "forgetWall",
                    &v.id,
                    "trash-2",
                );
            }
        }
        self.unclip();
        self.scrollbar(area, false);
    }
    fn widgets(&mut self, r: Rect) {
        let [x, y, w, h] = r;
        let cols = if w < 765. { 2 } else { 3 };
        let cw = (w - 16. * (cols - 1) as f32) / cols as f32;
        let ch = ((h - 16.) / 2.).max(208.);
        let rows = WIDGET_NAMES.len().div_ceil(cols);
        let scroll = self.scroll_limit((ch + 16.) * rows as f32 - 16. - h);
        self.clip(r);
        for (idx, (icon, title)) in WIDGET_NAMES.iter().enumerate() {
            let (row, col) = (idx / cols, idx % cols);
            let xx = x + col as f32 * (cw + 16.);
            let yy = y + row as f32 * (ch + 16.) - scroll;
            let height = ch;
            if yy + height <= y || yy >= y + h {
                continue;
            }
            self.card(inset([xx, yy, cw, height], 1.));
            if self.glass_pass {
                continue;
            }
            self.g.icon(icon, xx + 19., yy + 20., 18., self.g.fg);
            if idx == WIDGETS.len() {
                self.label([xx + 46., yy + 10., cw - 152., 38.], title, 15, 1);
                self.pill(
                    [xx + cw - 111., yy + 13., 93., 32.],
                    "pickGroups",
                    "",
                    "＋ 添加分组",
                    false,
                );
                self.group_summary([xx + 17., yy + 58., cw - 34., height - 72.]);
                continue;
            }
            let key = WIDGETS[idx].0;
            let extra = if key == "custom" {
                let width = if cw < 264. { 45. } else { 60. };
                let button = [xx + cw - width - 72., yy + 14., width, 30.];
                self.pill(button, "editCard", "", "编辑", false);
                width + 8.
            } else {
                0.
            };
            self.label([xx + 46., yy + 10., cw - 108. - extra, 38.], title, 15, 1);
            self.toggle(
                xx + cw - 62.,
                yy + 17.,
                self.m.cfg.widgets.iter().any(|s| s == key),
                "widget",
                key,
            );
            self.widget_body(key, [xx + 19., yy + 58., cw - 38., height - 79.], false);
        }
        self.unclip();
        self.scrollbar(r, false);
    }
    fn widget_body(&mut self, key: &str, [x, y, w, h]: Rect, desktop: bool) {
        let clock = unsafe { GetLocalTime() };
        let fg = self.g.fg;
        match key {
            "clock" => {
                let days = ["日", "一", "二", "三", "四", "五", "六"];
                self.label(
                    [x, y + h / 2. - 39., w, 52.],
                    &format!(
                        "{:02}:{:02}:{:02}",
                        clock.wHour, clock.wMinute, clock.wSecond
                    ),
                    (w * 0.15).min(h * 0.42).clamp(24., 46.) as u16,
                    3,
                );
                self.g.text(
                    [x, y + h / 2. + 14., w, 26.],
                    &format!(
                        "{} 月 {} 日  星期{}",
                        clock.wMonth, clock.wDay, days[clock.wDayOfWeek as usize]
                    ),
                    13,
                    2,
                    fg,
                    0.78,
                );
            }
            "calendar" => {
                let mon = i32::from(clock.wYear) * 12 + i32::from(clock.wMonth) - 1 + self.u.month;
                let (year, month) = (mon / 12, mon % 12 + 1);
                let y0 = year - i32::from(month < 3);
                let first = (y0 + y0 / 4 - y0 / 100
                    + y0 / 400
                    + [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][month as usize - 1]
                    + 7)
                    % 7;
                let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
                let count = [
                    31,
                    if leap { 29 } else { 28 },
                    31,
                    30,
                    31,
                    30,
                    31,
                    31,
                    30,
                    31,
                    30,
                    31,
                ][month as usize - 1];
                let narrow = w < 165.;
                let month_text = if narrow {
                    format!("{year}.{month:02}")
                } else {
                    format!("{year} 年 {month} 月")
                };
                self.label(
                    [x, y, w - 57., 26.],
                    &month_text,
                    if narrow { 11 } else { 13 },
                    1,
                );
                self.button([x + w - 57., y, 26., 26.], "month", "-1", "chevron-left");
                self.button([x + w - 27., y, 26., 26.], "month", "1", "chevron-right");
                let cw = w / 7.;
                let ch = ((h - 32.) / 7.).min(48.);
                for (k, t) in ["一", "二", "三", "四", "五", "六", "日"]
                    .iter()
                    .enumerate()
                {
                    self.g
                        .text([x + k as f32 * cw, y + 31., cw, ch], t, 11, 2, fg, 0.6);
                }
                for day in 1..=count {
                    let k = day + first - 1;
                    let cell = [
                        x + (k % 7) as f32 * cw,
                        y + 31. + (k / 7 + 1) as f32 * ch,
                        cw,
                        ch,
                    ];
                    if self.u.month == 0 && day == i32::from(clock.wDay) {
                        self.g.fill(inset(cell, 1.), 10., 0x8e82fc, 0.85);
                    }
                    self.label(
                        cell,
                        &day.to_string(),
                        if narrow || ch < 18. { 10 } else { 12 },
                        2,
                    );
                }
            }
            "system" => self.status([x, y, w, h], desktop),
            "custom" => self.custom_card([x, y, w, h], desktop),
            "weather" | "todo" | "countdown" | "pomodoro" | "music" | "gpu" => {
                self.tool_body(key, [x, y, w, h])
            }
            "note" => {
                let r = [x, y, w, h];
                self.g.fill(r, 12., DARK, 0.12);
                let note = &self.m.cfg.note;
                if h < 68. || w < 114. {
                    let line = note
                        .lines()
                        .next()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("写便签…");
                    self.g.text(inset(r, 5.), line, 11, 0, fg, 0.93);
                    self.hit(inset(r, 3.), "note", "");
                    return;
                }
                self.g.text(
                    inset(r, 10.),
                    if note.is_empty() {
                        "写下一件想记住的事…"
                    } else {
                        note
                    },
                    14,
                    4,
                    fg,
                    0.93,
                );
                self.hit(inset(r, 7.), "note", "");
            }
            _ => {}
        }
    }
    fn group_row(&mut self, r: Rect, name: &str) {
        let [x, y, w, h] = r;
        let count = self.m.entries.iter().filter(|e| e.group == name).count();
        let on = self.m.cfg.pinned(name);
        let hot = contains(r, self.u.mouse);
        self.g.fill(
            r,
            12.,
            WHITE,
            if hot {
                0.14
            } else if on {
                0.09
            } else {
                0.045
            },
        );
        let (icon, color) = group_icon(self.m.cfg, name);
        self.g.icon(
            icon,
            x + 11.,
            y + h / 2. - 8.,
            16.,
            if self.g.fg == WHITE { color } else { DARK },
        );
        self.label(
            [x + 36., y, w - 125., h],
            self.m.cfg.group_label(name),
            13,
            1,
        );
        self.g.text(
            [x + w - 91., y, 32., h],
            &count.to_string(),
            12,
            2,
            self.g.fg,
            0.68,
        );
        self.toggle(x + w - 53., y + (h - 24.) / 2., on, "pinGroup", name);
        self.hit(r, "pinGroup", name);
    }
    fn group_summary(&mut self, [x, y, w, h]: Rect) {
        let m = self.m;
        let mut list: Vec<_> = m.cfg.pinned_groups().collect();
        let count = list.len();
        for name in apps::available(m.cfg, m.entries) {
            if !m.cfg.pinned(name) {
                list.push(name);
            }
        }
        if list.is_empty() {
            self.soft([x, y, w, h], "暂无分组，可在「图标整理」中添加");
            return;
        }
        let cap = ((h - 29.) / 43.).floor().max(1.) as usize;
        let step = ((h - 29.) / cap as f32).min(53.);
        for (i, name) in list.iter().take(cap).enumerate() {
            self.group_row([x, y + i as f32 * step, w, step - 5.], name);
        }
        let foot = [x, y + h - 25., w, 30.];
        self.soft(foot, &format!("已放置 {count} 个分组"));
        let button = [x + w - 90., foot[1], 90., 30.];
        self.g.text(button, "管理全部  ›", 12, 3, self.g.fg, 0.97);
        self.hit(button, "pickGroups", "");
    }

    fn group_picker(&mut self, l: &Layout) {
        let m = self.m;
        let names = apps::available(m.cfg, m.entries);
        let mut sections = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for name in names {
            sections[m.group_section(name)].push(name);
        }
        let content = sections
            .iter()
            .filter(|v| !v.is_empty())
            .map(|v| 39. + v.len().div_ceil(2) as f32 * 51.)
            .sum::<f32>();
        let w = 568.;
        let h = (content + 116.).clamp(265., (l.h - 54.).max(265.));
        let x = (l.w - w) / 2.;
        let y = (l.h - h) / 2.;
        let panel = [x, y, w, h];
        self.g.fill(panel, 24., 0x22263c, 0.99);
        self.g.border(panel, 24., WHITE, 0.29);
        let saved = self.g.fg;
        self.g.fg = WHITE;
        self.hit(panel, "blank", "");
        self.label([x + 25., y + 15., w - 130., 34.], "桌面分组", 19, 1);
        self.soft(
            [x + 25., y + 46., w - 123., 26.],
            &format!(
                "已放置 {} 个分组，可同时开启多个，分别拖动位置。",
                m.cfg.pinned_groups().count()
            ),
        );
        self.pill(
            [x + w - 94., y + 22., 70., 34.],
            "dismiss",
            "",
            "完成",
            true,
        );
        self.g
            .fill([x + 23., y + 83., w - 46., 1.], 0., WHITE, 0.13);
        let area = [x + 22., y + 90., w - 44., h - 108.];
        self.u.group_limit = (content - area[3]).max(0.);
        self.u.group_scroll = self.u.group_scroll.clamp(0., self.u.group_limit);
        self.clip(area);
        let mut top = area[1] - self.u.group_scroll;
        if content == 0. {
            self.label(area, "还没有图标，先在「图标整理」中添加", 14, 2);
        }
        for (heading, items) in ["应用软件", "文件与文件夹", "应用与文件", "自定义分组"]
            .into_iter()
            .zip(sections)
        {
            if items.is_empty() {
                continue;
            }
            self.label([area[0] + 3., top, area[2], 36.], heading, 14, 1);
            top += 39.;
            let cw = (area[2] - 10.) / 2.;
            for (i, name) in items.iter().enumerate() {
                let row = [
                    area[0] + (i % 2) as f32 * (cw + 10.),
                    top + (i / 2) as f32 * 51.,
                    cw,
                    44.,
                ];
                if row[1] + row[3] >= area[1] && row[1] <= area[1] + area[3] {
                    self.group_row(row, name);
                }
            }
            top += items.len().div_ceil(2) as f32 * 51.;
        }
        self.unclip();
        self.scrollbar(area, true);
        self.g.fg = saved;
    }

    fn desktop_group(&mut self, hwnd: HWND, name: &str, w: f32, h: f32, collapsed: bool) {
        let list: Vec<_> = self.m.entries.iter().filter(|e| e.group == name).collect();
        let (icon, color) = group_icon(self.m.cfg, name);
        let target = self
            .u
            .icon_press
            .as_ref()
            .is_some_and(|p| p.target == Some(hwnd));
        if target {
            self.g.fill([1., 1., w - 2., h - 2.], 20., 0x68edcb, 0.2);
            for d in [1.5, 2.5] {
                self.g.border(inset([0., 0., w, h], d), 19., 0x9affe1, 0.98);
            }
        }
        let count_visible = w >= 320. || target;
        let title_end = w - if count_visible { 178. } else { 115. };
        let title = [10., 8., title_end - 10., 32.];
        let editing = contains(title, self.u.mouse) && self.u.icon_press.is_none();
        if editing {
            self.g.fill(title, 10., self.g.fg, 0.15);
            self.g.border(title, 10., self.g.fg, 0.32);
            self.g.icon("pencil", title_end - 23., 16., 16., self.g.fg);
        }
        self.g.icon(
            icon,
            17.,
            15.,
            18.,
            if self.g.fg == DARK { DARK } else { color },
        );
        self.label(
            [43., 7., title_end - if editing { 70. } else { 44. }, 34.],
            self.m.cfg.group_label(name),
            14,
            1,
        );
        if count_visible {
            let category = ["应用", "文件", "混合", "自建"][self.m.group_section(name)];
            self.g.text(
                [w - 177., 8., 61., 32.],
                &if target {
                    "松开移入".into()
                } else {
                    format!("{category} · {}", list.len())
                },
                11,
                2,
                self.g.fg,
                0.77,
            );
        }
        self.hit([0., 0., w - 110., 47.], "moveStart", "");
        self.hit(title, "editGroup", name);
        self.button([w - 76., 10., 29., 28.], "pickGroups", "", "settings-2");
        self.button([w - 42., 10., 29., 28.], "pinGroup", name, "x");
        if collapsed {
            return;
        }
        self.g.fill([16., 45., w - 32., 1.], 0., WHITE, 0.12);
        if list.is_empty() {
            self.label(
                [12., 48., w - 24., h - 56.],
                "分组为空，可在图标整理中添加",
                12,
                2,
            );
            return;
        }
        let (columns, capacity) = group_grid(w, h, list.len());
        let pages = list.len().div_ceil(capacity);
        let page = self
            .u
            .group_pages
            .get(name)
            .copied()
            .unwrap_or(0)
            .min(pages - 1);
        let cw = (w - 22.) / columns as f32;
        for (idx, e) in list.iter().skip(page * capacity).take(capacity).enumerate() {
            let x = 11. + (idx % columns) as f32 * cw;
            let y = 55. + (idx / columns) as f32 * 59.;
            let tile = [x, y - 3., cw, 55.];
            let pressed = self
                .u
                .icon_press
                .as_ref()
                .is_some_and(|p| p.source == hwnd && p.id == e.id);
            let opening = self.highlight_drop(tile, e);
            let hot = contains(tile, self.u.mouse)
                && self.u.icon_press.is_none()
                && self.u.file_hover.is_none();
            if hot || pressed {
                let r = [x + 1., y - 5., cw - 2., 56.];
                self.g.fill(
                    r,
                    11.,
                    if pressed { 0x7866ef } else { self.g.fg },
                    if pressed { 0.6 } else { 0.2 },
                );
                self.g.border(
                    r,
                    11.,
                    if pressed { 0xd6ceff } else { self.g.fg },
                    if pressed { 1. } else { 0.54 },
                );
                self.g
                    .fill([x + 9., y - 4., cw - 18., 1.], 0.5, WHITE, 0.38);
            }
            let size = if pressed {
                26.
            } else if hot {
                31.
            } else {
                28.
            };
            let left = x + (cw - size) * 0.5;
            let top = y + (28. - size) * 0.5;
            if e.icon.is_empty() {
                self.g.icon(icon, left, top, size, color);
            } else {
                self.g.app_icon(&e.id, &e.icon, [left, top, size, size]);
            }
            let caption = [x + 2., y + 30., cw - 4., 20.];
            if opening {
                self.drop_badge(caption);
            } else {
                self.label(caption, &e.title, 11, if hot || pressed { 3 } else { 2 });
            }
            self.entry_hit(tile, "launch", e);
        }
        if pages > 1 {
            self.label(
                [w / 2. - 43., h - 35., 86., 27.],
                &format!("{} / {}", page + 1, pages),
                12,
                2,
            );
            if page > 0 {
                self.button(
                    [w / 2. - 68., h - 35., 27., 27.],
                    "groupPrev",
                    name,
                    "chevron-left",
                );
            }
            if page + 1 < pages {
                self.button(
                    [w / 2. + 41., h - 35., 27., 27.],
                    "groupNext",
                    name,
                    "chevron-right",
                );
            }
        }
    }
    fn apps(&mut self, r: Rect, flow: &IconFlow) {
        let [left, top, _, h] = r;
        let scroll = self.scroll_limit(flow.height - h);
        self.clip(r);
        let n = flow.items_per_row;
        for card in &flow.groups {
            let [dx, dy, cw, gh] = card.rect;
            let (x, y) = (left + dx, top + dy - scroll);
            let (group, custom, list) = (card.name, card.custom, &card.entries);
            if y + gh > top && y < top + h {
                let rect = inset([x, y, cw, gh], 1.);
                self.card(rect);
                if !self.glass_pass {
                    self.hit(rect, "drop", group);
                    if self.u.drag.is_some()
                        && self.u.file_hover.is_none()
                        && contains(rect, self.u.mouse)
                    {
                        self.g.border(rect, 20., 0x99efff, 1.);
                    }
                    let (icon, tint) = group_icon(self.m.cfg, group);
                    let pin_x = x + cw - if custom { 183. } else { 149. };
                    let header = [x + 10., y + 12., pin_x - x - 16., 36.];
                    let hot = contains(header, self.u.mouse) && self.u.drag.is_none();
                    if hot {
                        self.g.fill(header, 11., self.g.fg, 0.13);
                        self.g.icon("pencil", pin_x - 30., y + 22., 16., self.g.fg);
                    }
                    self.hit(header, "editGroup", group);
                    self.g.icon(
                        icon,
                        x + 19.,
                        y + 20.,
                        20.,
                        if self.g.fg == WHITE { tint } else { DARK },
                    );
                    self.label(
                        [
                            x + 49.,
                            y + 11.,
                            pin_x - x - if hot { 82. } else { 56. },
                            38.,
                        ],
                        &format!("{}   {}", self.m.cfg.group_label(group), list.len()),
                        15,
                        1,
                    );
                    let on = self.m.cfg.pinned(group);
                    let pin = [pin_x, y + 14., 96., 32.];
                    self.g.fill(
                        pin,
                        16.,
                        if on { 0x7365dd } else { WHITE },
                        if on {
                            0.92
                        } else if contains(pin, self.u.mouse) {
                            0.2
                        } else {
                            0.09
                        },
                    );
                    let fg = if on { WHITE } else { self.g.fg };
                    self.g.icon(
                        if on { "check" } else { "monitor" },
                        pin_x + 11.,
                        y + 23.,
                        14.,
                        fg,
                    );
                    self.g.text(
                        [pin_x + 26., y + 14., 63., 32.],
                        if on { "已在桌面" } else { "放到桌面" },
                        12,
                        3,
                        fg,
                        1.,
                    );
                    self.hit(pin, "pinGroup", group);
                    self.button([x + cw - 48., y + 14., 32., 32.], "add", group, "plus");
                    if custom {
                        self.button(
                            [x + cw - 82., y + 14., 32., 32.],
                            "deleteGroup",
                            group,
                            "trash-2",
                        );
                    }
                    if list.is_empty() {
                        self.soft(
                            [x + 20., y + 60., cw - 40., 32.],
                            "拖放图标到这里，或点击加号添加",
                        );
                    }
                    for (i, e) in list.iter().enumerate() {
                        let width = (cw - 30.) / n as f32;
                        let xx = x + 15. + (i % n) as f32 * width;
                        let yy = y + 57. + (i / n) as f32 * IconFlow::ROW;
                        if yy + 43. < top || yy > top + h {
                            continue;
                        }
                        let a = [xx, yy, width - 4., 43.];
                        let opening = self.highlight_drop(a, e);
                        if !opening && contains(a, self.u.mouse) {
                            self.g.fill(a, 11., self.g.fg, 0.18);
                            self.g.border(a, 11., self.g.fg, 0.38);
                        }
                        if e.icon.is_empty() {
                            self.g.icon("app-window", xx + 6., yy + 10., 23., self.g.fg);
                        } else {
                            self.g
                                .app_icon(&e.id, &e.icon, [xx + 6., yy + 8., 27., 27.]);
                        }
                        let caption = [xx + 42., yy, width - 76., 43.];
                        if opening {
                            if width > 196. {
                                self.label([xx + 42., yy, width - 135., 43.], &e.title, 12, 0);
                                self.drop_badge([xx + width - 92., yy, 56., 43.]);
                            } else {
                                self.drop_badge(caption);
                            }
                        } else {
                            self.label(caption, &e.title, 12, 0);
                        }
                        self.entry_hit(a, "launch", e);
                        self.button(
                            [xx + width - 33., yy + 7., 28., 29.],
                            "assign",
                            &e.id,
                            "ellipsis",
                        );
                    }
                }
            }
        }
        if !self.glass_pass && flow.groups.is_empty() {
            self.label(r, "暂无匹配的项目，可手动添加", 14, 2);
        }
        self.unclip();
        self.scrollbar(r, false);
    }
    fn settings(&mut self, r: Rect) {
        let [x, top, w, h] = r;
        let m = self.m;
        let cfg = m.cfg;
        self.clip(r);
        let rows = [
            (
                "layers",
                "液态玻璃",
                if m.acrylic {
                    "Windows Acrylic、动态高光和边缘折射"
                } else {
                    "动态高光和边缘折射"
                },
                "glass",
                cfg.glass,
            ),
            (
                "palette",
                "玻璃跟随壁纸颜色",
                "自动调整玻璃色调和文字明暗",
                "follow",
                cfg.follow,
            ),
            (
                "swatch-book",
                "系统主题色跟随壁纸",
                "应用壁纸时同步 Windows 主题色、开始菜单和任务栏",
                "system_accent",
                cfg.system_accent,
            ),
            (
                "mouse-pointer-click",
                "图标右键菜单",
                if crate::shell_menu::compact(config::MenuStyle::Auto) {
                    "当前系统默认使用精简菜单"
                } else {
                    "当前系统默认使用经典菜单"
                },
                "menuStyle",
                false,
            ),
            (
                "sun",
                "桌面组件不透明度",
                "只影响桌面上的小组件",
                "opacity",
                false,
            ),
            (
                "power",
                "开机自启动",
                m.autostart.description(cfg.startup_level),
                "autostart",
                m.autostart.status.active.is_some(),
            ),
            (
                "copy",
                "剪贴板与截图",
                "更改工具快捷键、自动清理时间和录屏画质",
                "utilities",
                false,
            ),
            (
                "monitor-play",
                "Wallpaper Engine 扩展",
                if !cfg.extension {
                    "已关闭，使用 StarDesk 独立播放"
                } else if m.engine {
                    "已连接，可打开场景和网页项目"
                } else {
                    "打开场景或网页壁纸时自动尝试启动"
                },
                "extension",
                cfg.extension,
            ),
            (
                "volume-x",
                "本地壁纸静音",
                "管理窗口的预览始终静音",
                "muted",
                cfg.muted,
            ),
            (
                "eye-off",
                "隐藏桌面图标",
                match cfg.desktop_icons {
                    crate::config::IconMode::Auto => {
                        "桌面有分组时自动隐藏，隐藏或移除所有分组后恢复"
                    }
                    crate::config::IconMode::Hide => "运行期间隐藏 Windows 桌面图标",
                    crate::config::IconMode::Show => "保留 Windows 桌面图标和分组组件",
                },
                "desktopIcons",
                false,
            ),
            (
                "grid-2x2",
                "自动分类新图标",
                "定期检查个人和公共桌面",
                "auto_scan",
                cfg.auto_scan,
            ),
            (
                "lock",
                "锁定组件位置和大小",
                "禁止移动和调整大小，保留按钮和便签交互",
                "locked",
                cfg.locked,
            ),
            (
                "panel-top",
                "关闭时收起到托盘",
                "保留本地壁纸和桌面组件",
                "tray",
                cfg.tray,
            ),
            (
                "power",
                "退出时的壁纸引擎",
                "仅影响 StarDesk 自带引擎，收起到托盘时继续运行",
                "exitBehavior",
                false,
            ),
        ];
        // Keep the same geometry in the glass and control passes. The scroll
        // thumb sits outside r, so the margins below are independent of overflow.
        const ROW: f32 = 70.;
        const HEADING: f32 = 40.;
        const CARD_PAD: f32 = 8.;
        const SECTION_GAP: f32 = 28.;
        const TOP_PAD: f32 = 8.;
        const FOOTER_GAP: f32 = 24.;
        let margin = if w < 700. { 6. } else { 12. };
        let (x, w) = (x + margin, w - 2. * margin);
        let footer_wrap = if w < 660. && m.local { 48. } else { 0. };
        let appearance = rows.iter().position(|row| row.3 == "autostart").unwrap();
        let content_height = TOP_PAD
            + 2. * (HEADING + 2. * CARD_PAD)
            + rows.len() as f32 * ROW
            + SECTION_GAP
            + FOOTER_GAP
            + footer_wrap
            + 40.
            + 12.;
        let mut y = top + TOP_PAD - self.scroll_limit(content_height - h);
        for (i, (icon, title, desc, key, on)) in rows.into_iter().enumerate() {
            if i == 0 || i == appearance {
                if i == appearance {
                    y += CARD_PAD + SECTION_GAP;
                }
                if !self.glass_pass {
                    self.label(
                        [x + 5., y, w - 10., 27.],
                        if i == 0 { "外观" } else { "壁纸与桌面" },
                        16,
                        1,
                    );
                }
                y += HEADING;
                let count = if i == 0 {
                    appearance
                } else {
                    rows.len() - appearance
                };
                self.card(inset([x, y, w, count as f32 * ROW + 2. * CARD_PAD], 1.));
                y += CARD_PAD;
            } else if !self.glass_pass {
                self.g.fill([x + 68., y, w - 96., 1.], 0., self.g.fg, 0.1);
            }
            if self.glass_pass {
                y += ROW;
                continue;
            }
            let text_width = w
                - 68.
                - 16.
                - match key {
                    "autostart" => 266.,
                    "utilities" => 120.,
                    "desktopIcons" | "menuStyle" | "exitBehavior" => 250.,
                    "opacity" => 160.,
                    "system_accent" => 108.,
                    _ => 72.,
                };
            self.g.icon(icon, x + 26., y + 25., 20., self.g.fg);
            self.label([x + 68., y + 10., text_width, 24.], title, 14, 1);
            self.soft([x + 68., y + 35., text_width, 24.], desc);
            match key {
                "utilities" => self.pill(
                    [x + w - 115., y + 18., 90., 34.],
                    "studio",
                    "tab|7",
                    "管理工具",
                    false,
                ),
                "autostart" => {
                    use config::StartupLevel;
                    if m.autostart.failed && !m.autostart.busy() {
                        self.pill(
                            [x + w - 111., y + 18., 83., 34.],
                            key,
                            "check",
                            "重试",
                            false,
                        );
                    } else {
                        let selected = m.autostart.status.active.unwrap_or(cfg.startup_level);
                        let start = x + w - 266.;
                        self.g.fill([start, y + 16., 172., 38.], 19., DARK, 0.22);
                        for (offset, level, id, text) in [
                            (0., StartupLevel::Highest, "highest", "最高权限"),
                            (86., StartupLevel::Normal, "normal", "普通权限"),
                        ] {
                            let r = [start + offset, y + 16., 86., 38.];
                            let active = selected == level;
                            if active || (!m.autostart.busy() && contains(r, self.u.mouse)) {
                                self.g.fill(
                                    inset(r, 3.),
                                    16.,
                                    WHITE,
                                    if active { 0.23 } else { 0.1 },
                                );
                            }
                            self.label(r, text, 13, if active { 3 } else { 2 });
                            if !m.autostart.busy() {
                                self.hit(r, key, id);
                            }
                        }
                        self.toggle(x + w - 72., y + 23., on, key, "toggle");
                    }
                }
                "system_accent" => {
                    if let Some(color) = m.accent {
                        let r = [x + w - 108., y + 25., 20., 20.];
                        self.g.fill(r, 10., color, 1.);
                        self.g.border(r, 10., WHITE, 0.5);
                    }
                    self.toggle(x + w - 72., y + 23., on, "option", key);
                }
                "desktopIcons" | "menuStyle" | "exitBehavior" => {
                    use crate::config::{ExitBehavior, IconMode, MenuStyle};
                    let start = x + w - 250.;
                    self.g.fill([start, y + 16., 223., 38.], 19., DARK, 0.22);
                    let options = if key == "exitBehavior" {
                        [
                            (cfg.exit_behavior == ExitBehavior::Ask, "ask", "每次询问"),
                            (cfg.exit_behavior == ExitBehavior::Stop, "stop", "结束"),
                            (cfg.exit_behavior == ExitBehavior::Keep, "keep", "保留"),
                        ]
                    } else if key == "menuStyle" {
                        [
                            (cfg.menu_style == MenuStyle::Auto, "auto", "跟随系统"),
                            (cfg.menu_style == MenuStyle::Classic, "classic", "经典"),
                            (cfg.menu_style == MenuStyle::Compact, "compact", "精简"),
                        ]
                    } else {
                        [
                            (cfg.desktop_icons == IconMode::Auto, "auto", "跟随分组"),
                            (cfg.desktop_icons == IconMode::Hide, "hide", "隐藏"),
                            (cfg.desktop_icons == IconMode::Show, "show", "显示"),
                        ]
                    };
                    for (index, (on, id, text)) in options.into_iter().enumerate() {
                        let r = [
                            start + [0., 91., 157.][index],
                            y + 16.,
                            if index == 0 { 91. } else { 66. },
                            38.,
                        ];
                        if on || contains(r, self.u.mouse) {
                            self.g
                                .fill(inset(r, 3.), 16., WHITE, if on { 0.23 } else { 0.1 });
                        }
                        self.label(r, text, 13, if on { 3 } else { 2 });
                        self.hit(r, key, id);
                    }
                }
                "opacity" => {
                    self.button([x + w - 160., y + 18., 32., 32.], "opacity", "-5", "minus");
                    self.label(
                        [x + w - 126., y + 18., 64., 32.],
                        &format!("{}%", cfg.opacity),
                        14,
                        3,
                    );
                    self.button([x + w - 60., y + 18., 32., 32.], "opacity", "5", "plus");
                }

                _ => self.toggle(x + w - 72., y + 23., on, "option", key),
            }
            y += ROW;
        }
        if self.glass_pass {
            self.unclip();
            return;
        }
        y += CARD_PAD + FOOTER_GAP;
        self.g.icon("logo", x + 5., y + 4., 31., WHITE);
        self.soft(
            [
                x + 48.,
                y,
                if footer_wrap > 0. {
                    w - 56.
                } else if m.local {
                    w - 440.
                } else {
                    w - 310.
                },
                39.,
            ],
            concat!(
                "StarDesk ",
                env!("CARGO_PKG_VERSION"),
                "    ·    NingMeng123"
            ),
        );
        y += footer_wrap;
        let pos = if m.local { x + w - 378. } else { x + w - 246. };
        if m.fetching_defaults {
            self.label([pos, y, 130., 37.], "正在下载壁纸…", 13, 2);
        } else {
            self.pill(
                [pos, y, 130., 37.],
                "fetchDefaults",
                "",
                "补齐默认壁纸",
                false,
            );
        }
        if m.local {
            self.pill(
                [x + w - 237., y, 120., 37.],
                "reset",
                "",
                "恢复原桌面",
                false,
            );
        }
        self.pill([x + w - 105., y, 102., 37.], "quit", "", "退出程序", false);
        self.unclip();
        self.scrollbar(r, false);
    }
    fn dialog(&mut self, l: &Layout, key: &str, id: &str) {
        self.hits.clear();
        self.g.fill([0., 0., l.w, l.h], 0., 0x071023, 0.48);
        self.hit([0., 0., l.w, l.h], "dismiss", "");
        if self.studio_dialog(l, key, id) {
            return;
        }
        if key == "updates" {
            self.updates(l);
            return;
        }
        if key == "editCard" {
            self.board_editor(l);
            return;
        }
        if key == "pickGroups" {
            self.group_picker(l);
            return;
        }
        let groups = self.m.groups();
        let height = match key {
            "assign" => ((groups.len() + 1).div_ceil(3) as f32 * 47. + 147.).min(l.h - 44.),
            "newGroup" => 205.,
            _ => 247.,
        };
        let w = 475.;
        let x = (l.w - w) * 0.5;
        let y = (l.h - height) * 0.5;
        let r = [x, y, w, height];
        self.g.fill(r, 24., 0x24273e, 0.99);
        self.g.border(r, 24., WHITE, 0.27);
        let saved = self.g.fg;
        self.g.fg = WHITE;
        self.hit(r, "blank", "");
        self.label(
            [x + 24., y + 16., w - 70., 37.],
            match key {
                "import" => "导入壁纸",
                "add" => "手动添加",
                "assign" => "调整分组",
                "newGroup" => "新建分组",
                "exit" => "退出 StarDesk",
                _ => "选择文件",
            },
            18,
            1,
        );
        self.button([x + w - 52., y + 16., 32., 32.], "dismiss", "", "x");
        match key {
            "exit" => {
                self.label(
                    [x + 24., y + 63., w - 48., 25.],
                    if self.m.keeping {
                        "正在准备保留壁纸引擎…"
                    } else {
                        "要同时结束动态壁纸引擎吗？"
                    },
                    16,
                    1,
                );
                self.soft(
                    [x + 24., y + 91., w - 48., 24.],
                    if self.m.keeping {
                        "播放缓存写完后会自动退出，也可以取消或同时结束。"
                    } else {
                        "保留后，壁纸会继续运行。重新打开 StarDesk 即可管理。"
                    },
                );
                let remember = [x + 24., y + 126., w - 48., 39.];
                self.g.fill(remember, 12., WHITE, 0.06);
                self.label([x + 37., y + 126., 115., 39.], "记住我的选择", 14, 1);
                self.soft([x + 152., y + 126., 180., 39.], "可在设置中更改");
                self.toggle(x + w - 80., y + 134., id == "remember", "exitRemember", "");
                self.hit(remember, "exitRemember", "");
                self.pill([x + 24., y + 185., 86., 38.], "dismiss", "", "取消", false);
                self.pill(
                    [x + w - 278., y + 185., 120., 38.],
                    "exitChoice",
                    "keep",
                    if self.m.keeping {
                        "准备中…"
                    } else {
                        "保留引擎"
                    },
                    false,
                );
                self.pill(
                    [x + w - 144., y + 185., 120., 38.],
                    "exitChoice",
                    "stop",
                    "同时结束",
                    true,
                );
            }
            "newGroup" => {
                let field = [x + 23., y + 68., w - 46., 49.];
                self.g.fill(field, 13., WHITE, 0.11);
                self.label(inset(field, 12.), &self.u.new_group.clone(), 14, 0);
                self.hit(inset(field, 12.), "group", "");
                self.pill(
                    [x + w - 133., y + 143., 109., 37.],
                    "create",
                    "",
                    "创建",
                    true,
                );
            }
            "assign" => {
                let a = self.m.entries.iter().find(|a| a.id == id);
                if let Some(item) = a {
                    self.soft([x + 24., y + 50., w - 45., 27.], &item.title);
                    let area = [x + 16., y + 81., w - 32., height - 139.];
                    self.clip(area);
                    let rows = groups.len() + 1;
                    self.u.group_limit = (rows.div_ceil(3) as f32 * 47. - area[3]).max(0.);
                    self.u.group_scroll = self.u.group_scroll.min(self.u.group_limit);
                    for (idx, group) in std::iter::once("").chain(groups).enumerate() {
                        let xx = x + 21. + (idx % 3) as f32 * 145.;
                        let yy = y + 83. + (idx / 3) as f32 * 47. - self.u.group_scroll;
                        let title = if group.is_empty() {
                            format!("自动 · {}", self.m.cfg.group_label(&item.auto))
                        } else {
                            self.m.cfg.group_label(group).to_owned()
                        };
                        self.pill(
                            [xx, yy, 137., 37.],
                            "moveTo",
                            group,
                            &title,
                            self.m.cfg.assignments.get(id).map_or("", String::as_str) == group,
                        );
                    }
                    self.unclip();
                    self.scrollbar(area, true);
                    if item.added {
                        self.pill(
                            [x + 24., y + height - 51., 150., 34.],
                            "forget",
                            id,
                            "移除手动入口",
                            false,
                        );
                    }
                }
            }
            _ => {
                let wall = key == "import";
                self.pill(
                    [x + 22., y + 70., w - 44., 48.],
                    if wall { "pickWall" } else { "addFiles" },
                    id,
                    if wall {
                        "选择图片、视频、MPKG 或 project.json"
                    } else {
                        "选择应用、快捷方式或文件"
                    },
                    false,
                );
                self.pill(
                    [x + 22., y + 131., w - 44., 48.],
                    if wall { "pickProject" } else { "addFolder" },
                    id,
                    if wall {
                        "导入 Wallpaper Engine 项目文件夹"
                    } else {
                        "选择文件夹"
                    },
                    false,
                );
                self.soft(
                    [x + 24., y + 192., w - 45., 28.],
                    if wall {
                        "保存到程序目录的 Wallpapers 文件夹。MPKG 自动解包，原文件保留。"
                    } else {
                        "只添加入口，不移动或复制原文件。"
                    },
                );
            }
        }
        self.g.fg = saved;
    }
}
pub fn widget(
    g: &mut Gpu,
    s: &Screen,
    key: &str,
    u: &mut Ui,
    m: &Model,
    bg: &Background,
) -> Result<()> {
    let w = s.width;
    let h = s.height;
    let style = m.cfg.studio.style(key);
    let radius = (style.radius() as f32).min(h.min(w) * 0.5);
    let glass = m.cfg.glass && style.glass != Some(0);
    if glass {
        g.widget_glass(s, &bg.tex, m.cfg.follow, &style)?;
    }
    g.begin(s);
    if !glass {
        let tone = bg.tex.tone;
        g.fg = WHITE;
        g.fill([0., 0., w, h], 0., 0x212538, 1.);
        let tint = ((tone[0] * 255.) as u32) << 16
            | ((tone[1] * 255.) as u32) << 8
            | (tone[2] * 255.) as u32;
        g.fill(
            [0., 0., w, h],
            0.,
            tint,
            if m.cfg.follow { 0.29 } else { 0.08 },
        );
    }
    if let Some(tint) = style.tint {
        g.fill([0., 0., w, h], radius, tint, 0.56);
    }
    let default_fg = g.fg;
    g.font = style.font;
    g.fg = style.text.unwrap_or(default_fg);
    g.border(inset([0., 0., w, h], 0.7), radius, WHITE, 0.36);
    let main_mouse = u.mouse;
    u.mouse = u
        .widget_mouse
        .filter(|(h, _)| *h == s.hwnd)
        .map_or([-400.; 2], |(_, p)| p);
    let mut p = Painter {
        g,
        m,
        u,
        hwnd: s.hwnd,
        hits: vec![],
        active: true,
        clip: None,
        glass_pass: false,
    };
    let collapsed = m.cfg.collapsed.contains(key);
    let group = group_name(key);
    if let Some(name) = group {
        p.desktop_group(s.hwnd, name, w, h, collapsed);
    } else {
        let idx = WIDGETS.iter().position(|x| x.0 == key).unwrap_or(0);
        let (icon, title) = WIDGET_NAMES[idx];
        p.g.icon(icon, 18., 15., 17., p.g.fg);
        p.label([43., 9., w - 123., 27.], title, 13, 1);
        p.hit([0., 0., w - 78., 43.], "moveStart", "");
        p.button(
            [w - 43., 10., 28., 28.],
            if key == "custom" {
                "editCard"
            } else {
                "manage"
            },
            "",
            "settings",
        );
        if !collapsed {
            p.widget_body(key, [17., 43., w - 34., h - 55.], true);
        }
    }
    p.button(
        [w - if group.is_some() { 110. } else { 77. }, 10., 29., 28.],
        "collapse",
        key,
        if collapsed {
            "chevron-right"
        } else {
            "chevron-down"
        },
    );
    if p.u.studio.editing {
        p.g.border(
            inset([0., 0., w, h], 2.),
            m.cfg.studio.style(key).radius.unwrap_or(20) as f32,
            0xa9a0ff,
            1.,
        );
        for (x, y) in [
            (12., 12.),
            (w - 18., 12.),
            (12., h - 18.),
            (w - 18., h - 18.),
        ] {
            p.g.fill([x, y, 6., 6.], 3., WHITE, 0.98);
        }
    }
    if (!m.cfg.locked || p.u.studio.editing) && !collapsed {
        for i in 0..3 {
            for j in 0..(3 - i) {
                p.g.fill(
                    [w - 12. - j as f32 * 4., h - 12. - i as f32 * 4., 2., 2.],
                    1.,
                    p.g.fg,
                    0.6,
                );
            }
        }
    }
    p.u.hits.insert(s.hwnd.0 as usize, Rc::new(p.hits));
    p.u.mouse = main_mouse;
    p.g.font = 0;
    p.g.fg = default_fg;
    p.g.end()
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    fn entries() -> Vec<Entry> {
        let mut result = vec![];
        for (name, count) in [
            ("办公学习", 11),
            ("开发工具", 6),
            ("影音娱乐", 5),
            ("社交沟通", 4),
            ("文档", 3),
        ] {
            for i in 0..count {
                let title = format!("{name} {i}");
                result.push(Entry {
                    id: title.clone(),
                    title,
                    path: Default::default(),
                    group: name.into(),
                    auto: name.into(),
                    application: name != "文档",
                    accepts_files: false,
                    icon: String::new(),
                    added: false,
                });
            }
        }
        result
    }

    #[test]
    fn flows_into_short_column_and_rewraps_at_each_width() {
        let cfg = Config::default();
        let entries = entries();
        let flow = IconFlow::new(974., &cfg, &entries, 0, "");
        let cards = &flow.groups;
        assert_eq!(flow.items_per_row, 2);
        assert_eq!(cards[2].name, "影音娱乐");
        assert_eq!(cards[2].rect[0], cards[1].rect[0]);
        assert_eq!(cards[2].rect[1], cards[1].rect[3] + IconFlow::GAP);
        assert!(cards[2].rect[1] < cards[0].rect[3]);
        for (width, cols) in [(657., 1), (974., 2), (1440., 3), (1650., 4)] {
            let flow = IconFlow::new(width, &cfg, &entries, 0, "");
            assert_eq!(flow.groups.iter().filter(|g| g.rect[1] == 0.).count(), cols);
            let mut bottom = 0f32;
            for (i, g) in flow.groups.iter().enumerate() {
                let [x, y, w, h] = g.rect;
                assert!(x >= 0. && x + w <= width + 0.01);
                for prior in &flow.groups[..i] {
                    let [px, py, pw, ph] = prior.rect;
                    assert!(x + w <= px || px + pw <= x || py + ph + IconFlow::GAP <= y);
                }
                bottom = bottom.max(y + h);
            }
            assert_eq!(flow.height, bottom);
        }
    }

    #[test]
    fn filtered_groups_use_available_width_and_keep_empty_drop_targets() {
        let cfg = Config {
            groups: vec!["自定义".into()],
            ..Config::default()
        };
        let entries = entries();
        let all = IconFlow::new(974., &cfg, &entries, 0, "");
        assert!(all.groups[0].custom && all.groups[0].entries.is_empty());
        assert_eq!(IconFlow::new(974., &cfg, &entries, 1, "").groups.len(), 4);
        let files = IconFlow::new(974., &cfg, &entries, 2, "");
        assert_eq!(files.groups.len(), 1);
        assert_eq!(files.groups[0].rect, [0., 0., 974., 122.]);
        let search = IconFlow::new(974., &cfg, &entries, 0, "开发工具");
        assert_eq!(search.groups.len(), 1);
        assert_eq!(search.groups[0].entries.len(), 6);
        assert_eq!(IconFlow::new(974., &cfg, &entries, 0, "未匹配").height, 0.);
    }

    #[test]
    fn scroll_thumb_tracks_pointer_and_does_not_move_underlying_page() {
        let mut u = Ui::new();
        let mut hit = Hit {
            area: [100., 30., 14., 400.],
            name: "scrollbar",
            ..Default::default()
        };
        u.limit = 1200.;
        u.press_scrollbar(&hit, 300.);
        assert_eq!(u.goal, 360.);
        u.press_scrollbar(&hit, 60.);
        assert!(u.drag_scrollbar(210.));
        assert_eq!((u.scroll, u.goal), (600., 600.));
        u.drag_scrollbar(550.);
        assert_eq!(u.scroll, u.limit);
        u.release_scrollbar();
        assert!(!u.drag_scrollbar(20.));
        hit.id = "dialog".into();
        u.group_limit = 400.;
        u.modal = Some(("assign", String::new()));
        u.press_scrollbar(&hit, 60.);
        u.drag_scrollbar(260.);
        u.release_scrollbar();
        assert_eq!(u.group_scroll, 400.);
        u.wheel(-1.);
        assert_eq!(u.group_scroll, 296.);
        assert_eq!((u.scroll, u.goal), (1200., 1200.));
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn page_handoff_and_final_frame_are_explicit() {
        let mut u = Ui::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        u.query = "moon".into();
        u.selection = Some("moon".into());
        u.navigate(1, start);
        assert_eq!(u.target(), 1);
        assert_eq!(u.page, 0);
        assert_eq!(u.query, "moon");
        assert!(u.advance(start));
        assert_eq!(u.page, 1);
        assert!(u.query.is_empty());
        assert!(!u.advance(at(155)));
        assert!(u.animating());
        // A slow present may take longer than the remaining animation.
        assert!(!u.advance(at(350)));
        assert!(!u.animating());
    }

    #[test]
    fn rapid_navigation_continues_from_the_displayed_frame() {
        let mut u = Ui::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        u.indicator = 114.;
        u.navigate(1, start);
        u.advance(at(45));
        let before = u.transition.as_ref().unwrap().slide.indicator(164.);
        assert!(before > 114. && before < 164.);
        u.indicator = before;
        u.navigate(2, at(45));
        u.advance(at(45));
        assert_eq!(u.page, 2);
        assert_eq!(before, u.transition.as_ref().unwrap().slide.indicator(214.));
        u.navigate(0, at(55));
        u.advance(at(230));
        assert_eq!(u.page, 0);
        assert!(!u.animating());
        u.navigate(3, at(240));
        u.advance(at(330));
        assert_eq!(u.page, 3);
        assert!(u.animating());
        u.navigate(5, at(330));
        u.advance(at(600));
        assert_eq!(u.page, 5);
        assert!(!u.animating());
        u.motion = false;
        u.navigate(4, at(620));
        assert_eq!(u.page, 4);
        assert!(!u.animating());
    }

    #[test]
    fn shelf_reverses_without_a_jump_and_keeps_the_bottom_fixed() {
        let mut u = Ui::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let layout = |v| Shelf::new(246., 974., 802., 20., 84., v);
        let closed = layout(0.);
        let open = layout(1.);
        assert_eq!(closed.step, closed.area[3] + 10.);
        assert_eq!(open.rect[1], 206.);
        u.toggle_shelf(at(0));
        u.advance(at(110));
        let middle = layout(u.expansion);
        assert!((open.rect[1]..closed.rect[1]).contains(&middle.rect[1]));
        assert_eq!(middle.rect[1] + middle.rect[3], 782.);
        assert!((middle.step - (open.step + closed.step) * 0.5).abs() < 0.01);
        u.toggle_shelf(at(110));
        u.advance(at(110));
        assert_eq!(layout(u.expansion).rect, middle.rect);
        u.advance(at(350));
        assert_eq!(u.expansion, 0.);
        assert!(!u.animating());
    }

    #[test]
    fn filters_retarget_and_page_changes_reset_local_motion() {
        let mut u = Ui::new();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        u.jump(2);
        u.scroll = 120.;
        u.select_filter(2, start);
        u.advance(at(60));
        let before = u.filter_indicator;
        assert!(before > 0. && before < 2.);
        assert_eq!(u.scroll, 0.);
        u.select_filter(1, at(60));
        u.advance(at(60));
        assert_eq!(before, u.filter_indicator);
        u.advance(at(240));
        assert_eq!(u.filter_indicator, 1.);
        u.select_filter(1, at(241));
        assert!(!u.animating());
        u.jump(0);
        u.toggle_shelf(at(250));
        u.advance(at(350));
        u.navigate(3, at(350));
        u.advance(at(550));
        assert_eq!((u.filter_indicator, u.expansion), (0., 0.));
        assert!(!u.animating());
        u.motion = false;
        u.select_filter(2, at(600));
        u.toggle_shelf(at(600));
        assert_eq!((u.filter_indicator, u.expansion), (2., 1.));
        assert!(!u.animating());
    }
}
