use super::*;

struct Control {
    rect: Rect,
    action: Action,
    icon: &'static str,
    label: &'static str,
    active: bool,
}
pub(super) struct Bar {
    pub bounds: Rect,
    controls: Vec<Control>,
    color: u32,
    profile: Option<String>,
}

impl Bar {
    pub fn hit(&self, point: Point) -> Option<Action> {
        self.controls
            .iter()
            .find(|c| inside(c.rect, point))
            .map(|c| c.action)
    }
    pub fn paint(&self, g: &mut Gpu, mouse: Point) {
        let [x, y, w, h] = self.bounds;
        g.fill([x - 2., y + 3., w + 4., h + 2.], 17., 0x080d18, 0.28);
        g.fill(self.bounds, 15., BASE, 0.99);
        g.border(self.bounds, 15., WHITE, 0.23);
        for control in &self.controls {
            let r = control.rect;
            button(g, r, mouse, control.icon, control.label, control.active);
            if control.action == Action::Color {
                g.fill([r[0] + 8., r[1] + 8., 18., 18.], 9., self.color, 1.);
                g.border([r[0] + 8., r[1] + 8., 18., 18.], 9., WHITE, 0.55);
            }
        }
        if let Some(label) = &self.profile {
            g.text([x, y + h - 29., w, 22.], label, 12, 2, SUB, 1.);
        }
    }
}
impl Snip {
    pub(super) fn toolbar(&self) -> Bar {
        let [left, top, width, height] = self.work;
        let mut items = Vec::new();
        let mut push = |action, icon, label, active, w| {
            items.push(Control {
                rect: [0., 0., w, 34.],
                action,
                icon,
                label,
                active,
            });
        };
        push(Action::Mode(false), "scan", "截图", !self.video, 68.);
        push(Action::Mode(true), "video", "录屏", self.video, 68.);
        if self.selection.is_some() {
            push(Action::Reset, "", "重选", false, 49.);
        } else {
            push(Action::Full, "fullscreen", "全屏", false, 68.);
        }
        if self.video {
            for (gif, label) in [(false, "MP4"), (true, "GIF")] {
                push(Action::Format(gif), "", label, self.options.gif == gif, 49.);
            }
            for (level, name) in record::LEVELS {
                push(
                    Action::Level(level),
                    "",
                    name,
                    self.options.quality == level,
                    47.,
                );
            }
            if self.selection.is_some() {
                push(Action::Start, "play", "开始录制", true, 94.);
            }
        } else if self.selection.is_some() {
            for (tool, icon, label, w) in [
                (Tool::Pen, "pen-line", "画笔", 67.),
                (Tool::Marker, "pencil", "荧光笔", 80.),
                (Tool::Arrow, "arrow-up-right", "箭头", 66.),
                (Tool::Box, "square", "矩形", 66.),
                (Tool::Text, "", "文字", 48.),
            ] {
                push(Action::Tool(tool), icon, label, self.tool == tool, w);
            }
            push(Action::Color, "", "", false, 34.);
            push(Action::Undo, "undo-2", "", false, 34.);
            push(Action::Redo, "refresh-cw", "", false, 34.);
            push(Action::Save, "", "保存", false, 52.);
            push(Action::Copy, "copy", "复制", true, 68.);
        }
        push(Action::Cancel, "x", "", false, 34.);
        let mut x = 9.;
        let mut y = 8.;
        let mut w = 0_f32;
        for c in &mut items {
            if x + c.rect[2] + 9. > width - 16. {
                y += 39.;
                x = 9.;
            }
            c.rect[0] = x;
            c.rect[1] = y;
            x += c.rect[2] + 3.;
            w = w.max(x + 6.);
        }
        let profile = if self.video {
            let size = self.crop().map_or((3840, 2160), |r| {
                ((r.right - r.left) as u32, (r.bottom - r.top) as u32)
            });
            let label = record::Profile::new(size, self.options.quality, self.options.gif).label();
            Some(format!(
                "{}  {label}   ·   仅录画面",
                if self.selection.is_some() {
                    "输出"
                } else {
                    "最高"
                }
            ))
        } else {
            None
        };
        let h = y + 42. + if profile.is_some() { 23. } else { 0. };
        let (cx, cy) = if let Some([x, y, sw, sh]) = self.selection.map(|r| self.ui_coords(r)) {
            let cy = if y + sh + h + 20. <= top + height {
                y + sh + 11.
            } else if y - h - 40. >= top {
                y - h - 39.
            } else {
                top + height - h - 16.
            };
            ((x.max(left) + (x + sw).min(left + width)) / 2., cy)
        } else {
            (left + width / 2., top + 24.)
        };
        let x = (cx - w / 2.).clamp(left + 6., (left + width - w - 6.).max(left + 6.));
        let y = cy.clamp(top + 6., (top + height - h - 6.).max(top + 6.));
        for item in &mut items {
            item.rect[0] += x;
            item.rect[1] += y;
        }
        Bar {
            bounds: [x, y, w, h],
            controls: items,
            color: COLORS[self.color],
            profile,
        }
    }
}
