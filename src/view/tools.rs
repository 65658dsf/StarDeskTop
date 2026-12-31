use super::*;

impl Painter<'_, '_> {
    pub(super) fn tool_body(&mut self, key: &str, [x, y, w, h]: Rect) {
        let fg = self.g.fg;
        let settings = &self.m.cfg.studio;
        let center = x + w * 0.5;
        let middle = y + h * 0.5;
        match key {
            "weather" => {
                let weather = &self.u.tools.weather;
                if let Some(reading) = &weather.reading {
                    let place = if weather.error.is_some() {
                        format!("{} · 更新失败，显示上次结果", reading.place)
                    } else {
                        reading.place.clone()
                    };
                    self.g.text([x, y, w, 26.], &place, 14, 1, fg, 1.);
                    self.g
                        .text([x, y + 27., w, 41.], &reading.temp, 30, 1, fg, 1.);
                    self.g
                        .text([x, y + 68., w, 20.], &reading.summary, 12, 0, fg, 0.9);
                } else {
                    let prompt = weather.error.as_deref().unwrap_or(
                        if !self.m.cfg.widgets.iter().any(|v| v == "weather") {
                            "启用组件后更新天气"
                        } else if weather.city.is_empty() && !settings.manual_weather {
                            self.u
                                .tools
                                .position
                                .error
                                .unwrap_or("正在获取 Windows 位置…")
                        } else if weather.city.is_empty() {
                            "选择城市，查看当地天气"
                        } else {
                            "正在查询天气…"
                        },
                    );
                    self.g.text(
                        [x, y, w, 37.],
                        if weather.city.is_empty() {
                            if settings.manual_weather {
                                "未设置城市"
                            } else {
                                "自动定位"
                            }
                        } else {
                            &weather.city
                        },
                        19,
                        1,
                        fg,
                        1.,
                    );
                    self.g.text([x, y + 38., w, 41.], prompt, 12, 4, fg, 0.83);
                }
                self.g.text(
                    [x, y + h - 27., w - 89., 25.],
                    weather
                        .reading
                        .as_ref()
                        .map_or("Open-Meteo · MET Norway", |r| r.source),
                    10,
                    0,
                    fg,
                    0.74,
                );
                if !weather.city.is_empty() || !settings.manual_weather {
                    self.button(
                        [x + w - 88., y + h - 30., 28., 28.],
                        "studio",
                        "refreshWeather",
                        "refresh-cw",
                    );
                }
                self.pill(
                    [x + w - 57., y + h - 30., 57., 28.],
                    "studio",
                    "city",
                    "城市",
                    false,
                );
            }
            "todo" => {
                let list = &settings.tasks;
                let rows = ((h - 34.) / 31.).floor().max(1.) as usize;
                let pages = list.len().div_ceil(rows).max(1);
                let page = self.u.studio.todos_page.min(pages - 1);
                if list.is_empty() {
                    self.label([x, y, w, h - 35.], "还没有待办，写下第一件事吧", 13, 2);
                }
                for (i, item) in list.iter().enumerate().skip(page * rows).take(rows) {
                    let top = y + (i % rows) as f32 * 31.;
                    self.button(
                        [x - 4., top, 28., 28.],
                        "studio",
                        &format!("done|{i}"),
                        if item.done { "circle-check" } else { "square" },
                    );
                    let area = [x + 29., top, w - 61., 28.];
                    self.g.text(
                        area,
                        &item.text,
                        13,
                        0,
                        fg,
                        if item.done { 0.55 } else { 1. },
                    );
                    self.hit(area, "studio", &format!("task|{i}"));
                    self.button(
                        [x + w - 26., top, 28., 28.],
                        "studio",
                        &format!("removeTask|{i}"),
                        "x",
                    );
                }
                let base = y + h - 29.;
                if pages > 1 {
                    if page > 0 {
                        self.button(
                            [x, base, 28., 28.],
                            "studio",
                            "taskPage|prev",
                            "chevron-left",
                        );
                    }
                    self.label(
                        [x + 28., base, 63., 28.],
                        &format!("{} / {pages}", page + 1),
                        12,
                        2,
                    );
                    if page + 1 < pages {
                        self.button(
                            [x + 91., base, 28., 28.],
                            "studio",
                            "taskPage|next",
                            "chevron-right",
                        );
                    }
                } else {
                    let done = list.iter().filter(|t| t.done).count();
                    self.soft(
                        [x, base, w - 85., 27.],
                        &format!("已完成 {done} / {}", list.len()),
                    );
                }
                self.pill(
                    [x + w - 80., base, 80., 28.],
                    "studio",
                    "task",
                    "＋ 添加",
                    true,
                );
            }
            "countdown" | "pomodoro" => {
                let focus = key == "pomodoro";
                let timer = if focus {
                    &self.u.tools.pomodoro
                } else {
                    &self.u.tools.countdown
                };
                let title = if focus {
                    if timer.rest {
                        "休息"
                    } else {
                        "专注"
                    }
                } else if timer.finished {
                    "时间到"
                } else {
                    "倒计时"
                };
                let text = timer.text(focus, settings);
                let running = timer.running();
                let minutes = timer.length(focus, settings);
                let edit = if focus {
                    if timer.rest {
                        "rest"
                    } else {
                        "focus"
                    }
                } else {
                    "countdown"
                };
                let offset = if focus { 18. } else { 0. };
                self.label(
                    [x, y + 2., w, 22.],
                    &format!("{title}  ·  {minutes} 分钟"),
                    13,
                    2,
                );
                self.hit([x, y, w, 25.], "studio", edit);
                self.label(
                    [x, y + 25., w, h - 63.],
                    &text,
                    ((w / 5.0).min((h - 63.) * 0.64)).clamp(25., 44.) as u16,
                    3,
                );
                self.button(
                    [center - 81. - offset, y + h - 33., 32., 32.],
                    "studio",
                    edit,
                    "pencil",
                );
                self.pill(
                    [center - 42. - offset, y + h - 33., 84., 32.],
                    "studio",
                    &format!("timer|{key}"),
                    if running { "暂停" } else { "开始" },
                    true,
                );
                self.button(
                    [center + 49. - offset, y + h - 33., 32., 32.],
                    "studio",
                    if focus {
                        "timer|resetFocus"
                    } else {
                        "timer|reset"
                    },
                    "rotate-ccw",
                );
                if focus {
                    self.button(
                        [center + 68., y + h - 33., 32., 32.],
                        "studio",
                        "timer|next",
                        "skip-forward",
                    );
                }
            }
            "music" => {
                self.label([x, middle - 44., w, 25.], "控制系统正在播放的媒体", 13, 2);
                for (offset, cmd, icon) in [
                    (-59., "prev", "arrow-left"),
                    (0., "toggle", "music"),
                    (59., "next", "arrow-right"),
                ] {
                    let r = [center + offset - 21., middle - 8., 42., 42.];
                    self.g
                        .fill(r, 21., fg, if cmd == "toggle" { 0.17 } else { 0.08 });
                    self.button(r, "studio", &format!("media|{cmd}"), icon);
                    let text = match cmd {
                        "prev" => "上一首",
                        "next" => "下一首",
                        _ => "播放 / 暂停",
                    };
                    self.g
                        .text([r[0] - 12., r[1] + 42., 66., 19.], text, 10, 2, fg, 0.78);
                }
            }
            "gpu" => {
                if let Some((n, name)) = &self.u.tools.graphics.sample {
                    self.g.text(
                        [x, middle - 45., w, 25.],
                        &format!("最忙引擎  ·  {name}"),
                        13,
                        0,
                        fg,
                        0.78,
                    );
                    self.g
                        .text([x, middle - 21., w, 45.], &format!("{n}%"), 30, 1, fg, 1.);
                    self.g.fill([x, middle + 31., w, 7.], 3.5, fg, 0.15);
                    let bar = w * (*n as f32 / 100.);
                    if bar >= 1. {
                        self.g.fill([x, middle + 31., bar, 7.], 3.5, fg, 0.93);
                    }
                } else {
                    self.label([x, middle - 32., w, 32.], "等待 GPU 数据", 15, 3);
                    self.g.text(
                        [x, middle, w, 32.],
                        "需要显卡驱动支持性能计数器",
                        12,
                        2,
                        fg,
                        0.78,
                    );
                }
            }
            _ => {}
        }
    }
}
