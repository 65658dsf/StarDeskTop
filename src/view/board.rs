//! Native custom card editor. The editor and the two rendered cards use
//! the same grid and the same controls, with separate scrolling positions.
use super::{contains, group_icon, inset, status::*, Layout, Painter};
use crate::{
    apps,
    config::{group_key, group_name, Tile},
    dashboard::{self, Viewport, COLS},
    gpu::{Rect, DARK, WHITE},
    monitor::Network,
};
use windows::Win32::System::SystemInformation::GetLocalTime;

#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Editor,
    Desktop,
    Preview,
}

impl Painter<'_, '_> {
    fn tile_info(&self, key: &str) -> (&'static str, u32, String) {
        if let Some(name) = group_name(key) {
            let (icon, color) = group_icon(self.m.cfg, name);
            return (icon, color, self.m.cfg.group_label(name).to_owned());
        }
        if let Some(drive) = key.strip_prefix("disk:") {
            return ("hard-drive", BLUE, format!("{drive} 盘"));
        }
        let (icon, tint, name) = match key {
            "cpu" => ("cpu", CYAN, "CPU"),
            "ram" => ("memory-stick", LILAC, "内存"),
            "down" => ("arrow-down", CYAN, "下载速度"),
            "up" => ("arrow-up", LILAC, "上传速度"),
            "clock" => ("clock-3", 0xffce91, "时钟"),
            "calendar" => ("calendar-days", 0xffacc7, "日历"),
            "note" => ("sticky-note", 0xffdb88, "便签"),
            _ => ("box", BLUE, "组件不可用"),
        };
        (icon, tint, name.into())
    }

    pub(super) fn board_editor(&mut self, l: &Layout) {
        let w = (l.w - 44.).min(820.);
        let h = (l.h - 36.).min(632.);
        let (x, y) = ((l.w - w) / 2., (l.h - h) / 2.);
        let left_w = (w * 0.26).min(208.);
        let edge = x + left_w + 39.;
        let right = x + w - 24.;
        let bottom = y + h - 72.;
        let panel = [x, y, w, h];
        let saved = self.g.fg;
        self.g.fg = WHITE;
        self.g.fill(panel, 25., 0x22263f, 0.988);
        self.g.border(panel, 25., WHITE, 0.28);
        self.hit(panel, "blank", "");
        self.g
            .fill([x + 23., y + 17., 36., 36.], 12., 0x9389ff, 0.23);
        self.g
            .icon("grid-2x2-plus", x + 31., y + 25., 20., 0xcac5ff);
        self.label([x + 72., y + 15., 175., 39.], "编辑自定义卡片", 19, 1);
        self.button([right - 26., y + 18., 32., 32.], "dismiss", "", "x");
        for line in [y + 69., bottom] {
            self.g.fill([x + 21., line, w - 42., 1.], 0., WHITE, 0.11);
        }
        self.g.fill(
            [edge - 18., y + 85., 1., bottom - y - 100.],
            0.,
            WHITE,
            0.11,
        );
        let mut draft = std::mem::take(&mut self.u.board);
        self.label([x + 24., y + 78., left_w - 32., 32.], "组件库", 14, 1);
        self.label([edge, y + 78., 110., 32.], "布局预览", 14, 1);
        self.g.text(
            [edge + 92., y + 78., right - edge - 92., 32.],
            "拖动组件移动位置，拖右下角调整大小",
            12,
            RIGHT,
            WHITE,
            0.72,
        );

        let mut drives: Vec<String> = self
            .m
            .stats
            .disks
            .iter()
            .flatten()
            .map(|d| format!("disk:{}", d.letter))
            .collect();
        for tile in &draft.tiles {
            if tile.key.starts_with("disk:") && !drives.contains(&tile.key) {
                drives.push(tile.key.clone());
            }
        }
        let mut groups: Vec<_> = apps::available(self.m.cfg, self.m.entries)
            .into_iter()
            .map(group_key)
            .collect();
        for t in &draft.tiles {
            if group_name(&t.key).is_some() && !groups.contains(&t.key) {
                groups.push(t.key.clone());
            }
        }
        let library = [
            (
                "系统监控",
                ["cpu", "ram", "down", "up"].map(String::from).to_vec(),
            ),
            ("磁盘", drives),
            (
                "桌面组件",
                ["clock", "calendar", "note"].map(String::from).to_vec(),
            ),
            ("图标分组", groups),
        ];
        let top = y + 116.;
        let list = [x + 21., top, left_w - 33., bottom - top - 14.];
        let height = library
            .iter()
            .filter(|(_, items)| !items.is_empty())
            .map(|(_, items)| 30. + items.len() as f32 * 38.)
            .sum::<f32>();
        self.u.group_limit = (height - list[3]).max(0.);
        self.u.group_scroll = self.u.group_scroll.min(self.u.group_limit);
        self.clip(list);
        let mut yy = top - self.u.group_scroll;
        for (heading, keys) in library {
            if keys.is_empty() {
                continue;
            }
            self.g.text(
                [list[0] + 4., yy, list[2] - 8., 28.],
                heading,
                11,
                1,
                WHITE,
                0.62,
            );
            yy += 30.;
            for key in keys {
                let row = [list[0] + 1., yy, list[2] - 2., 34.];
                yy += 38.;
                if row[1] + 34. <= top || row[1] >= top + list[3] {
                    continue;
                }
                let (icon, tint, label) = self.tile_info(&key);
                let on = draft.tiles.iter().any(|t| t.key == key);
                let hot = contains(row, self.u.mouse);
                self.g.fill(
                    row,
                    10.,
                    if on { 0x9790ff } else { WHITE },
                    if hot {
                        0.23
                    } else if on {
                        0.13
                    } else {
                        0.045
                    },
                );
                self.g.icon(icon, row[0] + 10., row[1] + 9., 16., tint);
                self.label([row[0] + 35., row[1], row[2] - 66., 34.], &label, 12, 0);
                let control = if !on {
                    "plus"
                } else if hot {
                    "minus"
                } else {
                    "check"
                };
                self.g.icon(
                    control,
                    row[0] + row[2] - 25.,
                    row[1] + 9.,
                    16.,
                    if on { 0xc3bbff } else { WHITE },
                );
                self.hit(row, "toggleTile", &key);
            }
        }
        self.unclip();
        self.scrollbar(list, true);

        let canvas = [edge, top, right - edge, bottom - top - 14.];
        self.g.fill(canvas, 17., 0x0c1026, 0.45);
        self.g.border(canvas, 17., WHITE, 0.12);
        let area = inset(canvas, 12.);
        let visible = ((area[3] + 8.) / 49.).floor().max(1.) as usize;
        draft
            .viewport
            .fit(area, dashboard::rows(&draft.tiles) + 1, visible);
        if draft.reveal {
            if let Some(tile) = draft.selected.and_then(|i| draft.tiles.get(i)) {
                draft.viewport.first = draft
                    .viewport
                    .first
                    .min(tile.y)
                    .max((tile.y + tile.h).saturating_sub(visible));
            }
            draft.reveal = false;
        }
        draft.unit = self.draw_board(
            &draft.tiles,
            &draft.viewport,
            visible,
            Surface::Editor,
            draft.selected,
        );
        if draft.tiles.is_empty() {
            self.label(area, "从左侧选择组件，开始布局", 14, 2);
        }
        let (command, title) = if draft.tiles.is_empty() {
            ("monitorTemplate", "监控模板")
        } else {
            ("clearBoard", "清空画布")
        };
        self.pill(
            [x + 23., bottom + 17., 102., 38.],
            command,
            "",
            title,
            false,
        );
        if let Some(tile) = draft.selected.and_then(|i| draft.tiles.get(i)) {
            let (_, _, label) = self.tile_info(&tile.key);
            self.soft(
                [x + 146., bottom + 17., 150., 38.],
                &format!("{}    {} × {}", label, tile.w, tile.h),
            );
            self.pill(
                [x + 297., bottom + 18., 72., 36.],
                "toggleTile",
                &tile.key,
                "移除",
                false,
            );
        } else {
            self.soft(
                [x + 145., bottom + 17., w - 390., 38.],
                &if draft.tiles.is_empty() {
                    "可从左侧添加，也可从监控模板开始".into()
                } else {
                    format!("已添加 {} 个组件", draft.tiles.len())
                },
            );
        }
        self.pill(
            [right - 202., bottom + 17., 82., 38.],
            "dismiss",
            "",
            "取消",
            false,
        );
        if draft.tiles.is_empty() && self.m.cfg.custom_layout.is_empty() {
            self.g.text(
                [right - 108., bottom + 17., 108., 38.],
                "保存布局",
                13,
                3,
                WHITE,
                0.4,
            );
        } else {
            self.pill(
                [right - 108., bottom + 17., 108., 38.],
                "saveBoard",
                "",
                "保存布局",
                true,
            );
        }
        self.u.board = draft;
        self.g.fg = saved;
    }

    pub(super) fn custom_card(&mut self, area: Rect, desktop: bool) {
        let tiles = &self.m.cfg.custom_layout;
        if tiles.is_empty() {
            let [x, y, w, h] = area;
            let cx = x + w * 0.5;
            let cy = y + h * 0.5;
            let large = h >= 128. && w >= 200.;
            let fg = self.g.fg;
            if large {
                for (i, (icon, tint)) in [
                    ("clock-3", 0xffd18f),
                    ("activity", CYAN),
                    ("sticky-note", LILAC),
                ]
                .iter()
                .enumerate()
                {
                    let xx = cx + (i as f32 - 1.) * 43. - 18.;
                    self.g.fill([xx, cy - 61., 36., 36.], 11., fg, 0.095);
                    self.g.icon(
                        icon,
                        xx + 8.,
                        cy - 53.,
                        20.,
                        if fg == WHITE { *tint } else { DARK },
                    );
                }
            }
            self.g.text(
                [x, cy - if large { 21. } else { 36. }, w, 30.],
                if large {
                    "自由组合监控、时钟和分组"
                } else {
                    "选择要显示的组件"
                },
                12,
                2,
                fg,
                0.8,
            );
            self.pill(
                [cx - 57., cy + if large { 20. } else { 1. }, 114., 34.],
                "editCard",
                "",
                "＋ 添加组件",
                false,
            );
            return;
        }
        let total = dashboard::rows(tiles);
        let visible = (((area[3] + 4.) / 23.).floor() as usize).clamp(1, total.max(1));
        let (mut viewport, surface) = if desktop {
            (std::mem::take(&mut self.u.desktop_board), Surface::Desktop)
        } else {
            (std::mem::take(&mut self.u.preview_board), Surface::Preview)
        };
        viewport.fit(area, total, visible);
        self.draw_board(tiles, &viewport, visible, surface, None);
        if desktop {
            self.u.desktop_board = viewport;
        } else {
            self.u.preview_board = viewport;
        }
    }

    fn draw_board(
        &mut self,
        tiles: &[Tile],
        viewport: &Viewport,
        visible: usize,
        surface: Surface,
        selected: Option<usize>,
    ) -> [f32; 2] {
        let [x, y, w, h] = viewport.area;
        let edit = surface == Surface::Editor;
        let gap = if edit { 8. } else { 4. };
        let rail = if viewport.limit == 0 { 0. } else { 23. };
        let unit = [
            (w - rail + gap) / COLS as f32,
            ((h + gap) / visible as f32).min(if edit { 70. } else { 62. }),
        ];
        let fg = self.g.fg;
        if rail > 0. {
            let r = x + w - 20.;
            self.button([r, y, 20., 21.], "scrollBoard", "-1", "chevron-up");
            self.button(
                [r, y + h - 21., 20., 21.],
                "scrollBoard",
                "1",
                "chevron-down",
            );
            let track = h - 48.;
            let (thumb_y, thumb) = viewport.thumb();
            self.hit([r, y + 24., 20., track], "boardTrack", "");
            self.g.fill([r + 8., y + 24., 4., track], 2., fg, 0.14);
            self.g.fill([r + 8., thumb_y, 4., thumb], 2., fg, 0.66);
        }
        let prev = self.clip;
        let mut clip = [x, y, w - rail, h];
        if let Some([a, b, c, d]) = prev {
            clip[0] = x.max(a);
            clip[1] = y.max(b);
            clip[2] = (x + w - rail).min(a + c) - clip[0];
            clip[3] = (y + h).min(b + d) - clip[1];
        }
        if clip[2] <= 0. || clip[3] <= 0. {
            return unit;
        }
        self.clip(clip);
        if edit {
            for i in 1..COLS {
                self.g
                    .fill([x + unit[0] * i as f32 - gap / 2., y, 1., h], 0., fg, 0.055);
            }
            for i in 1..visible {
                self.g.fill(
                    [x, y + unit[1] * i as f32 - gap / 2., w - rail, 1.],
                    0.,
                    fg,
                    0.055,
                );
            }
        }
        for (i, tile) in tiles.iter().enumerate() {
            if tile.y + tile.h <= viewport.first || tile.y >= viewport.first + visible {
                continue;
            }
            let r = [
                x + tile.x as f32 * unit[0],
                y + (tile.y as f32 - viewport.first as f32) * unit[1],
                tile.w as f32 * unit[0] - gap,
                tile.h as f32 * unit[1] - gap,
            ];
            let chosen = selected == Some(i);
            let hot = edit && contains(r, self.u.mouse);
            let radius = (r[3] * 0.29).min(12.);
            self.g.fill(
                r,
                radius,
                if chosen { 0x9584ff } else { fg },
                if chosen {
                    0.25
                } else if hot {
                    0.14
                } else if edit {
                    0.076
                } else {
                    0.055
                },
            );
            let active = self.active;
            self.active &= !edit;
            self.g.clip(r);
            self.render_tile(r, &tile.key, surface);
            self.g.unclip();
            self.active = active;
            if edit {
                self.g.border(
                    inset(r, 0.8),
                    radius,
                    if chosen { 0xbdb5ff } else { fg },
                    if chosen {
                        1.
                    } else if hot {
                        0.6
                    } else {
                        0.14
                    },
                );
                let id = i.to_string();
                self.hit(r, "moveTile", &id);
                let (xx, yy) = (r[0] + r[2], r[1] + r[3]);
                for a in 0..3 {
                    for b in 0..(3 - a) {
                        self.g.fill(
                            [xx - 8. - a as f32 * 3., yy - 8. - b as f32 * 3., 2., 2.],
                            1.,
                            fg,
                            if chosen || hot { 1. } else { 0.54 },
                        );
                    }
                }
                self.hit([xx - 22., yy - 22., 22., 22.], "sizeTile", &id);
            }
        }
        self.unclip();
        self.clip = prev;
        unit
    }

    fn render_tile(&mut self, r: Rect, key: &str, surface: Surface) {
        let [x, y, w, h] = r;
        let desktop = surface == Surface::Desktop;
        let edit = surface == Surface::Editor;
        let (icon, mut tint, name) = self.tile_info(key);
        let fg = self.g.fg;
        match key {
            "calendar" => {
                self.widget_body(key, inset(r, if w >= 168. { 6. } else { 2. }), desktop);
                return;
            }
            "note" => {
                self.widget_body(key, r, desktop);
                return;
            }
            "clock" => {
                if w >= 156. && h >= 79. {
                    self.widget_body(key, r, desktop);
                } else {
                    let now = unsafe { GetLocalTime() };
                    let label = if w < 101. {
                        format!("{:02}:{:02}", now.wHour, now.wMinute)
                    } else {
                        format!("{:02}:{:02}:{:02}", now.wHour, now.wMinute, now.wSecond)
                    };
                    let size = (w * 0.18).min(h * 0.45).clamp(13., 27.) as u16;
                    self.label([x, y + 1., w, h - 18.], &label, size, 3);
                    self.g.text(
                        [x, y + h - 20., w, 18.],
                        &format!("{}月{}日", now.wMonth, now.wDay),
                        10,
                        2,
                        fg,
                        0.76,
                    );
                }
                return;
            }
            _ if group_name(key).is_some() => {
                self.tile_group(r, group_name(key).unwrap(), surface);
                return;
            }
            _ => {}
        }
        let pad = if edit {
            12.
        } else if w >= 100. && h >= 30. {
            8.
        } else {
            4.
        };
        let mut left = x + pad;
        let right = x + w - pad - if edit { 7. } else { 0. };
        let mut fraction = None;
        let mut details = String::new();
        let mut label = name;
        let value = match key {
            "cpu" | "ram" => {
                let pct = if key == "cpu" {
                    self.m.stats.cpu
                } else {
                    self.m.stats.ram
                };
                fraction = Some(pct.unwrap_or_default() as f32 / 100.);
                pct.map_or_else(|| "—".to_owned(), |n| format!("{n}%"))
            }
            "up" | "down" => {
                if w < 154. {
                    label.clear();
                }
                match self.m.stats.network {
                    Network::Rate { down, up } => {
                        let rate = speed(if key == "up" { up } else { down });
                        if w < 80. {
                            rate.replace(' ', "")
                                .replace("KB/s", "K/s")
                                .replace("MB/s", "M/s")
                                .replace("GB/s", "G/s")
                        } else {
                            rate
                        }
                    }
                    Network::Waiting => "—".into(),
                    Network::Offline => "离线".into(),
                    Network::Unavailable => "不可用".into(),
                }
            }
            _ => {
                let drive = key.strip_prefix("disk:").unwrap_or_default();
                if w < 80. {
                    label = format!("{drive}:");
                }
                let disk = self
                    .m
                    .stats
                    .disks
                    .iter()
                    .flatten()
                    .find(|d| drive.starts_with(d.letter));
                if let Some(disk) = disk {
                    let used = disk.used as f32 / disk.total as f32;
                    fraction = Some(used);
                    if used >= 0.95 {
                        tint = 0xff8b93;
                    } else if used >= 0.85 {
                        tint = 0xffc776;
                    }
                    if w >= 177. {
                        details = capacity(disk);
                    }
                    format!("{:.0}%", used * 100.)
                } else if self.m.stats.disks.is_none() {
                    "—".into()
                } else {
                    "离线".into()
                }
            }
        };
        let bar = if fraction.is_some() {
            if h >= 30. {
                4.
            } else {
                2.
            }
        } else {
            0.
        };
        let line = if bar > 0. {
            h - bar - if h >= 30. { 8. } else { 2. }
        } else {
            h
        };
        let top = if h >= 30. && bar > 0. { 1. } else { 0. };
        let fs = if w < 75. || h < 23. {
            10
        } else if w < 116. || h < 30. {
            11
        } else {
            13
        };
        let network = matches!(key, "up" | "down");
        if network || w >= 110. || (w < 69. && matches!(key, "cpu" | "ram")) {
            let sz = if w < 85. {
                12.
            } else if h < 24. {
                13.
            } else {
                16.
            };
            self.g.icon(
                icon,
                left,
                y + top + (line - sz) / 2.,
                sz,
                if fg == WHITE { tint } else { DARK },
            );
            left += sz + if w < 85. { 1. } else { 5. };
            if w < 69. {
                label.clear();
            }
        }
        let reserved = if network {
            76.
        } else if fs == 13 {
            45.
        } else {
            33.
        };
        self.label(
            [left, y + top, (right - left - reserved).max(18.), line],
            &label,
            fs,
            1,
        );
        if !details.is_empty() {
            self.g.text(
                [left + 33., y + top, right - left - reserved - 33., line],
                &details,
                fs - 1,
                RIGHT,
                fg,
                0.8,
            );
        }
        self.label([left, y + top, right - left, line], &value, fs, RIGHT | 1);
        if let Some(usage) = fraction {
            self.gauge(
                [
                    x + pad,
                    y + line + if h >= 30. { 2. } else { 0. },
                    right - x - pad,
                    bar,
                ],
                usage,
                tint,
            );
        }
    }

    fn tile_group(&mut self, [x, y, w, h]: Rect, name: &str, surface: Surface) {
        let (icon, tint) = group_icon(self.m.cfg, name);
        let entries: Vec<_> = self.m.entries.iter().filter(|e| e.group == name).collect();
        let cols = ((w - 8.) / 58.).floor().max(1.) as usize;
        let rows = ((h - 27.) / 48.).floor().max(1.) as usize;
        let cap = cols * rows;
        let pages = entries.len().div_ceil(cap).max(1);
        let key = format!("{}:{name}", surface as u8);
        let page = self
            .u
            .tile_pages
            .get(&key)
            .copied()
            .unwrap_or(0)
            .min(pages - 1);
        let room = if pages > 1 { 46. } else { 0. };
        let pad = if w - room > 86. {
            self.g.icon(
                icon,
                x + 7.,
                y + 6.,
                15.,
                if self.g.fg == WHITE { tint } else { DARK },
            );
            26.
        } else {
            5.
        };
        self.label(
            [x + pad, y + 1., w - pad - room, 24.],
            self.m.cfg.group_label(name),
            11,
            1,
        );
        if page > 0 {
            self.button(
                [x + w - 46., y + 2., 22., 22.],
                "tilePrev",
                &key,
                "chevron-left",
            );
        }
        if page + 1 < pages {
            self.button(
                [x + w - 24., y + 2., 22., 22.],
                "tileNext",
                &key,
                "chevron-right",
            );
        }
        if entries.is_empty() {
            self.soft([x + 8., y + 25., w - 16., h - 27.], "分组为空");
        }
        let cw = (w - 8.) / cols as f32;
        let ch = ((h - 28.) / rows as f32).min(57.);
        for (i, e) in entries.iter().skip(page * cap).take(cap).enumerate() {
            let xx = x + 4. + (i % cols) as f32 * cw;
            let yy = y + 25. + (i / cols) as f32 * ch;
            let item = [xx, yy, cw, ch];
            let opening = surface != Surface::Editor && self.highlight_drop(item, e);
            if !opening && surface != Surface::Editor && contains(item, self.u.mouse) {
                self.g.fill(item, 7., self.g.fg, 0.17);
            }
            let side = (ch - 18.).min(27.);
            let r = [xx + (cw - side) / 2., yy + 2., side, side];
            if e.icon.is_empty() {
                self.g.icon(icon, r[0], r[1], side, tint);
            } else {
                self.g.app_icon(&e.id, &e.icon, r);
            }
            let caption = [xx + 1., yy + side + 2., cw - 2., ch - side - 2.];
            if opening {
                self.drop_badge(caption);
            } else {
                self.label(caption, &e.title, 10, 2);
            }
            self.entry_hit(item, "tileLaunch", e);
        }
    }
}
