use super::*;
use crate::config::{Battery, Task};

impl Desk {
    fn prompt_profile(&mut self, cmd: &str, arg: &str) -> Result<()> {
        let profile = self
            .cfg
            .studio
            .profiles
            .get(arg.parse::<usize>()?)
            .context("方案不存在")?;
        let (label, hint, value) = match cmd {
            "at" => (
                "按时间切换",
                "输入每天开始的时间，例如 08:30。留空取消定时。",
                profile.rule.time.map(time_text).unwrap_or_default(),
            ),
            "process" => (
                "检测到程序时切换",
                "输入程序文件名，例如 game.exe。留空取消。",
                profile.rule.process.clone(),
            ),
            _ => (
                "重命名方案",
                "不同方案不能使用相同的名称。",
                profile.name.clone(),
            ),
        };
        self.ask(&format!("{cmd}|{arg}"), label, hint, value);
        Ok(())
    }
    fn profile_template(&mut self, which: &str) -> Result<()> {
        let mut c = self.cfg.clone();
        let (label, widgets, wall) = match which {
            "work" => (
                "工作模式",
                vec!["calendar", "note", "todo", "apps:办公学习", "apps:开发工具"],
                "wind",
            ),
            "game" => ("游戏模式", vec!["system", "gpu", "apps:游戏"], "city"),
            "night" => ("夜间模式", vec!["clock", "weather"], "moon"),
            _ => bail!("未知模板"),
        };
        c.widgets = widgets.into_iter().map(str::to_owned).collect();
        c.positions.clear();
        c.sizes.clear();
        c.collapsed.clear();
        c.studio.playlist.mode = Rotation::Off;
        if self.walls.iter().any(|v| v.id == wall) {
            c.current = Some(wall.into());
        }
        if which == "game" {
            c.studio.power.fullscreen = true;
        }
        if which == "night" {
            c.muted = true;
        }
        c.store_profile(label, false)?;
        self.cfg.studio.profiles = c.studio.profiles;
        self.save()?;
        self.toast("已创建模板方案，点击「切换」即可试用", false);
        Ok(())
    }
    pub fn submit(&mut self) -> Result<()> {
        self.end_edit()?;
        let draft = &self.panel.studio.input;
        let (cmd, arg) = draft.action.split_once('|').unwrap_or((&draft.action, ""));
        let text = draft.text.trim();
        let mut next = self.cfg.clone();
        let settings = &mut next.studio;
        let mut details = None;
        match cmd {
            "save" => next.store_profile(text, false)?,
            "rename" | "at" | "process" => {
                let i = arg.parse::<usize>()?;
                ensure!(i < settings.profiles.len(), "方案已移除");
                match cmd {
                    "rename" => {
                        ensure!(
                            !text.is_empty()
                                && text.chars().count() <= 32
                                && !settings
                                    .profiles
                                    .iter()
                                    .enumerate()
                                    .any(|(index, p)| index != i && p.name == text),
                            "名称为空、过长或已使用"
                        );
                        let item = &mut settings.profiles[i];
                        if settings.active.as_ref() == Some(&item.name) {
                            settings.active = Some(text.into());
                        }
                        item.name = text.into();
                    }
                    "at" => {
                        settings.profiles[i].rule.time = if text.is_empty() {
                            None
                        } else {
                            Some(parse_time(text)?)
                        }
                    }
                    _ => {
                        ensure!(
                            text.is_empty()
                                || (text.to_ascii_lowercase().ends_with(".exe")
                                    && !text.contains(['/', '\\', ':', '*', '?'])),
                            "请输入程序文件名，例如 game.exe"
                        );
                        settings.profiles[i].rule.process = text.into();
                    }
                }
            }
            "tags" => {
                let mut tags = vec![];
                for t in text
                    .split([',', '，', '、'])
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    ensure!(t.chars().count() <= 24, "每个标签最多 24 个字符");
                    if !tags.iter().any(|s| s == t) {
                        tags.push(t.to_owned());
                    }
                }
                ensure!(tags.len() <= 12, "每张壁纸最多 12 个标签");
                if tags.is_empty() {
                    settings.tags.remove(arg);
                } else {
                    settings.tags.insert(arg.into(), tags);
                }
                details = Some(arg.to_owned());
            }
            "task" => {
                ensure!(
                    !text.is_empty() && text.chars().count() <= 100,
                    "请输入 1 至 100 个字符的待办事项"
                );
                if arg.is_empty() {
                    ensure!(settings.tasks.len() < 512, "请先清理已完成事项");
                    settings.tasks.insert(
                        0,
                        Task {
                            text: text.into(),
                            done: false,
                        },
                    );
                    self.panel.studio.todos_page = 0;
                } else {
                    settings
                        .tasks
                        .get_mut(arg.parse::<usize>()?)
                        .context("事项已移除")?
                        .text = text.into();
                }
            }
            "retention" => {
                let n: u32 = text.parse().context("请输入分钟数，0 表示不按时间清理")?;
                ensure!(n <= 525600, "请填写 0 至 525600 分钟");
                let mut options = next.utilities;
                options.retention_minutes = n;
                self.utility_options(options)?;
                self.panel.modal = None;
                return Ok(());
            }
            "countdown" | "focus" | "rest" | "minutes" => {
                let n: u16 = text.parse().context("请输入分钟数")?;
                ensure!((1..=1440).contains(&n), "请填写 1 至 1440 分钟");
                match cmd {
                    "countdown" => settings.countdown = Some(n),
                    "rest" => settings.rest = Some(n),
                    "focus" => settings.focus = Some(n),
                    _ => settings.playlist.minutes = n,
                }
            }
            "sunrise" => settings.playlist.sunrise = parse_time(text)?,
            "sunset" => settings.playlist.sunset = parse_time(text)?,
            "tint" | "text" => {
                let theme = settings.styles.entry(arg.into()).or_default();
                let value = palette(text)?;
                if cmd == "tint" {
                    theme.tint = value;
                } else {
                    theme.text = value;
                }
            }
            _ => bail!("未知编辑操作"),
        }
        next.validate()?;
        let cmd = cmd.to_owned();
        next.save(&self.data)?;
        self.cfg = next;
        match cmd.as_str() {
            "save" | "at" | "process" | "rename" => self.scheduler.rules_changed(),
            "minutes" | "sunrise" | "sunset" => self.scheduler.reset(),
            "focus" | "rest" | "countdown" => self.panel.tools.reset_timer(&cmd, &self.cfg.studio),
            _ => {}
        }
        self.panel.files.invalidate();
        self.panel.modal = details.map(|id| ("details", id));
        self.widget_dirty = true;
        self.dirty = true;
        Ok(())
    }
    fn style_action(&mut self, arg: &str) -> Result<()> {
        let key = self.panel.studio.style_key.clone();
        let style = self.cfg.studio.styles.entry(key.clone()).or_default();
        let adjust = |base: u8, lo: i32, hi: i32, step: i32| {
            (base as i32 + step * if arg.ends_with('+') { 1 } else { -1 }).clamp(lo, hi) as u8
        };
        match arg {
            "opacity+" | "opacity-" => {
                style.opacity = Some(adjust(
                    style.opacity.unwrap_or(self.cfg.opacity),
                    50,
                    100,
                    5,
                ))
            }
            "radius+" | "radius-" => {
                style.radius = Some(adjust(style.radius.unwrap_or(20), 0, 40, 4))
            }
            "glass+" | "glass-" => {
                style.glass = Some(adjust(style.glass.unwrap_or(100), 0, 100, 10))
            }
            "font" => style.font = (style.font + 1) % 4,
            "tint" | "text" => {
                let value = if arg == "tint" {
                    style.tint
                } else {
                    style.text
                };
                self.ask(
                    &format!("{arg}|{key}"),
                    if arg == "tint" {
                        "卡片底色"
                    } else {
                        "文字颜色"
                    },
                    "输入六位颜色值，例如 #5B529E。留空恢复跟随主题。",
                    value.map_or_else(String::new, |v| format!("#{v:06X}")),
                );
                return Ok(());
            }
            "reset" => {
                self.cfg.studio.styles.remove(&key);
            }
            _ => bail!("未知外观设置"),
        }
        if matches!(arg, "radius+" | "radius-" | "reset") {
            if let Some(s) = self.widgets.get(&key) {
                native::set_radius(s.hwnd, self.cfg.studio.style(&key).radius())?;
            }
        }
        self.widget_sync()?;
        self.save()
    }

    fn choose_wall(&mut self, id: &str) -> Result<()> {
        ensure!(
            id.is_empty() || self.walls.iter().any(|w| w.id == id && w.local()),
            "请重新选择一张本地壁纸"
        );
        let choice = self.panel.studio.picker.clone();
        let list = &mut self.cfg.studio.playlist;
        match choice.as_str() {
            "day" => list.day = (!id.is_empty()).then(|| id.to_owned()),
            "night" => list.night = (!id.is_empty()).then(|| id.to_owned()),
            "playlist" => {
                if let Some(k) = list.items.iter().position(|w| w == id) {
                    list.items.remove(k);
                } else if !id.is_empty() {
                    list.items.push(id.into());
                }
                self.save()?;
                return Ok(());
            }
            screen => self.assign_screen(screen, id)?,
        }
        self.panel.modal = None;
        self.scheduler.reset();
        self.save()
    }
    pub fn studio_action(&mut self, action: &str) -> Result<()> {
        let (cmd, arg) = action.split_once('|').unwrap_or((action, ""));
        let index = || arg.parse::<usize>().context("选项无效");
        self.widget_dirty = true;
        self.dirty = true;
        match cmd {
            "tab" => return self.open_tab(index()?),
            "retention" => self.ask(
                "retention",
                "剪贴板保留时间",
                "按分钟填写，1440 为一天，0 表示不按时间清理。收藏始终保留。",
                self.cfg.utilities.retention_minutes.to_string(),
            ),
            "utility" => {
                let mut options = self.cfg.utilities;
                match arg {
                    "watch" => options.clipboard = !options.clipboard,
                    "snip" => options.snip = !options.snip,
                    "history" => return self.open_clipboard(false),
                    "capture" => return self.open_capture(false),
                    "gif" | "mp4" => options.gif = arg == "gif",
                    "folder" => return self.open_recordings(),
                    _ => bail!("未知工具"),
                }
                return self.utility_options(options);
            }
            "quality" => {
                let mut options = self.cfg.utilities;
                options.quality = crate::utility::record::LEVELS
                    .get(index()?)
                    .context("未知录屏画质")?
                    .0;
                return self.utility_options(options);
            }
            "save" => self.ask(
                "save",
                "保存当前桌面",
                "保存本地壁纸、组件、桌面分组、外观和播放策略。便签和待办共用。",
                "",
            ),
            "template" => return self.profile_template(arg),
            "use" => return self.switch_profile(index()?),
            "rename" | "at" | "process" => return self.prompt_profile(cmd, arg),
            "replace" | "delete" => {
                let i = index()?;
                let name = self
                    .cfg
                    .studio
                    .profiles
                    .get(i)
                    .context("方案不存在")?
                    .name
                    .clone();
                self.review(
                    if cmd == "replace" {
                        "replaceProfile"
                    } else {
                        "deleteProfile"
                    },
                    name,
                );
            }
            "auto" => {
                self.cfg.studio.automation = !self.cfg.studio.automation;
                self.scheduler.rules_changed();
                self.save()?;
            }
            "undo" => return self.undo_layout(index()?),
            "edit" => return self.edit_layout(),
            "next" | "prev" | "random" | "pause" | "cycle" => return self.quick(cmd),
            "order" => {
                use Order::*;
                self.cfg.studio.order = match self.cfg.studio.order {
                    Library => Recent,
                    Recent => Imported,
                    Imported => Title,
                    Title => Resolution,
                    Resolution => Library,
                };
                self.panel.reset_scroll();
                self.save()?;
            }
            "hover" => {
                self.cfg.studio.hover = !self.cfg.studio.hover;
                self.save()?;
            }
            "power" => {
                let p = &mut self.cfg.studio.power;
                let rate = |v: u8| match v {
                    0 => 15,
                    15 => 30,
                    30 => 60,
                    _ => 0,
                };
                match arg {
                    "lock" => p.lock = !p.lock,
                    "fullscreen" => p.fullscreen = !p.fullscreen,
                    "battery" => {
                        p.battery = match p.battery {
                            Battery::Normal => Battery::Slow,
                            Battery::Slow => Battery::Pause,
                            Battery::Pause => Battery::Normal,
                        }
                    }
                    "fps" => p.fps = rate(p.fps),
                    "preview" => p.preview_fps = rate(p.preview_fps),
                    _ => bail!("未知播放策略"),
                }
                let command = p.command();
                self.save()?;
                if let Some(player) = &mut self.player {
                    player.command(command);
                }
                self.outputs.command(command);
            }
            "display" => {
                let mode = match arg {
                    "mirror" => DisplayMode::Mirror,
                    "span" => DisplayMode::Span,
                    "separate" => DisplayMode::Separate,
                    _ => DisplayMode::Primary,
                };
                return self.set_display_mode(mode);
            }
            "refreshScreens" => return self.screen_change(),
            "pick" => {
                self.panel.group_scroll = 0.;
                self.panel.studio.picker = arg.into();
                self.panel.modal = Some(("chooseWall", String::new()));
            }
            "choose" => return self.choose_wall(arg),
            "tags" => {
                let old = self
                    .cfg
                    .studio
                    .tags
                    .get(arg)
                    .map(|tags| tags.join("，"))
                    .unwrap_or_default();
                self.ask(
                    action,
                    "编辑壁纸标签",
                    "用逗号分隔，最多 12 个。可以在壁纸库搜索。",
                    old,
                );
            }
            "queue" => {
                let list = &mut self.cfg.studio.playlist.items;
                if let Some(i) = list.iter().position(|v| v == arg) {
                    list.remove(i);
                } else {
                    ensure!(
                        self.walls.iter().any(|w| w.id == arg && w.local()),
                        "仅支持本地壁纸"
                    );
                    list.push(arg.into());
                }
                self.save()?;
            }
            "moveUp" | "removeItem" => {
                let i = index()?;
                let items = &mut self.cfg.studio.playlist.items;
                ensure!(i < items.len(), "列表已变化");
                if cmd == "removeItem" {
                    items.remove(i);
                } else if i > 0 {
                    items.swap(i, i - 1);
                }
                self.save()?;
            }
            "rotation" => {
                let p = &mut self.cfg.studio.playlist;
                p.mode = match arg {
                    "seq" => Rotation::Sequence,
                    "rand" => Rotation::Random,
                    "day" => {
                        ensure!(
                            p.day.is_some() && p.night.is_some(),
                            "请先为白天和夜间各选择一张壁纸"
                        );
                        Rotation::DayNight
                    }
                    _ => Rotation::Off,
                };
                self.scheduler.reset();
                self.save()?;
            }
            "minutes" | "countdown" | "focus" | "rest" => {
                let s = &self.cfg.studio;
                let (title, n) = match cmd {
                    "countdown" => ("倒计时", s.countdown.unwrap_or(10)),
                    "focus" => ("番茄钟 · 专注", s.focus.unwrap_or(25)),
                    "rest" => ("番茄钟 · 休息", s.rest.unwrap_or(5)),
                    _ => ("轮播间隔", s.playlist.minutes),
                };
                self.ask(
                    cmd,
                    title,
                    "以分钟为单位，支持 1 至 1440。更改计时长度会重置对应计时器。",
                    n.to_string(),
                );
            }
            "sunrise" | "sunset" => {
                let list = &self.cfg.studio.playlist;
                let value = if cmd == "sunrise" {
                    list.sunrise
                } else {
                    list.sunset
                };
                self.ask(
                    cmd,
                    "昼夜切换时间",
                    "输入 24 小时制时间，例如 18:30。",
                    time_text(value),
                );
            }
            "keys" => {
                let mut next = self.cfg.clone();
                next.studio.hotkeys = !next.studio.hotkeys;
                self.save_keys(next)?;
            }
            "keyReset" if self.cfg.studio.bindings.is_empty() => {
                self.toast("所有快捷键均为默认组合", false);
            }
            "keyReset" => self.review("resetKeys", "all".into()),
            "key" => return self.record_keys(index()?),
            "styleTarget" => {
                let keys = theme_targets(&self.cfg);
                let current = keys
                    .iter()
                    .position(|k| k.0 == self.panel.studio.style_key)
                    .unwrap_or(0);
                let i = if arg == "prev" {
                    (current + keys.len() - 1) % keys.len()
                } else {
                    (current + 1) % keys.len()
                };
                self.panel.studio.style_key = keys[i].0.into();
            }
            "style" => return self.style_action(arg),
            "cityPrivacy" => native::location_settings()?,
            "cityRetry" => self.panel.tools.position.refresh(),
            "city" => {
                let settings = &self.cfg.studio;
                self.panel.studio.city =
                    places::CityPicker::open(&settings.city, settings.city_point);
                let picker = &mut self.panel.studio.city;
                picker.automatic = !settings.manual_weather;
                if picker.automatic {
                    if let Some(found) = &self.panel.tools.position.nearby {
                        picker.choose(found.index);
                    }
                    if self.panel.tools.position.error.is_some() {
                        self.panel.tools.position.refresh();
                    }
                }
                self.panel.group_scroll = 0.;
                self.panel.modal = Some(("city", String::new()));
            }
            "cityLevel" | "cityPick" | "cityReset" | "cityClear" | "citySave" | "cityAuto" => {
                ensure!(
                    matches!(self.panel.modal, Some(("city", _))),
                    "请先打开城市选择"
                );
                let picker = &mut self.panel.studio.city;
                match cmd {
                    "cityLevel" => picker.browse(index()?),
                    "cityPick" => {
                        let i = index()?;
                        ensure!(picker.items.contains(&i), "请重新选择地点");
                        picker.automatic = false;
                        picker.choose(i);
                    }
                    "cityAuto" => {
                        let automatic = !picker.automatic;
                        let settings = &self.cfg.studio;
                        *picker = places::CityPicker::open(&settings.city, settings.city_point);
                        picker.automatic = automatic;
                        if automatic {
                            if let Some(found) = &self.panel.tools.position.nearby {
                                picker.choose(found.index);
                            }
                            self.panel.tools.position.refresh();
                        }
                    }
                    "cityReset" => picker.browse(picker.level),
                    "cityClear" => {
                        *picker = places::CityPicker::open("", None);
                        picker.clearing = true;
                    }
                    _ => {
                        let mut next = self.cfg.clone();
                        ensure!(picker.can_save(&next.studio), "请选择城市或区县");
                        next.studio.manual_weather = !picker.automatic;
                        if !picker.automatic {
                            if let Some((city, point)) = picker.selection() {
                                next.studio.city = city;
                                next.studio.city_point = point;
                            }
                        }
                        if next.studio.city_point.is_none() {
                            next.studio.city_point = places::resolve(&next.studio.city, None)
                                .and_then(|i| places::PLACES[i].point);
                        }
                        next.validate()?;
                        next.save(&self.data)?;
                        self.cfg = next;
                        self.panel.tools.weather.refresh();
                        self.panel.modal = None;
                    }
                }
                self.panel.group_scroll = 0.;
            }
            "task" => {
                let v = if arg.is_empty() {
                    String::new()
                } else {
                    self.cfg
                        .studio
                        .tasks
                        .get(index()?)
                        .context("事项已移除")?
                        .text
                        .clone()
                };
                self.ask(action, "待办事项", "写下要完成的事情，最多 100 个字符。", v);
            }
            "done" | "removeTask" => {
                let tasks = &mut self.cfg.studio.tasks;
                let i = index()?;
                ensure!(i < tasks.len(), "事项已移除");
                if cmd == "done" {
                    tasks[i].done = !tasks[i].done;
                } else {
                    tasks.remove(i);
                }
                self.save()?;
            }
            "taskPage" => {
                self.panel.studio.todos_page = self
                    .panel
                    .studio
                    .todos_page
                    .saturating_add_signed(if arg == "next" { 1 } else { -1 });
            }
            "timer" => self.panel.tools.timer_action(arg, &self.cfg.studio),
            "media" => crate::tools::media_command(arg)?,
            "refreshWeather" => {
                self.panel.tools.position.refresh();
                self.panel.tools.weather.refresh();
            }
            "backup" => return self.backup(true),
            "restore" => return self.backup(false),
            "report" => {
                self.panel.group_scroll = 0.;
                self.panel.modal = Some(("report", String::new()));
            }
            "retry" => {
                self.panel.modal = None;
                let paths = self.panel.files.import.retry.clone();
                self.import_walls(paths, false)?;
            }
            "download" => {
                self.panel.modal = None;
                self.fetch_defaults();
            }
            "onboard" => {
                self.panel.studio.onboarding = index()?;
                self.panel.modal = Some(("welcome", String::new()));
            }
            "start" => {
                self.panel.modal = None;
                if arg == "layout" {
                    self.change_page(1)?;
                } else {
                    self.change_page(0)?;
                }
            }
            "submit" => return self.submit(),
            _ => bail!("操作已失效"),
        }
        Ok(())
    }
}
