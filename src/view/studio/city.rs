use super::*;
use crate::studio::places::{description, has_children, PLACES};

const ACCENT: u32 = 0xbcb6ff;

impl Painter<'_, '_> {
    pub(super) fn city_picker(&mut self, [x, y, w, h]: Rect) {
        let left = x + 24.;
        let width = w - 48.;
        let bottom = y + h;
        self.soft(
            [x + 121., y + 18., w - 180., 34.],
            "自动定位使用 Windows 位置，仅发送附近城市或区县的坐标",
        );
        let field = [left, y + 60., width, 40.];
        self.g.fill(field, 12., WHITE, 0.085);
        self.g.border(field, 12., WHITE, 0.2);
        self.g.icon("search", left + 13., y + 71., 18., WHITE);
        let picker = &self.u.studio.city;
        let searching = !picker.query.is_empty();
        let text = if searching {
            &picker.query
        } else {
            "搜索国家、城市或区县，支持拼音和英文"
        };
        self.g.text(
            [left + 40., y + 60., width - 83., 40.],
            text,
            14,
            0,
            WHITE,
            if searching { 1. } else { 0.61 },
        );
        self.hit(field, "citySearch", "");
        if searching {
            self.button(
                [left + width - 36., y + 64., 32., 32.],
                "studio",
                "cityReset",
                "x",
            );
            let count = self.u.studio.city.items.len();
            self.label(
                [left + 2., y + 110., width, 36.],
                &format!("搜索结果  ·  {count}"),
                14,
                1,
            );
            self.pill(
                [left + width - 105., y + 113., 105., 30.],
                "studio",
                "cityReset",
                "按地区选择",
                false,
            );
        } else {
            self.city_steps(left, y + 111., width);
        }

        self.city_list([left, y + 157., width - 6., h - 259.], searching);
        self.city_footer(left, bottom, width);
    }

    fn city_list(&mut self, area: Rect, searching: bool) {
        let left = area[0];
        let cols = if searching { 1 } else { 3 };
        let pitch = 47.;
        let cell = (area[2] + 8.) / cols as f32;
        let picker = &mut self.u.studio.city;
        let len = picker.items.len();
        if let Some(pos) = picker.reveal.take() {
            let top = (pos / cols) as f32 * pitch;
            self.u.group_scroll = (top - (area[3] - pitch) * 0.5).max(0.);
        }
        let start = self.dialog_list(area, len.div_ceil(cols) as f32 * pitch - 7.);
        if len == 0 {
            self.g.text(
                area,
                "没有找到匹配地点，试试拼音、英文或附近城市",
                14,
                2,
                WHITE,
                0.72,
            );
        }
        let first = ((area[1] - start) / pitch) as usize * cols;
        for pos in first..len {
            let top = start + (pos / cols) as f32 * pitch;
            if top >= area[1] + area[3] {
                break;
            }
            let r = [
                left + (pos % cols) as f32 * cell,
                top,
                cell - 8.,
                pitch - 7.,
            ];
            let picker = &self.u.studio.city;
            let i = picker.items[pos];
            let whole_city = !searching && picker.path[..picker.level].last() == Some(&i);
            let selected = !searching
                && (picker.path.get(picker.level) == Some(&i)
                    || (whole_city && picker.selected() == Some(i)));
            let hover = contains(r, self.u.mouse);
            self.g.fill(
                r,
                10.,
                if selected { ACCENT } else { WHITE },
                if selected {
                    0.26
                } else if hover {
                    0.15
                } else {
                    0.058
                },
            );
            if selected {
                self.g.border(r, 10., ACCENT, 0.72);
            }
            let name = if searching {
                &description(i)
            } else if whole_city {
                "全市"
            } else {
                PLACES[i].name
            };
            self.label([r[0] + 13., top, r[2] - 42., r[3]], name, 14, 0);
            if selected || (!whole_city && has_children(i)) {
                self.g.icon(
                    if selected { "check" } else { "chevron-right" },
                    r[0] + r[2] - 27.,
                    top + 12.,
                    16.,
                    if selected { ACCENT } else { 0xaaaec3 },
                );
            }
            self.hit(r, "studio", &format!("cityPick|{i}"));
        }
        self.unclip();
        self.scrollbar(area, true);
    }

    fn city_footer(&mut self, left: f32, bottom: f32, width: f32) {
        self.g
            .fill([left, bottom - 89., width, 1.], 0., WHITE, 0.12);
        let picker = &self.u.studio.city;
        let searching = !picker.query.is_empty();
        let settings = &self.m.cfg.studio;
        let current = &settings.city;
        let position = &self.u.tools.position;
        let summary = if picker.clearing {
            "保存后将清除城市并停止查询天气".to_owned()
        } else if searching {
            "选择搜索结果后将切换为手动选择".to_owned()
        } else if picker.automatic {
            if let Some(error) = position.error {
                if let Some(last) = &position.nearby {
                    format!("{error} · 上次定位  {}", last.name)
                } else if current.is_empty() {
                    error.into()
                } else {
                    format!("{error} · 暂用  {current}")
                }
            } else if let Some(found) = &position.nearby {
                format!("自动定位    {}", description(found.index))
            } else if !self.m.cfg.widgets.iter().any(|k| k == "weather")
                || self.m.cfg.collapsed.contains("weather")
                || self.m.hidden
            {
                "启用并展开天气组件后自动定位，也可以直接选择城市".into()
            } else {
                "正在获取 Windows 位置，手动选城市可关闭自动定位…".into()
            }
        } else if let Some(i) = picker.selected() {
            format!("已选    {}", description(i))
        } else if picker.path.is_empty() && !current.is_empty() {
            format!("当前城市    {current}")
        } else {
            "选到城市即可保存，也可以继续选择区县".to_owned()
        };
        let save = picker.can_save(settings);
        let automatic = picker.automatic;
        let retry = automatic && !searching && position.error.is_some();
        let denied = position.denied();
        let clear = !current.is_empty() && !picker.clearing;
        self.g.text(
            [left + 2., bottom - 84., width, 27.],
            &summary,
            13,
            0,
            WHITE,
            0.86,
        );
        let by = bottom - 52.;
        let toggle_x = if clear { left + 113. } else { left };
        self.toggle(toggle_x, by + 5.5, automatic, "studio", "cityAuto");
        self.label([toggle_x + 53., by, 68., 35.], "自动定位", 13, 1);
        self.hit([toggle_x + 47., by, 75., 35.], "studio", "cityAuto");
        if retry {
            self.pill(
                [toggle_x + 127., by, 96., 35.],
                "studio",
                if denied { "cityPrivacy" } else { "cityRetry" },
                if denied {
                    "位置设置"
                } else {
                    "重新定位"
                },
                false,
            );
        }
        if clear {
            self.pill(
                [left, by, 94., 35.],
                "studio",
                "cityClear",
                "清除城市",
                false,
            );
        }
        self.pill(
            [left + width - 191., by, 88., 35.],
            "dismiss",
            "",
            "取消",
            false,
        );
        let button = [left + width - 89., by, 89., 35.];
        if save {
            self.pill(button, "studio", "citySave", "保存", true);
        } else {
            self.g.fill(button, 17.5, WHITE, 0.08);
            self.g.text(button, "保存", 13, 3, WHITE, 0.38);
        }
    }

    fn city_steps(&mut self, left: f32, y: f32, width: f32) {
        let picker = &self.u.studio.city;
        let path = picker.path.clone();
        let active = picker.level;
        let mut steps = vec!["国家或地区", "省份 / 直辖市", "城市", "区县（可选）"];
        if let Some(&country) = path.first() {
            if PLACES[country].name != "中国" {
                steps = if has_children(country + 1) {
                    vec!["国家或地区", "州 / 地区", "城市"]
                } else {
                    vec!["国家或地区", "城市"]
                };
            } else if path.get(1).is_some_and(|&i| PLACES[i].point.is_some()) {
                steps.remove(2);
            }
            if path.last().is_some_and(|&i| !has_children(i)) {
                steps.truncate(path.len());
            }
        }
        let pitch = (width + 20.) / steps.len() as f32;
        for (level, placeholder) in steps.iter().enumerate() {
            let x = left + level as f32 * pitch;
            let r = [x, y, pitch - 20., 35.];
            let enabled = level < path.len() || level == active;
            if level != 0 {
                self.g
                    .icon("chevron-right", x - 17., y + 10., 15., 0x999bb0);
            }
            if level == active {
                self.g.fill(r, 10., ACCENT, 0.19);
                self.g.border(r, 10., ACCENT, 0.54);
            } else if enabled && contains(r, self.u.mouse) {
                self.g.fill(r, 10., WHITE, 0.10);
            }
            let name = path.get(level).map_or(*placeholder, |&i| PLACES[i].name);
            self.g.text(
                [x + 5., y, r[2] - 10., 35.],
                name,
                13,
                3,
                if level == active { ACCENT } else { WHITE },
                if enabled { 1. } else { 0.43 },
            );
            if enabled {
                self.hit(r, "studio", &format!("cityLevel|{level}"));
            }
        }
    }
}
