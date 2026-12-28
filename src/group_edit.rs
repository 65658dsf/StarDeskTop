//! Desktop group labels and glyphs are presentation preferences. The immutable
//! group key still drives launchers, automatic rules, sizes and pinned windows.
use super::*;
use gpu::{Rect, DARK, WHITE};

const ICONS: [(&str, u32); 24] = [
    ("folder", 0xffda96),
    ("briefcase-business", 0xa5cfff),
    ("code-xml", 0x93efdc),
    ("messages-square", 0x91efb8),
    ("gamepad-2", 0xd7b4ff),
    ("globe", 0x9cdafa),
    ("monitor-play", 0xf4b4dd),
    ("palette", 0xffbcae),
    ("wrench", 0xc4d4fb),
    ("app-window", 0xbebfff),
    ("file", 0xa7cdff),
    ("image", 0xffc999),
    ("film", 0xf2a6d3),
    ("music", 0xd6b2ff),
    ("package", 0xf6ca8b),
    ("file-code-2", 0x8de6ff),
    ("link-2", 0x93dbff),
    ("star", 0xffdc84),
    ("heart", 0xff9dc7),
    ("house", 0xffb9a6),
    ("cloud-upload", 0xa2e2ff),
    ("book-open", 0x95eed6),
    ("cpu", 0xbfcdff),
    ("sparkles", 0xe2c3ff),
];

fn default_icon(key: &str) -> usize {
    match key {
        "办公学习" => 1,
        "开发工具" => 2,
        "社交沟通" => 3,
        "游戏" => 4,
        "浏览器" => 5,
        "影音娱乐" => 6,
        "创意设计" => 7,
        "系统工具" => 8,
        "其他应用" => 9,
        "文档" | "其他文件" => 10,
        "图片" | "设计文件" => 11,
        "视频" => 12,
        "音频" => 13,
        "安装包" | "压缩包" => 14,
        "代码文件" => 15,
        "网页链接" => 16,
        _ => 0,
    }
}
fn choice(cfg: &Config, key: &str) -> usize {
    cfg.group_styles
        .get(key)
        .and_then(|s| ICONS.iter().position(|(icon, _)| *icon == s.icon))
        .unwrap_or_else(|| default_icon(key))
}
pub fn icon(cfg: &Config, key: &str) -> (&'static str, u32) {
    ICONS[choice(cfg, key)]
}

pub fn validate(cfg: &Config, current: Option<&str>, name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.chars().count() <= 16 && !name.chars().any(char::is_control),
        "请填写 1 到 16 个字符的分组名称"
    );
    ensure!(
        !apps::groups(cfg).any(|key| Some(key) != current
            && (key.eq_ignore_ascii_case(name) || cfg.group_label(key).eq_ignore_ascii_case(name))),
        "已存在同名分组"
    );
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Choose(usize),
    Save,
    Reset,
    Cancel,
}
const SAVE: Rect = [268., 291., 86., 35.];
const CANCEL: Rect = [184., 291., 76., 35.];
const RESET: Rect = [19., 291., 100., 35.];
const CLOSE: Rect = [326., 10., 30., 30.];
fn cell(i: usize) -> Rect {
    [
        20. + (i % 8) as f32 * 42.,
        132. + (i / 8) as f32 * 41.,
        36.,
        35.,
    ]
}
fn action(p: [f32; 2]) -> Option<Action> {
    for (r, a) in [
        (SAVE, Action::Save),
        (CANCEL, Action::Cancel),
        (RESET, Action::Reset),
        (CLOSE, Action::Cancel),
    ] {
        if view::contains(r, p) {
            return Some(a);
        }
    }
    (0..ICONS.len())
        .find(|&i| view::contains(cell(i), p))
        .map(Action::Choose)
}

pub struct GroupEditor {
    // Drop the native text child before its owner.
    pub input: native::Editor,
    pub screen: Screen,
    key: String,
    index: usize,
    mouse: [f32; 2],
    pressed: Option<Action>,
    error: String,
    dirty: bool,
}

impl GroupEditor {
    fn save(&self, cfg: &mut Config, data: &std::path::Path) -> Result<()> {
        let entered = self.input.text();
        let name = entered.trim();
        ensure!(apps::has_group(cfg, &self.key), "分组已移除");
        validate(cfg, Some(&self.key), name)?;
        let mut next = cfg.clone();
        if name == self.key && self.index == default_icon(&self.key) {
            next.group_styles.remove(&self.key);
        } else {
            next.group_styles.insert(
                self.key.clone(),
                config::GroupStyle {
                    name: name.into(),
                    icon: ICONS[self.index].0.into(),
                },
            );
        }
        next.save(data)?;
        *cfg = next;
        Ok(())
    }
    pub fn render(&mut self, gpu: &mut Gpu, cfg: &Config, bg: &Background) -> Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let hover = action(self.mouse);
        let done = self.screen.frame(gpu, false, |g, s| {
            if cfg.glass {
                g.widget_glass(s, &bg.tex, cfg.follow, &Default::default())?;
            }
            g.begin(s);
            let body = [0., 0., s.width, s.height];
            g.fill(body, 0., 0x191c33, if cfg.glass { 0.66 } else { 1. });
            g.border([0.7, 0.7, s.width - 1.4, s.height - 1.4], 20., WHITE, 0.38);
            g.text([23., 9., 250., 34.], "编辑分组", 17, 1, WHITE, 1.);
            if hover == Some(Action::Cancel) && view::contains(CLOSE, self.mouse) {
                g.fill(CLOSE, 15., WHITE, 0.15);
            }
            g.icon("x", 334., 17., 16., WHITE);
            g.fill([20., 51., 334., 43.], 12., 0x313448, 1.);
            g.border([20., 51., 334., 43.], 12., 0xc9c2ff, 0.65);
            let (glyph, tint) = ICONS[self.index];
            g.icon(glyph, 33., 62., 21., tint);
            // The editable field itself is a real Win32 EDIT child with IME support.
            g.text([23., 99., 280., 30.], "分组图标", 13, 1, WHITE, 0.86);
            for (i, (glyph, color)) in ICONS.iter().enumerate() {
                let r = cell(i);
                let hot = hover == Some(Action::Choose(i));
                let chosen = i == self.index;
                g.fill(
                    r,
                    10.,
                    if chosen { 0x756cda } else { WHITE },
                    if chosen {
                        0.95
                    } else if hot {
                        0.21
                    } else {
                        0.06
                    },
                );
                if hot || chosen {
                    g.border(r, 10., WHITE, if chosen { 0.88 } else { 0.36 });
                }
                g.icon(
                    glyph,
                    r[0] + 8.,
                    r[1] + 7.,
                    20.,
                    if chosen { WHITE } else { *color },
                );
            }
            if self.error.is_empty() {
                g.text(
                    [22., 254., 330., 28.],
                    "仅更改显示名称和图标，自动分类规则保留",
                    11,
                    0,
                    WHITE,
                    0.72,
                );
            } else {
                g.text([22., 254., 330., 28.], &self.error, 12, 1, 0xffabb9, 1.);
            }
            for (r, a, label) in [
                (RESET, Action::Reset, "恢复默认"),
                (CANCEL, Action::Cancel, "取消"),
                (SAVE, Action::Save, "保存"),
            ] {
                let primary = a == Action::Save;
                let hot = hover == Some(a) && view::contains(r, self.mouse);
                g.fill(
                    r,
                    17.,
                    if primary && hot { 0xdedbff } else { WHITE },
                    if primary {
                        1.
                    } else if hot {
                        0.21
                    } else {
                        0.09
                    },
                );
                g.text(r, label, 13, 3, if primary { DARK } else { WHITE }, 1.);
            }
            g.end()
        })?;
        self.dirty = !done;
        Ok(())
    }
}

impl Desk {
    pub fn open_group_editor(&mut self, h: HWND, hit: &Hit) -> Result<()> {
        ensure!(self.valid_group(&hit.id), "分组已移除");
        self.group_editor = None;
        let rect = native::bounds(h)?;
        let scale = unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.;
        let at = POINT {
            x: rect.left + (hit.area[0] * scale) as i32,
            y: rect.top + ((hit.area[1] + hit.area[3] + 5.) * scale) as i32,
        };
        let hwnd = native::group_popup(at, (374, 344), false)?;
        let screen = Screen::new(&self.gpu, hwnd).inspect_err(|_| unsafe {
            let _ = DestroyWindow(hwnd);
        })?;
        let input = native::Editor::new(
            hwnd,
            "group",
            [66., 61., 277., 24.],
            self.cfg.group_label(&hit.id),
        )?;
        let mut editor = GroupEditor {
            screen,
            input,
            key: hit.id.clone(),
            index: choice(&self.cfg, &hit.id),
            mouse: [-100.; 2],
            pressed: None,
            error: String::new(),
            dirty: true,
        };
        let bg = self
            .live
            .as_ref()
            .or(self.preview.as_ref())
            .unwrap_or(&self.fallback);
        editor.render(&mut self.gpu, &self.cfg, bg)?;
        native::show(hwnd);
        editor.screen.wake();
        editor.dirty = true;
        if !cfg!(test) {
            unsafe {
                let _ = SetFocus(Some(editor.input.hwnd));
            }
        }
        self.group_editor = Some(editor);
        Ok(())
    }

    pub fn group_editor_event(&mut self, name: &str, point: [f32; 2]) -> Result<()> {
        let Some(e) = self.group_editor.as_mut() else {
            return Ok(());
        };
        e.dirty = true;
        let selected = match name {
            "close" | "dismissEditor" => Some(Action::Cancel),
            "saveEditor" => Some(Action::Save),
            "pointer" => {
                e.mouse = point;
                None
            }
            "leave" => {
                e.mouse = [-100.; 2];
                None
            }
            "edited" => {
                e.error.clear();
                None
            }
            "down" | "double" => {
                e.pressed = action(point);
                None
            }
            "up" => e.pressed.take().filter(|a| Some(*a) == action(point)),
            "cancelDrag" => {
                e.pressed = None;
                None
            }
            _ => None,
        };
        match selected {
            Some(Action::Choose(i)) => e.index = i,
            Some(Action::Reset) => {
                e.index = default_icon(&e.key);
                unsafe {
                    SetWindowTextW(e.input.hwnd, &HSTRING::from(&e.key))?;
                }
                e.error.clear();
            }
            Some(Action::Save) => {
                if let Err(err) = e.save(&mut self.cfg, &self.data) {
                    e.error = err.to_string();
                    return Ok(());
                }
                self.group_editor = None;
                self.dirty = true;
                self.widget_dirty = true;
            }
            Some(Action::Cancel) => self.group_editor = None,
            None => {}
        }
        Ok(())
    }
}
