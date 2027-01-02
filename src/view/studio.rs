//! Side panel for desktop presets, playback, monitors and tools.
use super::*;
mod city;
use crate::{
    config::{Battery, DisplayMode, Rotation},
    shortcuts,
    studio::{theme_targets, time_text, TABS},
};

enum Content {
    Line,
    Templates,
    Profile(usize),
}
struct Row {
    content: Content,
    icon: &'static str,
    title: String,
    hint: String,
    buttons: Vec<(String, String, bool)>,
}
impl Row {
    fn new(icon: &'static str, title: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            content: Content::Line,
            icon,
            title: title.into(),
            hint: hint.into(),
            buttons: Vec::new(),
        }
    }
    fn height(&self) -> f32 {
        match self.content {
            Content::Templates => 179.,
            Content::Profile(_) => 111.,
            Content::Line => 73.,
        }
    }
    fn button(mut self, cmd: impl Into<String>, name: impl Into<String>, primary: bool) -> Self {
        self.buttons.push((cmd.into(), name.into(), primary));
        self
    }
    fn toggle(self, cmd: &str, on: bool) -> Self {
        self.button(cmd, if on { "已开启" } else { "已关闭" }, on)
    }
}

impl Painter<'_, '_> {
    fn studio_rows(&self) -> Vec<Row> {
        let cfg = self.m.cfg;
        let s = &cfg.studio;
        let pane = &self.u.studio;
        let mut rows = Vec::new();
        let wall_title = |id: Option<&str>| {
            id.map(|id| {
                self.m
                    .walls
                    .iter()
                    .find(|w| w.id == id)
                    .map_or("文件不可用", |w| w.title.as_str())
            })
            .unwrap_or("尚未选择")
        };
        match pane.tab {
            0 => {
                rows.push(
                    Row::new(
                        "panels-top-left",
                        "我的桌面",
                        format!(
                            "{} 个组件与分组  ·  {}",
                            cfg.widgets.len(),
                            wall_title(cfg.current.as_deref())
                        ),
                    )
                    .button(
                        "edit",
                        if pane.editing {
                            "完成编辑"
                        } else {
                            "编辑布局"
                        },
                        pane.editing,
                    )
                    .button("save", "保存新方案", true),
                );
                let mut templates =
                    Row::new("sparkles", "添加模板", "添加后可切换、调整和覆盖保存")
                        .button("template|work", "工作", false)
                        .button("template|game", "游戏", false)
                        .button("template|night", "夜间", false);
                if s.profiles.is_empty() {
                    templates.content = Content::Templates;
                } else {
                    templates.buttons.retain(|(_, label, _)| {
                        !s.profiles
                            .iter()
                            .any(|p| p.name.strip_suffix("模式") == Some(label.as_str()))
                    });
                }
                if !templates.buttons.is_empty() {
                    rows.push(templates);
                }
                rows.push(
                    Row::new(
                        "clock-3",
                        "自动切换",
                        "运行指定程序时优先切换，其他时间按每日计划执行",
                    )
                    .toggle("auto", s.automation),
                );
                for (i, p) in s.profiles.iter().enumerate() {
                    let mut row = Row::new(
                        "layers",
                        &p.name,
                        format!(
                            "{} 个组件与分组  ·  {}",
                            p.desktop.layout.widgets.len(),
                            p.desktop
                                .wallpaper
                                .as_deref()
                                .map_or("系统桌面", |id| wall_title(Some(id)))
                        ),
                    );
                    row.content = Content::Profile(i);
                    rows.push(row);
                }
                let names = theme_targets(cfg);
                for (i, l) in s.history.iter().enumerate() {
                    let summary = l
                        .widgets
                        .iter()
                        .map(|key| {
                            names
                                .iter()
                                .find(|k| k.0 == key)
                                .map_or_else(|| group_name(key).unwrap_or(key), |k| &k.1)
                        })
                        .collect::<Vec<_>>()
                        .join("、");
                    rows.push(
                        Row::new(
                            "undo-2",
                            format!("历史布局 {}  ·  {} 个组件与分组", i + 1, l.widgets.len()),
                            if summary.is_empty() {
                                "空桌面".into()
                            } else {
                                summary
                            },
                        )
                        .button(
                            format!("undo|{i}"),
                            if i == 0 {
                                "撤销上次调整"
                            } else {
                                "恢复布局"
                            },
                            false,
                        ),
                    );
                }
            }
            1 => {
                let p = &s.playlist;
                let power = s.power;
                let rate = |v| {
                    if v == 0 {
                        "跟随源帧率".into()
                    } else {
                        format!("{v} FPS")
                    }
                };
                let status = if self.m.paused {
                    "已手动暂停"
                } else {
                    self.m.auto_pause.unwrap_or("当前桌面")
                };
                rows.push(
                    Row::new("monitor-play", status, wall_title(cfg.current.as_deref()))
                        .button("prev", "上一张", false)
                        .button("next", "下一张", false)
                        .button("random", "随机", false)
                        .button(
                            "pause",
                            if self.m.paused { "继续" } else { "暂停" },
                            self.m.paused,
                        ),
                );
                rows.push(
                    Row::new("list-restart", "壁纸轮播", "使用本地图片、GIF 和视频")
                        .button("rotation|off", "关闭", p.mode == Rotation::Off)
                        .button("rotation|seq", "顺序", p.mode == Rotation::Sequence)
                        .button("rotation|rand", "随机", p.mode == Rotation::Random)
                        .button("rotation|day", "昼夜", p.mode == Rotation::DayNight),
                );
                rows.push(
                    Row::new("clock", "切换间隔", "顺序和随机模式按间隔切换").button(
                        "minutes",
                        format!("{} 分钟", p.minutes),
                        false,
                    ),
                );
                for (icon, title, cmd, time, id) in [
                    ("sun", "白天", "sunrise", p.sunrise, &p.day),
                    ("moon", "夜间", "sunset", p.sunset, &p.night),
                ] {
                    let picker = if title == "白天" {
                        "pick|day"
                    } else {
                        "pick|night"
                    };
                    rows.push(
                        Row::new(icon, format!("{title}开始"), wall_title(id.as_deref()))
                            .button(cmd, time_text(time), false)
                            .button(picker, "选择壁纸", false),
                    );
                }
                rows.push(
                    Row::new(
                        "fullscreen",
                        "全屏应用时暂停",
                        "退出全屏后自动恢复，保留手动暂停状态",
                    )
                    .toggle("power|fullscreen", power.fullscreen),
                );
                rows.push(
                    Row::new("lock", "锁屏时暂停", "解锁后自动恢复本地壁纸")
                        .toggle("power|lock", power.lock),
                );
                rows.push(
                    Row::new("power", "电池供电时", "接回电源后恢复原有帧率").button(
                        "power|battery",
                        match power.battery {
                            Battery::Normal => "正常播放",
                            Battery::Slow => "限制至 15 FPS",
                            Battery::Pause => "自动暂停",
                        },
                        power.battery != Battery::Normal,
                    ),
                );
                rows.push(
                    Row::new(
                        "monitor",
                        "桌面帧率上限",
                        "降低上限可以减少动态壁纸的绘制次数",
                    )
                    .button("power|fps", rate(power.fps), false),
                );
                rows.push(
                    Row::new("video", "预览帧率上限", "单独设置管理窗口的预览帧率").button(
                        "power|preview",
                        rate(power.preview_fps),
                        false,
                    ),
                );
                rows.push(
                    Row::new("mouse", "悬停预览", "在视频缩略图上停留片刻，静音预览 4 秒")
                        .toggle("hover", s.hover),
                );
                rows.push(
                    Row::new(
                        "list",
                        format!("播放列表  ·  {} 张", p.items.len()),
                        "留空时优先使用收藏，没有收藏时使用本地库",
                    )
                    .button("pick|playlist", "编辑列表", true),
                );
                if !p.items.is_empty() {
                    let names: HashMap<_, _> =
                        self.m.walls.iter().map(|w| (&w.id, &w.title)).collect();
                    for (i, id) in p.items.iter().enumerate() {
                        let mut row = Row::new(
                            "image",
                            names.get(id).map_or("文件不可用", |t| t.as_str()),
                            format!("第 {} 张", i + 1),
                        );
                        if i > 0 {
                            row = row.button(format!("moveUp|{i}"), "上移", false);
                        }
                        rows.push(row.button(format!("removeItem|{i}"), "移出", false));
                    }
                }
            }
            2 => {
                let screens = &s.screens;
                rows.push(
                    Row::new(
                        "monitor",
                        format!("已连接 {} 台显示器", self.m.displays.len()),
                        "选择模式后应用本地壁纸，连接或拔出屏幕时自动更新",
                    )
                    .button("refreshScreens", "重新检测", false),
                );
                for (id, mode, label, info) in [
                    (
                        "primary",
                        DisplayMode::Primary,
                        "仅主屏",
                        "其他显示器保持系统桌面",
                    ),
                    (
                        "mirror",
                        DisplayMode::Mirror,
                        "同步播放",
                        "所有屏幕共用同一帧，各自等比铺满",
                    ),
                    (
                        "span",
                        DisplayMode::Span,
                        "跨屏铺满",
                        "按系统中的屏幕位置拼成一张大画面",
                    ),
                    (
                        "separate",
                        DisplayMode::Separate,
                        "独立设置",
                        "先为主屏选择壁纸，再单独设置其他屏幕",
                    ),
                ] {
                    let active = screens.mode == mode;
                    rows.push(
                        Row::new(
                            if active { "monitor-check" } else { "monitor" },
                            label,
                            info,
                        )
                        .button(
                            format!("display|{id}"),
                            if active { "使用中" } else { "启用" },
                            active,
                        ),
                    );
                }
                for d in self.m.displays {
                    let separate = screens.mode == DisplayMode::Separate;
                    let id = if d.primary
                        || matches!(screens.mode, DisplayMode::Mirror | DisplayMode::Span)
                    {
                        cfg.current.as_ref()
                    } else if separate {
                        screens.assignments.get(&d.id)
                    } else {
                        None
                    };
                    let name = if id.is_some() {
                        wall_title(id.map(String::as_str))
                    } else {
                        "系统桌面"
                    };
                    let mut row = Row::new(
                        "laptop",
                        format!(
                            "{}  ·  {} × {}{}",
                            if d.label.is_empty() {
                                "显示器"
                            } else {
                                &d.label
                            },
                            d.bounds.right - d.bounds.left,
                            d.bounds.bottom - d.bounds.top,
                            if d.primary { "  ·  主屏" } else { "" }
                        ),
                        name,
                    );
                    if separate {
                        row = row.button(format!("pick|{}", d.id), "选择壁纸", false);
                    }
                    rows.push(row);
                }
            }
            3 => {
                let key = &pane.style_key;
                let label = theme_targets(cfg)
                    .into_iter()
                    .find(|k| k.0 == key)
                    .map_or_else(|| "请选择组件".into(), |k| k.1);
                let t = s.style(key);
                rows.push(
                    Row::new(
                        "palette",
                        label,
                        if cfg.widgets.contains(key) {
                            "调整会实时应用到桌面"
                        } else {
                            "组件未开启，启用后即可看到效果"
                        },
                    )
                    .button("styleTarget|prev", "上一个", false)
                    .button("styleTarget|next", "下一个", false),
                );
                for (id, title, icon, hint) in [
                    (
                        "opacity",
                        "透明度",
                        "layers",
                        format!("不透明度 {}%", t.opacity.unwrap_or(cfg.opacity)),
                    ),
                    (
                        "radius",
                        "圆角",
                        "square",
                        format!("{} 像素", t.radius.unwrap_or(20)),
                    ),
                    (
                        "glass",
                        "玻璃强度",
                        "swatch-book",
                        if cfg.glass {
                            format!("{}%", t.glass.unwrap_or(100))
                        } else {
                            "请先在设置中开启玻璃效果".into()
                        },
                    ),
                ] {
                    rows.push(
                        Row::new(icon, title, hint)
                            .button(format!("style|{id}-"), "减少", false)
                            .button(format!("style|{id}+"), "增加", false),
                    );
                }
                rows.push(Row::new("pen-line", "字体", "点击切换到下一种字体").button(
                    "style|font",
                    ["微软雅黑", "Segoe UI", "楷体", "宋体"][t.font.min(3) as usize],
                    false,
                ));
                for (id, title, value) in
                    [("tint", "卡片底色", t.tint), ("text", "文字颜色", t.text)]
                {
                    rows.push(
                        Row::new(
                            "palette",
                            title,
                            value.map_or_else(|| "跟随主题".into(), |v| format!("#{v:06X}")),
                        )
                        .button(format!("style|{id}"), "修改颜色", false),
                    );
                }
                rows.push(
                    Row::new(
                        "rotate-ccw",
                        "恢复默认外观",
                        "仅重置当前组件，其他组件不受影响",
                    )
                    .button("style|reset", "恢复默认", false),
                );
            }
            4 => {
                rows.push(
                    Row::new(
                        "keyboard",
                        "全局快捷键",
                        pane.key_status
                            .as_deref()
                            .unwrap_or("在管理窗口最小化到托盘时也可使用"),
                    )
                    .toggle("keys", s.hotkeys),
                );
                rows.push(
                    Row::new("copy", "剪贴板与截图", "工具快捷键由各自的接管开关控制").button(
                        "tab|7",
                        "管理工具",
                        false,
                    ),
                );
                for (i, (cmd, title, _)) in shortcuts::ACTIONS.iter().enumerate() {
                    let icon = match *cmd {
                        "prev" => "arrow-left",
                        "next" => "arrow-right",
                        "random" => "sparkles",
                        "pause" => "pause",
                        "hide" => "eye-off",
                        "clipboard" => "copy",
                        "snip" => "scan",
                        "record" => "video",
                        _ => "panels-top-left",
                    };
                    rows.push(
                        Row::new(icon, *title, shortcuts::binding(s, i).replace('+', " + "))
                            .button(format!("key|{i}"), "更改按键", false),
                    );
                }
                rows.push(
                    Row::new(
                        "rotate-ccw",
                        "恢复所有快捷键",
                        "恢复桌面、剪贴板、截图和录屏的默认按键",
                    )
                    .button("keyReset", "全部重置", false),
                );
            }
            5 => {
                rows.push(
                    Row::new(
                        "layout-dashboard",
                        "管理组件",
                        "在组件库开启、预览或移除组件",
                    )
                    .button("start|layout", "进入组件库", true),
                );
                rows.push(
                    Row::new(
                        "sun",
                        "天气城市",
                        if !s.manual_weather {
                            self.u.tools.position.nearby.as_ref().map_or_else(
                                || "自动定位 · 使用 Windows 位置".to_owned(),
                                |p| format!("自动定位 · {}", p.name),
                            )
                        } else if s.city.is_empty() {
                            "仅启用并设置城市后联网查询".to_owned()
                        } else {
                            s.city.clone()
                        },
                    )
                    .button("city", "设置城市", false),
                );
                let done = s.tasks.iter().filter(|t| t.done).count();
                rows.push(
                    Row::new(
                        "list",
                        "待办事项",
                        format!("已完成 {done} / {} 项，所有桌面方案共用", s.tasks.len()),
                    )
                    .button("task", "添加待办", false),
                );
                for (key, label, n) in [
                    ("countdown", "倒计时", s.countdown.unwrap_or(10)),
                    ("focus", "番茄钟 · 专注", s.focus.unwrap_or(25)),
                    ("rest", "番茄钟 · 休息", s.rest.unwrap_or(5)),
                ] {
                    rows.push(
                        Row::new("clock-3", label, "更改时长会重置对应计时器").button(
                            key,
                            format!("{n} 分钟"),
                            false,
                        ),
                    );
                }
                rows.push(Row::new(
                    "music",
                    "媒体控制",
                    "控制当前系统播放器的上一首、播放与暂停、下一首",
                ));
                rows.push(Row::new(
                    "monitor-play",
                    "GPU 监控",
                    "显示最忙 GPU 引擎的利用率，需驱动支持",
                ));
            }
            7 => {
                let u = cfg.utilities;
                let ttl = match u.retention_minutes {
                    0 => "不限时间".to_string(),
                    n if n % 1440 == 0 => format!("{} 天", n / 1440),
                    n if n % 60 == 0 => format!("{} 小时", n / 60),
                    n => format!("{n} 分钟"),
                };
                rows.push(
                    Row::new(
                        "copy",
                        "剪贴板历史",
                        "导入并暂停 Windows 历史，固定项自动收藏",
                    )
                    .button("utility|history", "查看历史", false)
                    .toggle("utility|watch", u.clipboard),
                );
                rows.push(
                    Row::new(
                        "clock-3",
                        "自动清理",
                        "清理超过保留时间的记录，收藏永久置顶",
                    )
                    .button("retention", ttl, false),
                );
                rows.push(
                    Row::new(
                        "scan",
                        "截图与录屏",
                        "接管截图、录屏和 PrtSc，仍可手动打开系统截图工具",
                    )
                    .button("utility|capture", "立即截图", false)
                    .toggle("utility|snip", u.snip),
                );
                for (i, icon) in [
                    (shortcuts::CLIPBOARD, "copy"),
                    (shortcuts::SNIP, "scan"),
                    (shortcuts::VIDEO, "video"),
                ] {
                    rows.push(
                        Row::new(
                            icon,
                            format!("{}快捷键", shortcuts::ACTIONS[i].1),
                            shortcuts::binding(s, i).replace('+', " + "),
                        )
                        .button(format!("key|{i}"), "更改按键", false),
                    );
                }
                rows.push(
                    Row::new("file-video", "录屏格式", "录制屏幕和鼠标，不录制声音")
                        .button("utility|mp4", "MP4", !u.gif)
                        .button("utility|gif", "GIF", u.gif),
                );
                let profile = crate::utility::record::Profile::new((3840, 2160), u.quality, u.gif);
                let mut row = Row::new(
                    "monitor-play",
                    "录屏画质",
                    format!("最高 {}", profile.label()),
                );
                for (i, (level, label)) in crate::utility::record::LEVELS.iter().enumerate() {
                    row = row.button(format!("quality|{i}"), *label, u.quality == *level);
                }
                rows.push(row);
                rows.push(
                    Row::new(
                        "folder-open",
                        "录屏目录",
                        "停止录制后自动保存到「视频」中的 StarDesk 文件夹",
                    )
                    .button("utility|folder", "打开文件夹", false),
                );
                rows.push(Row::new(
                    "lock",
                    "历史与隐私",
                    "本机加密保存。未收藏记录最多 100 条，共 128 MiB。历史不随配置备份。",
                ));
            }
            _ => {
                rows.push(
                    Row::new(
                        "package",
                        "导出配置",
                        "包含方案、组件布局、分组、收藏、便签、待办和设置",
                    )
                    .button("backup", "导出备份", true),
                );
                rows.push(
                    Row::new(
                        "import",
                        "从备份恢复",
                        "恢复前会保留一份当前配置。请使用可信的本机备份",
                    )
                    .button("restore", "选择文件", false),
                );
                rows.push(Row::new(
                    "info",
                    "请妥善保管备份",
                    "备份含明文便签和文件路径，不包含壁纸和应用原文件",
                ));
                rows.push(
                    Row::new(
                        "file-image",
                        "导入和下载记录",
                        "查看本次运行中最近一批结果和失败原因",
                    )
                    .button("report", "查看结果", false),
                );
                rows.push(
                    Row::new("book-open", "初次使用", "再次查看桌面使用指南").button(
                        "onboard|0",
                        "查看指南",
                        false,
                    ),
                );
            }
        }
        rows
    }

    pub(super) fn studio(&mut self, [x, y, w, h]: Rect) {
        let gap = 6.;
        let width = (w + gap) / TABS.len() as f32;
        if !self.glass_pass {
            for (i, title) in TABS.iter().enumerate() {
                self.pill(
                    [x + i as f32 * width, y + 1., width - gap, 34.],
                    "studio",
                    &format!("tab|{i}"),
                    title,
                    i == self.u.studio.tab,
                );
            }
        }
        let rows = self.studio_rows();
        let area = [x, y + 49., w, h - 49.];
        let height = rows.iter().map(|r| r.height() + 10.).sum::<f32>() - 10.;
        let offset = self.scroll_limit(height - area[3]);
        self.clip(area);
        let mut cursor = area[1] - offset;
        for row in rows {
            let top = cursor;
            let height = row.height();
            cursor += height + 10.;
            if top + height <= area[1] || top >= y + h {
                continue;
            }
            let rect = [x, top, w, height];
            if let Content::Templates = row.content {
                self.template_cards(rect);
                continue;
            }
            self.card(inset(rect, 1.));
            if self.glass_pass {
                continue;
            }
            if let Content::Profile(index) = row.content {
                self.profile_card(rect, index, &row);
                continue;
            }
            let mut right = x + w - 16.;
            for (cmd, name, primary) in row.buttons.into_iter().rev() {
                let width = name
                    .chars()
                    .map(|v| if v.is_ascii() { 7.8 } else { 13.5 })
                    .sum::<f32>()
                    + 26.;
                right -= width;
                self.pill(
                    [right, top + 19., width, 35.],
                    "studio",
                    &cmd,
                    &name,
                    primary,
                );
                right -= 7.;
            }
            self.g
                .fill([x + 15., top + 16., 41., 41.], 15., self.g.fg, 0.08);
            self.g.icon(row.icon, x + 25., top + 26., 21., self.g.fg);
            let width = right - x - 77.;
            self.label([x + 70., top + 11., width, 26.], &row.title, 15, 1);
            self.soft([x + 70., top + 37., width, 24.], &row.hint);
        }
        self.unclip();
        self.scrollbar(area, false);
    }
    fn template_cards(&mut self, [x, top, w, h]: Rect) {
        let width = (w - 24.) / 3.;
        for (i, (key, id, icon, title, hint)) in [
            (
                "work",
                "wind",
                "briefcase-business",
                "工作模式",
                "日历 · 便签 · 待办",
            ),
            (
                "game",
                "city",
                "gamepad-2",
                "游戏模式",
                "性能监控 · 全屏暂停",
            ),
            ("night", "moon", "moon", "夜间模式", "时钟 · 天气 · 静音"),
        ]
        .into_iter()
        .enumerate()
        {
            let left = x + i as f32 * (width + 12.);
            let r = [left, top, width, h];
            self.card(inset(r, 1.));
            if self.glass_pass {
                continue;
            }
            let photo = [left + 10., top + 10., width - 20., 96.];
            if !self.g.image(id, photo, 14.) {
                self.g.fill(photo, 14., DARK, 0.32);
                self.g
                    .icon(icon, left + width * 0.5 - 18., top + 40., 36., WHITE);
            }
            if contains(r, self.u.mouse) {
                self.g.border(photo, 14., WHITE, 0.95);
            }
            self.g.icon(icon, left + 17., top + 117., 19., self.g.fg);
            self.label([left + 43., top + 112., width - 94., 28.], title, 15, 1);
            self.soft([left + 17., top + 138., width - 40., 24.], hint);
            self.g.fill(
                [left + width - 45., top + 114., 31., 31.],
                15.5,
                self.g.fg,
                0.16,
            );
            self.g
                .icon("plus", left + width - 38., top + 121., 17., self.g.fg);
            self.hit(r, "studio", &format!("template|{key}"));
        }
    }
    fn profile_card(&mut self, [x, top, w, h]: Rect, i: usize, row: &Row) {
        let cfg = &self.m.cfg.studio;
        let p = &cfg.profiles[i];
        let active = cfg.active.as_ref() == Some(&p.name);
        let photo = [x + 13., top + 12., (w * 0.18).clamp(105., 166.), h - 24.];
        let left = photo[0] + photo[2] + 16.;
        let buttons = x + w - 268.;
        let text = buttons - left - 12.;
        if !p
            .desktop
            .wallpaper
            .as_ref()
            .is_some_and(|key| self.g.image(key, photo, 14.))
        {
            self.g.fill(photo, 14., DARK, 0.3);
            self.g.icon(
                "monitor",
                photo[0] + photo[2] / 2. - 15.,
                top + h / 2. - 15.,
                30.,
                WHITE,
            );
        }
        if active {
            self.g.fill(
                [photo[0] + 7., photo[1] + 7., 65., 23.],
                11.5,
                0x182130,
                0.84,
            );
            self.g
                .fill([photo[0] + 15., photo[1] + 15., 7., 7.], 3.5, 0x74EFBD, 1.);
            self.g.text(
                [photo[0] + 27., photo[1] + 7., 42., 23.],
                "使用中",
                12,
                1,
                WHITE,
                1.,
            );
        }
        self.g.border(
            photo,
            14.,
            WHITE,
            if contains(photo, self.u.mouse) {
                0.95
            } else {
                0.23
            },
        );
        self.hit(photo, "studio", &format!("use|{i}"));
        self.label([left, top + 13., text, 29.], &row.title, 17, 1);
        self.soft([left, top + 42., text, 24.], &row.hint);
        let timer = p.rule.time.map(time_text);
        let process = &p.rule.process;
        let hint = match (timer, process.is_empty()) {
            (None, true) => "手动切换".to_string(),
            (Some(t), true) => format!("每天 {t}"),
            (None, false) => process.clone(),
            (Some(t), false) => format!("{t}  ·  {process}"),
        };
        self.g.icon("clock-3", left, top + 76., 14., self.g.fg);
        self.soft([left + 21., top + 70., text - 21., 25.], &hint);
        for (j, (op, label)) in [
            ("use", "切换"),
            ("replace", "覆盖"),
            ("rename", "改名"),
            ("delete", "删除"),
        ]
        .into_iter()
        .enumerate()
        {
            self.pill(
                [buttons + j as f32 * 64., top + 18., 58., 34.],
                "studio",
                &format!("{op}|{i}"),
                label,
                j == 0,
            );
        }
        self.pill(
            [buttons, top + 61., 122., 32.],
            "studio",
            &format!("at|{i}"),
            "设置时间",
            false,
        );
        self.pill(
            [buttons + 128., top + 61., 122., 32.],
            "studio",
            &format!("process|{i}"),
            "指定程序",
            false,
        );
    }
    pub(super) fn studio_dialog(&mut self, l: &Layout, key: &str, id: &str) -> bool {
        let (title, w, h): (String, f32, f32) = match key {
            "input" => (self.u.studio.input.label.clone(), 516., 223.),
            "city" => ("天气城市".to_owned(), 608., 494.),
            "details" => ("壁纸详情".to_owned(), 562., 321.),
            "report" => ("导入和下载记录".to_owned(), 596., 437.),
            "chooseWall" => (
                match self.u.studio.picker.as_str() {
                    "day" => "白天壁纸",
                    "night" => "夜间壁纸",
                    "playlist" => "编辑播放列表",
                    _ => "设置此屏幕的壁纸",
                }
                .into(),
                556.,
                480.,
            ),
            "welcome" => ("欢迎使用 StarDesk".to_owned(), 510., 332.),
            _ => return false,
        };
        let w = w.min(l.w - 48.);
        let h = h.min(l.h - 48.);
        let x = (l.w - w) / 2.;
        let y = (l.h - h) / 2.;
        let old = self.g.fg;
        self.g.fg = WHITE;
        let r = [x, y, w, h];
        self.g.fill(r, 24., 0x24273e, 0.995);
        self.g.border(r, 24., WHITE, 0.25);
        self.hit(r, "blank", "");
        self.label([x + 26., y + 17., w - 87., 34.], &title, 18, 1);
        self.button([x + w - 53., y + 17., 32., 32.], "dismiss", "", "x");
        match key {
            "city" => self.city_picker(r),
            "input" => {
                let r = [x + 24., y + 98., w - 48., 43.];
                self.g.fill(r, 10., WHITE, 0.11);
                self.g.border(r, 10., WHITE, 0.35);
                let draft = &self.u.studio.input;
                self.g.text(
                    [x + 26., y + 50., w - 52., 43.],
                    &draft.hint,
                    13,
                    4,
                    WHITE,
                    0.8,
                );
                self.g.text(inset(r, 8.), &draft.text, 14, 0, WHITE, 1.);
                self.hit(inset(r, 7.), "input", "");
                self.pill(
                    [x + w - 220., y + h - 60., 90., 35.],
                    "dismiss",
                    "",
                    "取消",
                    false,
                );
                self.pill(
                    [x + w - 115., y + h - 60., 90., 35.],
                    "studio",
                    "submit",
                    "保存",
                    true,
                );
            }
            "welcome" => {
                let n = self.u.studio.onboarding.min(2);
                let (icon,heading,body)= [
                    ("image","从一张壁纸开始","导入本地图片、动图或视频。点击缩略图预览，喜欢就应用到桌面。"),
                    ("layout-dashboard","把常用信息放到桌面","在组件库打开时钟、便签或待办。拖动顶部可移动，拖动右下角可调整大小。"),
                    ("panels-top-left","随时换一套桌面","在「桌面方案」保存壁纸和组件。右键任务栏托盘图标，就能切换方案或暂停壁纸。")
                ][n];
                self.g
                    .fill([x + 26., y + 69., 54., 54.], 18., 0x9992ef, 0.32);
                self.g.icon(icon, x + 39., y + 82., 28., WHITE);
                self.label([x + 26., y + 133., w - 52., 36.], heading, 23, 1);
                self.g
                    .text([x + 26., y + 175., w - 52., 64.], body, 14, 4, WHITE, 0.82);
                for k in 0..3 {
                    self.g.fill(
                        [x + 28. + k as f32 * 22., y + h - 43., 17., 5.],
                        2.5,
                        WHITE,
                        if k == n { 1. } else { 0.18 },
                    );
                }
                let bottom = y + h - 61.;
                self.pill(
                    [x + w - 257., bottom, 102., 36.],
                    if n == 0 { "dismiss" } else { "studio" },
                    if n == 2 { "onboard|1" } else { "onboard|0" },
                    if n == 0 { "跳过" } else { "上一步" },
                    false,
                );
                self.pill(
                    [x + w - 142., bottom, 116., 36.],
                    "studio",
                    ["onboard|1", "onboard|2", "start|wall"][n],
                    if n == 2 {
                        "进入壁纸库"
                    } else {
                        "下一步"
                    },
                    true,
                );
            }
            "details" => self.wall_details(id, r),
            "report" => self.batch_report(r),
            _ => self.wall_picker(r),
        }
        self.g.fg = old;
        true
    }
    fn wall_details(&mut self, id: &str, [x, y, w, h]: Rect) {
        let Some(wall) = self.m.walls.iter().find(|w| w.id == id) else {
            self.label([x, y + 78., w, 60.], "此壁纸已从库中移除", 14, 2);
            return;
        };
        let info = self
            .u
            .files
            .details
            .get(id)
            .map_or_else(|| "正在读取媒体信息…".into(), |v| v.describe());
        let tags = self.m.cfg.studio.tags.get(id).map_or_else(
            || "尚未添加标签".to_owned(),
            |v| {
                v.iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join("   ")
            },
        );
        let source = match wall.source {
            "system" => "系统桌面",
            "engine" => "Wallpaper Engine",
            "workshop" => "创意工坊",
            "import" => "本地导入",
            _ => "内置壁纸",
        };
        let kind = match wall.kind {
            "video" => "视频",
            "image" => "图片",
            "gif" => "动图",
            _ => "外部项目",
        };
        self.label([x + 26., y + 62., w - 50., 33.], &wall.title, 19, 1);
        self.soft(
            [x + 26., y + 96., w - 52., 26.],
            &format!("{source}   ·   {kind}"),
        );
        self.label([x + 26., y + 126., w - 52., 30.], &info, 14, 0);
        self.soft(
            [x + 26., y + 158., w - 52., 27.],
            &wall.file.display().to_string(),
        );
        self.g.text(
            [x + 26., y + 193., w - 52., 45.],
            &tags,
            13,
            4,
            0xc6c3ff,
            1.,
        );
        let base = y + h - 61.;
        self.pill(
            [x + 25., base, 96., 36.],
            "revealWall",
            id,
            "打开位置",
            false,
        );
        self.pill(
            [x + 134., base, 95., 36.],
            "studio",
            &format!("tags|{id}"),
            "编辑标签",
            false,
        );
        if wall.local() {
            let in_list = self.m.cfg.studio.playlist.items.iter().any(|w| w == id);
            self.pill(
                [x + w - 164., base, 139., 36.],
                "studio",
                &format!("queue|{id}"),
                if in_list {
                    "移出播放列表"
                } else {
                    "加入播放列表"
                },
                !in_list,
            );
        }
    }
    fn dialog_list(&mut self, area: Rect, height: f32) -> f32 {
        self.u.group_limit = (height - area[3]).max(0.);
        self.u.group_scroll = self.u.group_scroll.min(self.u.group_limit);
        self.clip(area);
        area[1] - self.u.group_scroll
    }
    fn batch_report(&mut self, [x, y, w, h]: Rect) {
        let mut lines = Vec::new();
        for (name, p) in [
            ("导入", &self.u.files.import),
            ("默认壁纸下载", &self.u.files.download),
        ] {
            lines.push((
                true,
                if p.total == 0 && !p.running && p.errors.is_empty() {
                    format!("{name}  ·  暂无记录")
                } else {
                    format!(
                        "{}   ·   新增 {}   ·   复用 {}",
                        p.status(name),
                        p.added,
                        p.reused()
                    )
                },
            ));
            for e in &p.errors {
                lines.push((false, e.clone()));
            }
        }
        let area = [x + 24., y + 65., w - 55., h - 144.];
        let mut top = self.dialog_list(area, lines.len() as f32 * 54.);
        for (heading, text) in lines {
            if top + 54. > area[1] && top < area[1] + area[3] {
                self.g.text(
                    [x + 26., top, w - 56., 52.],
                    &text,
                    if heading { 15 } else { 13 },
                    if heading { 1 } else { 4 },
                    if heading { WHITE } else { 0xffc7bb },
                    1.,
                );
            }
            top += 54.;
        }
        self.unclip();
        self.scrollbar(area, true);
        if !self.u.files.import.running && !self.u.files.import.retry.is_empty() {
            self.pill(
                [x + 25., y + h - 59., 140., 34.],
                "studio",
                "retry",
                "重试失败的导入",
                false,
            );
        }
        if !self.u.files.download.running && !self.u.files.download.errors.is_empty() {
            self.pill(
                [x + 178., y + h - 59., 132., 34.],
                "studio",
                "download",
                "重试默认壁纸",
                false,
            );
        }
        self.pill(
            [x + w - 114., y + h - 59., 90., 34.],
            "dismiss",
            "",
            "关闭",
            true,
        );
    }
    fn wall_picker(&mut self, [x, y, w, h]: Rect) {
        let key = self.u.studio.picker.clone();
        let list = &self.m.cfg.studio.playlist;
        let multi = key == "playlist";
        let screens = &self.m.cfg.studio.screens;
        let selected = match key.as_str() {
            "day" => list.day.as_ref(),
            "night" => list.night.as_ref(),
            _ => screens.assignments.get(&key),
        };
        let count = self.m.walls.iter().filter(|w| w.local()).count();
        let area = [x + 22., y + 62., w - 56., h - 141.];
        let mut top = self.dialog_list(area, count as f32 * 52.);
        if count == 0 {
            self.label(area, "请先在壁纸库添加本地壁纸", 14, 2);
        }
        for wall in self.m.walls.iter().filter(|w| w.local()) {
            if top + 52. > area[1] && top < area[1] + area[3] {
                let r = [area[0], top, area[2], 48.];
                let chosen = if multi {
                    list.items.contains(&wall.id)
                } else {
                    selected == Some(&wall.id)
                };
                self.g.fill(
                    r,
                    13.,
                    WHITE,
                    if chosen {
                        0.18
                    } else if contains(r, self.u.mouse) {
                        0.11
                    } else {
                        0.06
                    },
                );
                if !self.g.image(&wall.id, [r[0] + 9., top + 8., 55., 32.], 7.) {
                    self.g.icon(
                        if wall.kind == "video" {
                            "film"
                        } else {
                            "image"
                        },
                        r[0] + 26.,
                        top + 14.,
                        20.,
                        WHITE,
                    );
                }
                self.label([r[0] + 77., top, r[2] - 122., 48.], &wall.title, 14, 0);
                self.g.icon(
                    if chosen {
                        "circle-check"
                    } else if multi {
                        "plus"
                    } else {
                        "chevron-right"
                    },
                    r[0] + r[2] - 32.,
                    top + 15.,
                    18.,
                    WHITE,
                );
                self.hit(r, "studio", &format!("choose|{}", wall.id));
            }
            top += 52.;
            if top >= area[1] + area[3] {
                break;
            }
        }
        self.unclip();
        self.scrollbar(area, true);
        if multi {
            self.soft(
                [x + 26., y + h - 60., w - 155., 35.],
                &format!("已选择 {} 张  ·  点击列表项即可增删", list.items.len()),
            );
        } else if self.m.displays.iter().any(|d| !d.primary && d.id == key) {
            self.pill(
                [x + 24., y + h - 60., 130., 35.],
                "studio",
                "choose|",
                "恢复系统桌面",
                false,
            );
        }
        self.pill(
            [x + w - 117., y + h - 60., 92., 35.],
            "dismiss",
            "",
            if multi { "完成" } else { "取消" },
            true,
        );
    }
}
