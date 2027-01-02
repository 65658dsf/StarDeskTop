#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod accent;
mod apps;
#[cfg(test)]
mod audio;
mod autostart;
mod config;
mod dashboard;
mod desktop_icons;
#[cfg(test)]
mod desktop_test;
#[cfg(test)]
mod desktop_video;
mod display;
#[allow(dead_code)]
mod engine_control;
#[cfg(test)]
mod engine_main;
#[cfg(test)]
mod engine_test;
mod file_drop;
mod frame_clock;
mod gif_canvas;
mod gpu;
mod group_edit;
mod guides;
mod icon_drag;
mod imports;
mod library;
mod media;
mod memory;
mod monitor;
mod mpkg;
mod native;
mod outputs;
mod player;
mod review;
mod scene;
mod shell_menu;
mod shortcuts;
mod studio;
mod tools;
mod update;
mod utility;
mod video;
mod view;
mod wallpaper;
mod workers;
use anyhow::{bail, ensure, Context, Result};
use config::{group_key, group_name, Config, ExitBehavior, GROUP_PAGE, WIDGETS};
use gpu::{Gpu, Screen};
use media::Background;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};
use view::{Hit, Ui};
use wallpaper::{Engine, Wall};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::*,
        Media::MediaFoundation::*,
        System::{
            Com::*,
            Ole::{OleInitialize, OleUninitialize},
            WinRT::*,
        },
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

struct Thumbnails {
    requests: mpsc::SyncSender<(String, PathBuf)>,
    results: mpsc::Receiver<(String, Option<gpu::Pixels>)>,
    requested: HashSet<String>,
}
impl Thumbnails {
    fn new(hwnd: HWND, workers: &mut workers::Workers) -> Self {
        let main = hwnd.0 as usize;
        let (requests, jobs) = mpsc::sync_channel::<(String, PathBuf)>(24);
        let (tx, results) = mpsc::sync_channel(2);
        workers.spawn(move |closing| unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
            let mut gpu = None;
            loop {
                let (id, path) = match jobs.recv_timeout(Duration::from_secs(4)) {
                    Ok(job) => job,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        gpu = None;
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                if closing.requested() {
                    break;
                }
                let result = match wallpaper::extension(&path).as_str() {
                    "mp4" | "mov" | "webm" | "m4v" | "ogv" => media::video_cover(&path, &mut gpu),
                    _ => media::thumbnail(&path),
                };
                if tx.send((id, result.ok())).is_err() {
                    break;
                }
                wake(main);
            }
            drop(gpu);
            CoUninitialize();
        });
        Self {
            requests,
            results,
            requested: HashSet::new(),
        }
    }
}

struct WidgetDrag {
    hwnd: HWND,
    start: POINT,
    bounds: RECT,
    edges: native::Edges,
    click: Option<Hit>,
    guides: Option<guides::Guides>,
    old_size: Option<(i32, i32)>,
    old_page: Option<usize>,
}

struct Desk {
    data: PathBuf,
    defaults: PathBuf,
    cfg: Config,
    autostart: autostart::Controller,
    updates: update::Controller,
    engine: Engine,
    catalog: wallpaper::Catalog,
    starting: Option<wallpaper::Startup>,
    shell_menu: Option<shell_menu::Pending>,
    importing: Option<mpsc::Receiver<imports::Message>>,
    fetching_defaults: Option<mpsc::Receiver<update::media::Event>>,
    walls: Vec<Wall>,
    entries: Vec<apps::Entry>,
    main: Screen,
    widgets: BTreeMap<String, Screen>,
    desktop_icons: Option<desktop_icons::DesktopIcons>,
    player: Option<player::Player>,
    outputs: outputs::Outputs,
    live: Option<Background>,
    preview: Option<Background>,
    fallback: Background,
    panel: Ui,
    utilities: utility::Controller,
    editor: Option<native::Editor>,
    note_due: Option<Instant>,
    group_editor: Option<group_edit::GroupEditor>,
    drag_preview: Option<Screen>,
    pointer_dirty: HashSet<usize>,
    pressed: Option<(Hit, [f32; 2])>,
    paused: bool,
    hidden: bool,
    in_tray: bool,
    exit_from_tray: bool,
    acrylic: bool,
    visible: bool,
    dirty: bool,
    widget_dirty: bool,
    sensor: monitor::Monitor,
    scheduler: studio::Scheduler,
    ticks: u64,
    cursor: Option<WidgetDrag>,
    frame_clock: frame_clock::FrameClock,
    glass_after: Instant,
    motion_interval: Duration,
    desktop_stamp: Vec<(PathBuf, Option<std::time::SystemTime>)>,
    icons: Option<mpsc::Receiver<Vec<apps::Entry>>>,
    thumbs: Thumbnails,
    hover: Option<library::Hover>,
    last_clock: Instant,
    // Keep the graphics device alive until all UI caches and child windows
    // are gone. All channels above must disconnect before workers are joined.
    accent: accent::Accent,
    workers: workers::Workers,
    gpu: Gpu,
}
impl Drop for Desk {
    fn drop(&mut self) {
        self.utilities.shutdown(&self.data);
        self.workers.stop();
        if let Some(player) = self.player.as_mut() {
            player.request_stop();
        }
        self.outputs.clear();
        let _ = self.flush_note();
        self.editor = None;
        self.cursor = None;
        // Explorer shares input queues with our child windows. Do not keep
        // any of them alive across icon restoration or a blocking join.
        for widget in self.widgets.values_mut() {
            widget.close_window();
        }
        self.drag_preview = None;
        self.group_editor = None;
        if self.in_tray {
            native::tray(self.main.hwnd, false);
        }
        if !cfg!(test) {
            shortcuts::clear(self.main.hwnd);
        }
        self.main.close_window();
        self.desktop_icons.take();
        self.accent.begin_shutdown();
    }
}
fn wake(main: usize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(main as _)), native::WAKE, WPARAM(0), LPARAM(0));
    }
}
impl Desk {
    fn new() -> Result<Self> {
        let data = config::data_dir()?;
        let defaults = if cfg!(any(test, debug_assertions)) {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui")
        } else {
            imports::folder(&data)?.join("Default")
        };
        let first_run = !cfg!(test) && !data.join("settings.json").exists();
        let (mut cfg, recovery) = Config::recover(&data)?;
        if !dashboard::valid(&cfg.custom_layout) {
            cfg.custom_layout.clear();
        }
        apps::upgrade_groups(&mut cfg);
        // Only resolve the last wallpaper synchronously. Workshop discovery and
        // other imports must not delay creation of the manager window.
        let engine = Engine::default();
        let initial: Vec<_> = cfg
            .imports
            .iter()
            .filter(|p| {
                cfg!(test)
                    || cfg.current.as_ref().is_some_and(|id| {
                        wallpaper::key(p) == *id
                            || (p
                                .file_name()
                                .is_some_and(|n| n.eq_ignore_ascii_case("project.json"))
                                && p.parent()
                                    .is_some_and(|d| id.starts_with(&wallpaper::key(d))))
                    })
            })
            .cloned()
            .collect();
        let walls = engine.catalogue(&defaults, &initial);
        let hwnd = native::main_window()?;
        let acrylic = native::acrylic(hwnd, cfg.glass);
        let gpu = Gpu::new()?;
        let mut main = Screen::manager(&gpu, hwnd)?;
        main.drops = file_drop::Registration::new(hwnd).ok();
        let fallback = Background::open(&gpu, None)?;
        let mut workers = workers::Workers::default();
        let mut d = Self {
            accent: accent::Accent::new(&data),
            desktop_icons: (!cfg!(test)).then(|| desktop_icons::DesktopIcons::new(&data)),
            data,
            catalog: wallpaper::Catalog::new(hwnd.0 as usize, defaults.clone()),
            defaults,
            cfg,
            autostart: autostart::Controller::default(),
            updates: update::Controller::default(),
            engine,
            starting: None,
            shell_menu: None,
            importing: None,
            fetching_defaults: None,
            walls,
            entries: vec![],
            gpu,
            main,
            live: None,
            preview: None,
            fallback,
            player: None,
            outputs: outputs::Outputs {
                devices: display::displays(),
                ..Default::default()
            },
            widgets: BTreeMap::new(),
            panel: Ui::new(),
            utilities: utility::Controller::default(),
            editor: None,
            note_due: None,
            group_editor: None,
            drag_preview: None,
            pointer_dirty: HashSet::new(),
            pressed: None,
            paused: false,
            hidden: false,
            acrylic,
            exit_from_tray: false,
            in_tray: !cfg!(test) && native::tray(hwnd, true),
            visible: true,
            dirty: true,
            widget_dirty: true,
            sensor: monitor::Monitor::new(hwnd),
            scheduler: Default::default(),
            ticks: 0,
            cursor: None,
            frame_clock: frame_clock::FrameClock::new(),
            glass_after: Instant::now(),
            motion_interval: native::motion_interval(hwnd),
            desktop_stamp: vec![],
            icons: None,
            thumbs: Thumbnails::new(hwnd, &mut workers),
            workers,
            hover: None,
            last_clock: Instant::now(),
        };
        if d.main.drops.is_none() {
            d.toast("未能启用从资源管理器拖入文件", true);
        }
        if let Err(e) = d.accent.restore() {
            d.cfg.system_accent = false;
            d.toast(&format!("无法恢复 Windows 主题色 · {e}"), true);
        }
        if let Some(w) = d
            .walls
            .iter()
            .find(|w| {
                Some(&w.id) == d.cfg.current.as_ref() && matches!(w.kind, "image" | "video" | "gif")
            })
            .cloned()
        {
            if let Err(e) = d.play_local(&w) {
                d.toast(&format!("{e:#}"), true);
            }
        } else if let Err(e) = player::Player::release_orphan(&d.data) {
            d.toast(&format!("{e:#}"), true);
        }
        if let Err(e) = d.sync_preview() {
            d.toast(&e.to_string(), true);
        }
        if !cfg!(test) {
            d.catalog.request(&d.cfg, true);
        } else {
            d.release_disconnected();
        }
        d.scan();
        if let Err(e) = d.widget_sync() {
            d.toast(&e.to_string(), true);
        }
        d.configure_keys();
        if let Err(e) = d.configure_utilities(d.cfg.utilities) {
            d.cfg.utilities.clipboard = false;
            d.cfg.utilities.snip = false;
            d.utilities.shutdown(&d.data);
            let _ = shortcuts::register_tools(hwnd, &d.cfg.studio, d.cfg.utilities);
            d.utility_notice(&format!("剪贴板与截图初始化失败 · {e:#}"), true);
        }
        if first_run && !d.cfg.studio.welcomed {
            d.panel.modal = Some(("welcome", String::new()));
            d.cfg.studio.welcomed = true;
            if let Err(e) = d.save() {
                d.toast(&e.to_string(), true);
            }
        }
        if let Some(message) = recovery {
            d.toast(&message, true);
        }
        Ok(d)
    }
    fn fetch_defaults(&mut self) {
        if self.fetching_defaults.is_some() {
            return;
        }
        let root = self.defaults.clone();
        let source = self.cfg.update_source;
        let hwnd = self.main.hwnd.0 as usize;
        let (tx, rx) = mpsc::channel();
        self.fetching_defaults = Some(rx);
        self.panel.files.download = library::Progress::starting();
        self.toast("正在下载默认壁纸，可继续导入自己的壁纸", false);
        std::thread::spawn(move || {
            let result = update::media::download(&root, source, |event| {
                if tx.send(event).is_ok() {
                    wake(hwnd);
                }
            });
            if tx.send(update::media::Event::Done(result)).is_ok() {
                wake(hwnd);
            }
        });
    }
    fn collect_defaults(&mut self) {
        let Some(receiver) = &self.fetching_defaults else {
            return;
        };
        use update::media::Event;
        let progress = &mut self.panel.files.download;
        let mut changed = false;
        let result = loop {
            match receiver.try_recv() {
                Ok(Event::Progress {
                    completed,
                    total,
                    failure,
                }) => {
                    self.dirty = true;
                    progress.completed = completed;
                    progress.total = total;
                    if let Some(err) = failure {
                        progress.errors.push(err);
                    } else {
                        changed = true;
                        progress.added += 1;
                    }
                }
                Ok(Event::Done(result)) => break Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Some(Err(anyhow::anyhow!("下载中断")))
                }
                Err(mpsc::TryRecvError::Empty) => break None,
            }
        };
        if changed {
            wallpaper::refresh_defaults(&mut self.walls, &self.defaults);
            self.panel.files.reconcile(&self.walls);
            let _ = self.sync_preview();
        }
        if let Some(result) = result {
            self.fetching_defaults = None;
            let progress = &mut self.panel.files.download;
            progress.running = false;
            match result {
                Ok(0) => self.toast("默认壁纸已齐全", false),
                Ok(_) => self.toast("默认壁纸下载完成", false),
                Err(e) => {
                    if progress.errors.is_empty() {
                        progress.errors.push(e.to_string());
                    }
                    self.toast("部分默认壁纸未下载，点击进度查看并重试", true);
                }
            }
        }
    }
    fn toast(&mut self, text: &str, _error: bool) {
        self.panel.toast = Some((text.into(), Instant::now()));
        self.dirty = true;
    }
    fn save(&self) -> Result<()> {
        self.cfg.save(&self.data)
    }
    fn system_id(&self) -> Option<String> {
        let id = self.engine.current.as_ref().map(|p| wallpaper::key(p));
        self.walls
            .iter()
            .find(|w| {
                id.as_deref() == Some(&w.id)
                    || w.project
                        .as_ref()
                        .is_some_and(|p| Some(wallpaper::key(p)) == id)
            })
            .or_else(|| self.walls.iter().find(|w| w.source == "system"))
            .map(|w| w.id.clone())
    }
    fn current(&self) -> Option<String> {
        self.cfg
            .current
            .clone()
            .filter(|_| self.player.is_some())
            .or_else(|| self.system_id())
    }

    fn scan(&mut self) {
        self.desktop_stamp = apps::desktop_stamp();
        let cfg = self.cfg.clone();
        let (tx, rx) = mpsc::channel();
        let hwnd = self.main.hwnd.0 as usize;
        self.workers.spawn(move |closing| unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                return;
            }
            let items = apps::scan(&cfg, closing);
            CoUninitialize();
            if tx.send(items).is_ok() {
                wake(hwnd);
            }
        });
        self.icons = Some(rx);
    }
    // Only visible wallpaper cards produce jobs, even for huge libraries.
    fn request_thumbs(&mut self) {
        let Some(hits) = self.panel.hits.get(&(self.main.hwnd.0 as usize)) else {
            return;
        };
        for hit in hits.iter() {
            let id = match hit.name {
                "select" => hit.id.as_str(),
                "studio" => match hit.id.split_once('|') {
                    Some(("choose", id)) if !id.is_empty() => id,
                    Some(("template", "work")) => "wind",
                    Some(("template", "game")) => "city",
                    Some(("template", "night")) => "moon",
                    Some(("use", index)) => {
                        let Some(id) = index
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| self.cfg.studio.profiles.get(i))
                            .and_then(|p| p.desktop.wallpaper.as_deref())
                        else {
                            continue;
                        };
                        id
                    }
                    _ => continue,
                },
                _ => continue,
            };
            if self.gpu.images.contains_key(id) || self.thumbs.requested.contains(id) {
                continue;
            }
            let Some(wall) = self.walls.iter().find(|w| w.id == id) else {
                continue;
            };
            let path = wall
                .preview
                .as_ref()
                .or_else(|| matches!(wall.kind, "image" | "gif" | "video").then_some(&wall.file));
            if let Some(path) = path {
                if self
                    .thumbs
                    .requests
                    .try_send((id.to_owned(), path.clone()))
                    .is_err()
                {
                    break;
                }
            }
            self.thumbs.requested.insert(id.to_owned());
        }
    }
    fn regroup(&mut self) {
        for e in &mut self.entries {
            e.group = self.cfg.assignments.get(&e.id).unwrap_or(&e.auto).clone();
        }
        self.dirty = true;
        self.widget_dirty = true;
        self.panel.group_pages.retain(|name, page| {
            let count = self.entries.iter().filter(|e| e.group == *name).count();
            let key = group_key(name);
            let capacity = self.widgets.get(&key).map_or(GROUP_PAGE, |s| {
                self.cfg.group_capacity(&key, s.width, s.height, count)
            });
            *page = (*page).min(count.div_ceil(capacity).saturating_sub(1));
            self.cfg.pinned(name)
        });
    }
    fn collect(&mut self) {
        if self.note_due.is_some_and(|t| Instant::now() >= t) {
            if let Err(err) = self.flush_note() {
                self.note_due = Some(Instant::now() + Duration::from_secs(5));
                self.toast(&format!("便签未保存，稍后重试 · {err}"), true);
            }
        }
        self.collect_defaults();
        if let Some((engine, mut walls)) = self.catalog.collect() {
            if self.live.is_none() && engine.current != self.engine.current {
                self.paused = false;
            }
            self.engine = engine;
            wallpaper::refresh_defaults(&mut walls, &self.defaults);
            self.walls = walls;
            if let Err(e) = self.sync_outputs() {
                self.toast(&format!("副屏无法启动 · {e}"), true);
            }
            self.release_disconnected();
            self.panel.files.reconcile(&self.walls);
            self.thumbs.requested.clear();
            if self
                .panel
                .selection
                .as_ref()
                .is_some_and(|id| !self.walls.iter().any(|w| w.id == *id))
            {
                self.panel.selection = None;
            }
            if let Err(e) = self.sync_preview() {
                self.toast(&e.to_string(), true);
            }
        }
        if !cfg!(test) && self.cfg.auto_update_check && self.updates.due() {
            self.updates.start(
                self.main.hwnd.0 as usize,
                self.cfg.update_source,
                None,
                if self.cfg.auto_install_updates {
                    update::Intent::Automatic
                } else {
                    update::Intent::CheckOnly
                },
            );
        }
        if self.updates.collect() {
            self.dirty = true;
            if !self.updates.installing() && self.panel.modal.is_none() && self.visible {
                match self.updates.state {
                    update::State::Available => {
                        self.toast("发现新版本，可在「设置 → 软件更新」下载", false)
                    }
                    update::State::Ready(_) => {
                        self.toast("更新包已校验，可在「软件更新」中安装", false)
                    }
                    _ => {}
                }
            }
        }
        if self.updates.installing() {
            self.updates.advance(
                self.main.hwnd.0 as usize,
                self.cfg.update_source,
                &self.data,
            );
        }
        if let Some(result) = self.autostart.collect() {
            self.dirty = true;
            match result {
                Ok(autostart::Request::Check) => {}
                Ok(autostart::Request::Change(level)) => {
                    if let Some(level) = level {
                        self.cfg.startup_level = level;
                    }
                    if self.save().is_err() {
                        self.toast("启动任务已更新，权限偏好未能保存", true);
                    } else if level.is_some() {
                        self.toast("已开启开机自启动，下次登录时生效", false);
                    } else {
                        self.toast("已关闭开机自启动", false);
                    }
                }
                Err(e) => self.toast(&e.to_string(), true),
            }
        }
        while let Some(rx) = &self.importing {
            match rx.try_recv() {
                Ok(imports::Message::Progress { completed, total }) => {
                    self.panel.files.import.completed = completed;
                    self.panel.files.import.total = total;
                    self.dirty = true;
                }
                Ok(imports::Message::Done(batch)) => {
                    self.panel.files.import.running = false;
                    self.importing = None;
                    if let Err(e) = self.finish_import(batch) {
                        self.toast(&format!("{e:#}"), true);
                    }
                    break;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.importing = None;
                    self.panel.files.import.running = false;
                    self.panel.files.import.errors.push("壁纸导入已中断".into());
                    self.toast("壁纸导入已中断", true);
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if let Some(rx) = &self.shell_menu {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                result => {
                    self.shell_menu = None;
                    match result {
                        Ok(Ok(shell_menu::Outcome::Rescan)) => self.scan(),
                        Ok(Ok(shell_menu::Outcome::Renamed { from, to })) => {
                            apps::relocate(&mut self.cfg, &from, &to);
                            if let Err(e) = self.save() {
                                self.toast(&format!("分组未保存 · {e}"), true);
                            }
                            self.scan();
                        }
                        Ok(Ok(shell_menu::Outcome::Dismissed)) => {}
                        Ok(Ok(shell_menu::Outcome::Wallpaper { action, id })) => {
                            // The library can refresh while the popup is open. Never
                            // dispatch a command by card position or current preview.
                            if self.panel.modal.is_none()
                                && self.walls.iter().any(|wall| {
                                    wall.id == id
                                        && (action != "forgetWall" || wall.source == "import")
                                })
                            {
                                let hit = Hit {
                                    name: action,
                                    id,
                                    ..Default::default()
                                };
                                if let Err(e) = self.action(self.main.hwnd, hit) {
                                    self.toast(&format!("{e:#}"), true);
                                }
                            }
                        }
                        Ok(Err(e)) => self.toast(&format!("{e:#}"), true),
                        Err(_) => self.toast("右键菜单已中断", true),
                    }
                }
            }
        }
        if let Some(rx) = &self.icons {
            if let Ok(items) = rx.try_recv() {
                self.entries = items;
                self.icons = None;
                let upgrading = self.cfg.widgets.iter().any(|w| w == "apps");
                apps::restore_widget(&mut self.cfg, &self.entries);
                self.regroup();
                if let Err(e) =
                    self.widget_sync()
                        .and_then(|_| if upgrading { self.save() } else { Ok(()) })
                {
                    self.toast(&e.to_string(), true);
                }
            }
        }
        while let Ok((id, result)) = self.thumbs.results.try_recv() {
            // Leave unreadable items in the set until the next refresh.
            if let Some(pixels) = result {
                // A selected scene may already have a sharper thumbnail from the GPU.
                if self.gpu.images.contains_key(&id)
                    || self.gpu.add_bitmap(id.clone(), &pixels).is_ok()
                {
                    self.thumbs.requested.remove(&id);
                }
            }
            self.dirty = true;
        }
    }
    fn widget_sync(&mut self) -> Result<()> {
        let counts: BTreeMap<&str, usize> =
            self.entries.iter().fold(BTreeMap::new(), |mut map, e| {
                *map.entry(e.group.as_str()).or_default() += 1;
                map
            });
        self.widgets.retain(|key, view| {
            let valid = self.cfg.widgets.contains(key)
                && unsafe { IsWindow(Some(view.hwnd)).as_bool() }
                && group_name(key).is_none_or(|name| {
                    let n = counts.get(name).copied().unwrap_or_default();
                    self.cfg.collapsed.contains(key)
                        || self.cfg.sizes.contains_key(key)
                        || (view.height - config::group_height(n) as f32).abs() < 1.
                });
            if !valid {
                self.panel.hits.remove(&(view.hwnd.0 as usize));
            }
            valid
        });
        let mut occupied: Vec<_> = self
            .widgets
            .values()
            .filter_map(|s| native::bounds(s.hwnd).ok())
            .collect();
        let mut keys = self.cfg.widgets.clone();
        let mut drop_failed = false;
        keys.sort_by_key(|k| (!self.cfg.positions.contains_key(k), group_name(k).is_some()));
        for key in keys {
            if self.widgets.contains_key(&key) {
                continue;
            }
            let mut count = 0;
            if let Some(group) = group_name(&key) {
                if !self.valid_group(group) || (self.icons.is_some() && self.entries.is_empty()) {
                    continue;
                }
                count = counts.get(group).copied().unwrap_or_default();
            }
            let Some(rect) = native::widget_bounds(&key, &self.cfg, count, &occupied) else {
                continue;
            };
            let h = native::layer(&key, &self.cfg, Some(rect))?;
            let mut view = Screen::new(&self.gpu, h).inspect_err(|_| unsafe {
                let _ = DestroyWindow(h);
            })?;
            if group_name(&key).is_some() || key == "custom" {
                view.drops = file_drop::Registration::new(h).ok();
                drop_failed |= view.drops.is_none();
            }
            self.cfg
                .positions
                .insert(key.clone(), (rect.left, rect.top));
            occupied.push(rect);
            self.widgets.insert(key, view);
        }
        if drop_failed {
            self.toast("未能为组件启用外部文件拖放", true);
        }
        for (key, v) in &self.widgets {
            unsafe {
                SetWindowLongPtrW(
                    v.hwnd,
                    GWLP_USERDATA,
                    ((!self.cfg.locked || self.panel.studio.editing)
                        && !self.cfg.collapsed.contains(key))
                    .into(),
                );
                let _ = SetLayeredWindowAttributes(
                    v.hwnd,
                    COLORREF(0),
                    self.cfg.studio.style(key).alpha(self.cfg.opacity),
                    LWA_ALPHA,
                );
                let _ = ShowWindow(
                    v.hwnd,
                    if self.hidden || v.awaiting_first_frame() {
                        SW_HIDE
                    } else {
                        SW_SHOWNOACTIVATE
                    },
                );
            }
        }
        self.widget_dirty = true;
        if let Err(e) = self.sync_icons() {
            self.toast(&e.to_string(), true);
        }
        Ok(())
    }
    fn sync_icons(&mut self) -> Result<()> {
        let active = !self.hidden && self.widgets.keys().any(|k| group_name(k).is_some());
        if let Some(controller) = self.desktop_icons.as_mut() {
            controller.sync(self.cfg.desktop_icons.requested(active))?;
        }
        Ok(())
    }

    fn sync_preview(&mut self) -> Result<()> {
        let id = self.panel.selection.clone().or_else(|| self.current());
        self.dirty = true;
        self.widget_dirty = true;
        if self
            .live
            .as_ref()
            .is_some_and(|b| Some(&b.id) == id.as_ref())
        {
            self.preview = None;
            return Ok(());
        }
        let wall = self.walls.iter().find(|w| Some(&w.id) == id.as_ref());
        if self
            .preview
            .as_ref()
            .is_some_and(|b| b.id == id.as_deref().unwrap_or(""))
        {
            return Ok(());
        }
        // The existing texture remains usable if a new file cannot be decoded.
        if let Some(old) = &mut self.preview {
            old.release_decoder();
        }
        self.preview = wall
            .map(|w| Background::open(&self.gpu, Some(w)))
            .transpose()?;
        if let Some(bg) = &self.preview {
            if matches!(
                bg.scene_preview,
                Some(media::ScenePreview::Video | media::ScenePreview::Image)
            ) && bg.tex.w > 1
            {
                // Copy just one small mip on selection, never a full frame per tick.
                let mip = bg
                    .tex
                    .w
                    .max(bg.tex.h)
                    .div_ceil(480)
                    .next_power_of_two()
                    .ilog2();
                if let Ok(pixels) = self.gpu.readback(&bg.tex.tex, mip) {
                    let _ = self.gpu.add_bitmap(bg.id.clone(), &pixels);
                }
            }
        }
        Ok(())
    }
    fn output(&self) -> display::Output {
        display::Output {
            mode: self.cfg.studio.screens.mode,
            device: None,
            power: self.cfg.studio.power,
        }
    }
    fn play_local(&mut self, wall: &Wall) -> Result<()> {
        ensure!(wall.file.is_file(), "壁纸已移动或删除");
        // If a secondary fails to open, keep the current primary process and
        // its playback position. No previous player is retired until all
        // replacements have been prepared successfully.
        let extra = self.prepare_outputs(true)?;
        let output = self.output();
        // Changing only a layout or policy shouldn't interrupt the media.
        if let Some(p) = self.player.as_mut().filter(|p| p.matches(wall, &output)) {
            p.set_mode(output.mode)?;
            p.command(output.power.command());
            p.command(if self.cfg.muted { b'm' } else { b's' });
            if let Some(bg) = self.live.as_mut() {
                bg.id.clone_from(&wall.id);
            }
        } else {
            let mut bg = if self.preview.as_ref().is_some_and(|b| b.id == wall.id) {
                self.preview.take().unwrap()
            } else {
                Background::open(&self.gpu, Some(wall))?
            };
            // Keep the current player and cache alive until its replacement
            // has opened the media and accepted its initial frame.
            let mut player = player::Player::start(
                &self.data,
                wall,
                self.cfg.muted,
                wall.kind == "video",
                &output,
            )?;
            bg.pause(player.paused);
            if player.preparing() {
                bg.prepare_cache()?;
            }
            player.frame(&self.gpu, &bg)?;
            self.paused = player.paused;
            self.player = Some(player);
            self.live = Some(bg);
        }
        self.cfg.current = Some(wall.id.clone());
        self.scheduler.last = Some(Instant::now());
        self.cfg.studio.remember(&wall.id);
        self.panel.files.invalidate();
        self.panel.selection = None;
        self.preview = None;
        if self.cfg.studio.screens.mode == config::DisplayMode::Separate {
            if let Some(d) = self.outputs.devices.first() {
                self.cfg
                    .studio
                    .screens
                    .assignments
                    .insert(d.id.clone(), wall.id.clone());
            }
        }
        self.install_outputs(extra);
        self.outputs.command(if self.paused { b'p' } else { b'r' });
        Ok(())
    }
    fn apply(&mut self, id: &str) -> Result<()> {
        let wall = self
            .walls
            .iter()
            .find(|w| w.id == id)
            .context("请刷新壁纸库")?
            .clone();
        if matches!(wall.kind, "web" | "scene") {
            ensure!(self.cfg.extension, "请在设置中打开 Wallpaper Engine 扩展");
            if let Some(starting) = &mut self.starting {
                starting.id = wall.id;
                self.toast("正在启动 Wallpaper Engine…", false);
                return Ok(());
            }
            if !cfg!(test) {
                self.engine = Engine::find();
            }
            if self.engine.running.is_none() {
                self.starting = Some(self.engine.start(wall.id)?);
                self.toast("正在启动 Wallpaper Engine…", false);
                return Ok(());
            }
            return self.open_external(&wall);
        } else {
            self.starting = None;
            self.play_local(&wall)?;
            if matches!(wall.source, "engine" | "workshop") {
                let local = wall.project.as_ref().unwrap_or(&wall.file);
                if !self.cfg.imports.contains(local) {
                    self.cfg.imports.push(local.clone());
                }
            }
            self.toast(
                if wall.kind == "video" {
                    "正在直接播放原视频"
                } else {
                    "已应用到桌面"
                },
                false,
            );
        }
        self.dirty = true;
        self.save()
    }
    fn open_external(&mut self, wall: &Wall) -> Result<()> {
        self.engine.send("openWallpaper", Some(wall))?;
        self.cfg.studio.playlist.mode = config::Rotation::Off;
        self.cfg.studio.remember(&wall.id);
        self.panel.files.invalidate();
        self.outputs.clear();
        self.live = None;
        self.player = None;
        self.cfg.current = None;
        self.engine.current = Some(wall.file.clone());
        self.panel.selection = None;
        self.paused = false;
        self.toast("已发送到 Wallpaper Engine", false);
        self.save()?;
        self.sync_preview()
    }
    fn check_startup(&mut self) -> Result<()> {
        if let Some(task) = self.starting.take() {
            if !self.cfg.extension {
                return Ok(());
            }
            if let Some(engine) = task.poll()? {
                let wall = self
                    .walls
                    .iter()
                    .find(|w| w.id == task.id)
                    .context("所选项目已移除")?
                    .clone();
                self.engine = engine;
                self.open_external(&wall)?;
            } else {
                self.starting = Some(task);
                self.toast("正在启动 Wallpaper Engine…", false);
            }
        }
        Ok(())
    }
    fn reset(&mut self) -> Result<()> {
        self.starting = None;
        self.outputs.clear();
        self.cfg.studio.playlist.mode = config::Rotation::Off;
        self.player = None;
        self.live = None;
        self.paused = false;
        self.panel.selection = None;
        self.cfg.current = None;
        self.save()?;
        self.sync_preview()
    }
    fn reload(&mut self) -> Result<()> {
        self.catalog.request(&self.cfg, true);
        self.panel.files.invalidate();
        if !self.cfg.extension {
            self.engine = Engine::default();
            self.walls
                .retain(|w| !matches!(w.source, "workshop" | "engine"));
        }
        self.panel.selection = None;
        self.dirty = true;
        self.sync_preview()
    }
    fn add_walls(&mut self, dir: bool) -> Result<()> {
        ensure!(self.importing.is_none(), "正在复制壁纸，请稍候");
        let files = native::pick(self.main.hwnd, false, dir)?;
        self.import_walls(files, dir)
    }
    fn import_walls(&mut self, mut files: Vec<PathBuf>, dir: bool) -> Result<()> {
        if files.is_empty() {
            return Ok(());
        }
        ensure!(self.importing.is_none(), "正在复制壁纸，请稍候");
        if dir {
            for p in &mut files {
                p.push("project.json");
            }
        }
        let total = files.len();
        self.importing = Some(imports::start(
            imports::folder(&self.data)?,
            files,
            self.main.hwnd.0 as usize,
            self.gpu.device.clone(),
            &mut self.workers,
        )?);
        self.panel.files.import = library::Progress::starting();
        self.panel.files.import.total = total;
        self.toast("正在导入壁纸到 Wallpapers…", false);
        Ok(())
    }
    fn finish_import(&mut self, batch: imports::Batch) -> Result<()> {
        let mut first = None;
        let mut added = 0;
        let mut stored_walls = Vec::new();
        let mut next = self.cfg.clone();
        for (path, result) in batch {
            match result {
                Ok(stored) => {
                    if stored.register(&mut next) {
                        added += 1
                    }
                    first.get_or_insert(stored.wall.id.clone());
                    stored_walls.push(stored.wall);
                }
                Err(e) => {
                    self.panel.files.import.errors.push(format!(
                        "{} · {e:#}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ));
                    self.panel.files.import.retry.push(path);
                }
            }
        }
        self.panel.files.import.added = added;
        self.panel.files.invalidate();
        if let Some(id) = first {
            if next.current != self.cfg.current && self.player.is_some() {
                let copy = stored_walls
                    .iter()
                    .find(|w| Some(&w.id) == next.current.as_ref())
                    .context("找不到已导入的当前壁纸")?;
                let paused = self.paused;
                self.play_local(copy)?;
                if paused {
                    self.set_paused(true);
                }
            }
            next.save(&self.data)?;
            self.cfg = next;
            let mut seen: HashSet<_> = self.walls.iter().map(|item| item.id.clone()).collect();
            stored_walls.retain(|item| seen.insert(item.id.clone()));
            self.walls.splice(0..0, stored_walls.into_iter().rev());
            self.sync_outputs()?;
            if self.catalog.busy {
                self.catalog.request(&self.cfg, true);
            }
            self.panel.jump(0);
            self.panel.selection = Some(id);
            self.sync_preview()?;
            if added == 0 {
                self.toast("这张壁纸已保存在 Wallpapers", false);
            } else {
                self.toast(
                    &format!("已导入 {added} 张壁纸，副本保存在 Wallpapers"),
                    false,
                );
            }
        }
        let report = &self.panel.files.import;
        if !report.errors.is_empty() || report.total > 1 {
            self.toast(
                &format!(
                    "新增 {added} · 复用 {} · 失败 {}，点击进度查看详情",
                    report.reused(),
                    report.errors.len()
                ),
                !report.errors.is_empty(),
            );
        }
        Ok(())
    }
    fn valid_group(&self, name: &str) -> bool {
        apps::has_group(&self.cfg, name)
    }
    fn toggle_widget(&mut self, key: &str) -> Result<()> {
        let old = self.cfg.clone();
        let hidden = self.hidden;
        self.cfg.checkpoint();
        if self.cfg.widgets.iter().any(|k| k == key) {
            self.cfg.widgets.retain(|k| k != key);
            if let Some(group) = group_name(key) {
                self.panel.group_pages.remove(group);
            }
        } else {
            self.cfg.widgets.push(key.to_owned());
            self.hidden = false;
        }
        if let Err(error) = self.widget_sync().and_then(|_| self.save()) {
            self.cfg = old;
            self.hidden = hidden;
            let _ = self.widget_sync();
            return Err(error);
        }
        Ok(())
    }
    fn collapse_widget(&mut self, key: &str) -> Result<()> {
        let hwnd = self.widgets.get(key).context("组件已关闭")?.hwnd;
        let count = group_name(key).map_or(0, |name| {
            self.entries.iter().filter(|e| e.group == name).count()
        });
        let mut cfg = self.cfg.clone();
        cfg.checkpoint();
        if !cfg.collapsed.remove(key) {
            cfg.collapsed.insert(key.into());
        }
        let rect = native::widget_bounds(key, &cfg, count, &[]).context("组件已移除")?;
        let old = native::bounds(hwnd)?;
        let radius = cfg.studio.style(key).radius();
        native::resize_widget(hwnd, rect, radius)?;
        cfg.positions.insert(key.into(), (rect.left, rect.top));
        cfg.save(&self.data).inspect_err(|_| {
            let _ = native::resize_widget(hwnd, old, radius);
        })?;
        self.cfg = cfg;
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                ((!self.cfg.locked || self.panel.studio.editing)
                    && !self.cfg.collapsed.contains(key))
                .into(),
            );
        }
        self.panel.hits.remove(&(hwnd.0 as usize));
        self.widget_dirty = true;
        Ok(())
    }
    fn step_group(&mut self, name: &str, step: i32) {
        let key = group_key(name);
        if self.cfg.collapsed.contains(&key) {
            return;
        }
        let count = self.entries.iter().filter(|e| e.group == name).count();
        let capacity = self.widgets.get(&key).map_or(GROUP_PAGE, |s| {
            config::group_grid(s.width, s.height, count).1
        });
        let max = count.div_ceil(capacity).saturating_sub(1);
        let page = self.panel.group_pages.entry(name.to_owned()).or_default();
        *page = page.saturating_add_signed(step as isize).min(max);
        self.widget_dirty = true;
    }
    fn app_action(&mut self, cmd: &str, id: &str, group: &str) -> Result<()> {
        match cmd {
            "addFiles" | "addFolder" => {
                ensure!(group.is_empty() || self.valid_group(group), "分组无效");
                let files = native::pick(self.main.hwnd, true, cmd == "addFolder")?;
                if files.is_empty() {
                    return Ok(());
                }
                for p in files {
                    let id = wallpaper::key(&p);
                    if !self.entries.iter().any(|e| e.id == id) && !self.cfg.additions.contains(&p)
                    {
                        self.cfg.additions.push(p)
                    }
                    if !group.is_empty() {
                        self.cfg.assignments.insert(id, group.into());
                    }
                }
            }
            "group" => {
                let name = group.trim();
                group_edit::validate(&self.cfg, None, name)?;
                self.cfg.groups.push(name.into());
            }
            "deleteGroup" => {
                ensure!(
                    self.cfg.groups.iter().any(|n| n == group),
                    "只能删除自建分组"
                );
                self.cfg.checkpoint_groups();
                let key = group_key(group);
                self.cfg.widgets.retain(|k| k != &key);
                self.cfg.custom_layout.retain(|tile| tile.key != key);
                self.cfg.positions.remove(&key);
                self.cfg.sizes.remove(&key);
                self.cfg.collapsed.remove(&key);
                self.cfg.groups.retain(|n| n != group);
                self.cfg.group_styles.remove(group);
                self.cfg.assignments.retain(|_, v| v != group);
            }
            "assign" => {
                ensure!(self.entries.iter().any(|e| e.id == id), "找不到这个图标");
                if group.is_empty() {
                    self.cfg.assignments.remove(id);
                } else {
                    ensure!(self.valid_group(group), "找不到这个分组");
                    self.cfg.assignments.insert(id.into(), group.into());
                }
            }
            "forget" => {
                self.cfg.additions.retain(|p| wallpaper::key(p) != id);
                self.cfg.assignments.remove(id);
            }
            "rescan" => {}
            _ => bail!("未知的分组操作"),
        }
        self.regroup();
        self.widget_sync()?;
        self.save()?;
        if matches!(cmd, "rescan" | "addFiles" | "addFolder" | "forget") {
            self.scan();
        }
        Ok(())
    }

    fn change_page(&mut self, page: usize) -> Result<()> {
        if !view::page_enabled(page, &self.cfg) {
            return Ok(());
        }
        if page == view::SETTINGS {
            self.autostart
                .begin(self.main.hwnd, autostart::Request::Check);
        }
        self.end_edit()?;
        self.dirty = true;
        let selected = self.panel.selection.is_some();
        self.panel.navigate(page, Instant::now());
        if self.panel.selection.is_none()
            && (selected || (self.preview.is_none() && self.live.is_none()))
        {
            self.sync_preview()?;
        }
        Ok(())
    }
    fn edit(&mut self, h: HWND, hit: &Hit) -> Result<()> {
        let mut r = hit.area;
        let text = match hit.name {
            "input" => &self.panel.studio.input.text,
            "citySearch" => {
                r = [r[0] + 38., r[1] + 8., r[2] - 81., 24.];
                &self.panel.studio.city.query
            }
            "note" => self.cfg.note.as_str(),
            "group" => &self.panel.new_group,
            _ => {
                r = [r[0] + 35., r[1] + 8., r[2] - 52., 24.];
                &self.panel.query
            }
        };
        self.editor = Some(native::Editor::new(h, hit.name, r, text)?);
        Ok(())
    }
    fn flush_note(&mut self) -> Result<()> {
        if self.note_due.is_some() {
            self.save()?;
            self.note_due = None;
        }
        Ok(())
    }
    fn end_edit(&mut self) -> Result<()> {
        self.edited()?;
        self.editor = None;
        self.flush_note()
    }
    fn edited(&mut self) -> Result<()> {
        if let Some(e) = &self.editor {
            let value = e.text();
            match e.kind {
                "note" => {
                    if self.cfg.note != value {
                        self.cfg.note = value;
                        self.widget_dirty = true;
                        self.note_due = Some(Instant::now() + Duration::from_millis(500));
                    }
                }
                "group" => self.panel.new_group = value,
                "input" => self.panel.studio.input.text = value,
                "citySearch" => {
                    if self.panel.studio.city.query != value {
                        self.panel.studio.city.search(value);
                        self.panel.group_scroll = 0.;
                    }
                }
                _ => {
                    self.panel.query = value;
                    self.panel.reset_scroll();
                }
            }
            self.dirty = true;
        }
        Ok(())
    }
    fn board_viewport(&mut self, h: HWND) -> &mut dashboard::Viewport {
        if h != self.main.hwnd {
            &mut self.panel.desktop_board
        } else if self.panel.modal.is_some() {
            &mut self.panel.board.viewport
        } else {
            &mut self.panel.preview_board
        }
    }

    fn set_exit_behavior(&mut self, choice: ExitBehavior) -> Result<()> {
        let mut config = self.cfg.clone();
        config.exit_behavior = choice;
        config.save(&self.data)?;
        self.cfg = config;
        Ok(())
    }
    fn exit_prompt(&mut self) {
        self.panel.clear_review();
        if !matches!(self.panel.modal, Some(("exit", _))) {
            self.exit_from_tray = !unsafe { IsWindowVisible(self.main.hwnd).as_bool() };
            self.panel.modal = Some(("exit", String::new()));
            self.panel.toast = None;
        }
        if !self.visible
            || self.exit_from_tray
            || unsafe { GetForegroundWindow() } != self.main.hwnd
        {
            self.visible = true;
            self.main.wake();
            native::show(self.main.hwnd);
        }
        self.dirty = true;
    }
    fn dismiss_dialog(&mut self) {
        if matches!(self.panel.modal, Some(("exit", _))) {
            if let Some(p) = &mut self.player {
                p.cancel_keep();
                self.outputs.cancel();
            }
            if std::mem::take(&mut self.exit_from_tray) && self.in_tray {
                unsafe {
                    let _ = ShowWindow(self.main.hwnd, SW_HIDE);
                }
                self.visible = false;
            }
        }
        if self.panel.reviewing() {
            self.pressed = None;
            self.panel.hits.remove(&(self.main.hwnd.0 as usize));
            self.panel.clear_review();
        }
        self.panel.modal = None;
        self.panel.board = dashboard::Editor::default();
        self.dirty = true;
    }
    fn remember_exit(&self) -> bool {
        matches!(&self.panel.modal, Some(("exit", value)) if value == "remember")
    }
    fn finish_keep(&mut self) -> Result<bool> {
        let remember = self.remember_exit();
        let Some(player) = &mut self.player else {
            return Ok(false);
        };
        if !player.keep_ready()? || !self.outputs.ready()? {
            return Ok(false);
        }
        if remember && self.cfg.exit_behavior != ExitBehavior::Keep {
            let mut config = self.cfg.clone();
            config.exit_behavior = ExitBehavior::Keep;
            config.save(&self.data)?;
            if let Err(e) = self.outputs.commit(player) {
                self.cfg.save(&self.data)?;
                return Err(e);
            }
            self.cfg = config;
        } else {
            self.outputs.commit(player)?;
        }
        Ok(true)
    }
    // Only explicit quits come here. An update or OS shutdown must release
    // the engine executable without presenting a dialog or leaving a player.
    fn request_exit(&mut self, behavior: ExitBehavior) -> Result<bool> {
        self.end_edit()?;
        let Some(player) = self.player.as_mut() else {
            return Ok(false);
        };
        match behavior {
            ExitBehavior::Ask => self.exit_prompt(),
            ExitBehavior::Keep => {
                if player.pending_keep() {
                    return Ok(true);
                }
                if let Err(error) = player
                    .prepare_keep(self.paused)
                    .and_then(|_| self.outputs.prepare(self.paused))
                {
                    player.cancel_keep();
                    self.outputs.cancel();
                    self.exit_prompt();
                    return Err(error);
                }
                if player.preparing() || self.outputs.refreshing() {
                    self.exit_prompt();
                }
            }
            ExitBehavior::Stop => {
                if self.remember_exit() {
                    self.set_exit_behavior(behavior)?;
                }
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn action(&mut self, h: HWND, hit: Hit) -> Result<bool> {
        let id = hit.id.as_str();
        let name = hit.name;
        self.dirty = true;
        let main = self.main.hwnd;
        match name {
            "min" => unsafe {
                let _ = ShowWindow(main, SW_MINIMIZE);
            },
            "max" => unsafe {
                let _ = ShowWindow(
                    main,
                    if IsZoomed(main).as_bool() {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    },
                );
            },
            "close" if h != main => {
                if let Some((key, _)) = self.widgets.iter().find(|(_, s)| s.hwnd == h) {
                    self.toggle_widget(&key.clone())?;
                }
            }
            "close" if self.panel.reviewing() || matches!(self.panel.modal, Some(("exit", _))) => {
                self.dismiss_dialog()
            }
            "close" if self.cfg.tray && self.in_tray => unsafe {
                let _ = ShowWindow(main, SW_HIDE);
            },
            "close" | "quit" => return self.request_exit(self.cfg.exit_behavior),
            "exitRemember" => {
                if let Some(("exit", value)) = &mut self.panel.modal {
                    *value = if value.is_empty() {
                        "remember".into()
                    } else {
                        String::new()
                    };
                }
            }
            "exitBehavior" | "exitChoice" => {
                let behavior = match id {
                    "stop" => ExitBehavior::Stop,
                    "keep" => ExitBehavior::Keep,
                    _ => ExitBehavior::Ask,
                };
                if name == "exitBehavior" {
                    self.set_exit_behavior(behavior)?;
                } else if matches!(self.panel.modal, Some(("exit", _))) {
                    return self.request_exit(behavior);
                }
            }
            "studio" => {
                if h != main
                    && matches!(
                        id.split('|').next(),
                        Some("city" | "task" | "countdown" | "rest" | "focus" | "tab")
                    )
                {
                    self.change_page(1)?;
                    native::show(main);
                    self.visible = true;
                }
                self.studio_action(id)?;
            }
            "details" => self.show_details(id)?,
            "revealWall" => {
                if let Some(w) = self.walls.iter().find(|w| w.id == id) {
                    shell_menu::reveal(&w.file)?;
                }
            }
            "input" | "citySearch" => self.edit(h, &hit)?,
            "nav" => self.change_page(id.parse()?)?,
            "update" => {
                use config::UpdateSource;
                match id {
                    "show" => {
                        self.panel.modal = Some(("updates", String::new()));
                        self.panel.toast = None;
                    }
                    "autoCheck" | "autoInstall" => {
                        let mut cfg = self.cfg.clone();
                        if id == "autoCheck" {
                            cfg.auto_update_check = !cfg.auto_update_check;
                            cfg.auto_install_updates &= cfg.auto_update_check;
                        } else {
                            cfg.auto_install_updates = !cfg.auto_install_updates;
                            cfg.auto_update_check |= cfg.auto_install_updates;
                        }
                        cfg.save(&self.data)?;
                        self.updates.auto_changed(cfg.auto_install_updates);
                        self.cfg = cfg;
                    }
                    "location" => shell_menu::reveal(&std::env::current_exe()?)?,
                    "install" => self.updates.install_ready(),
                    "cancel" => self.updates.cancel(),
                    "reveal" => {
                        if let update::State::Ready(path) = &self.updates.state {
                            if let Err(e) = shell_menu::reveal(path) {
                                self.updates.state = update::State::Error(e.to_string());
                            }
                        }
                    }
                    "check" | "download" | "downloadInstall" => {
                        let dest = (id != "check").then(|| self.data.join("Updates"));
                        let intent = match id {
                            "downloadInstall" => update::Intent::Install,
                            "check" if self.cfg.auto_install_updates => update::Intent::Automatic,
                            _ => update::Intent::CheckOnly,
                        };
                        self.updates
                            .start(main.0 as usize, self.cfg.update_source, dest, intent);
                    }
                    "auto" | "mainland" | "github" if !self.updates.busy() => {
                        let mut cfg = self.cfg.clone();
                        cfg.update_source = match id {
                            "mainland" => UpdateSource::Mainland,
                            "github" => UpdateSource::GitHub,
                            _ => UpdateSource::Auto,
                        };
                        if cfg.update_source != self.cfg.update_source {
                            cfg.save(&self.data)?;
                            self.cfg = cfg;
                            self.updates.route = None;
                            self.updates.fallback = false;
                        }
                    }
                    _ => {}
                }
            }
            "manage" => {
                self.change_page(1)?;
                native::show(main);
            }
            "editCard" => {
                if h != main {
                    self.change_page(1)?;
                    native::show(main);
                }
                self.panel.board = dashboard::Editor::open(&self.cfg.custom_layout);
                self.panel.group_scroll = 0.;
                self.panel.modal = Some(("editCard", String::new()));
                self.panel.toast = None;
            }
            "toggleTile" => self.panel.board.toggle(id),
            "monitorTemplate" | "clearBoard" => {
                self.panel.board = if name == "monitorTemplate" {
                    dashboard::Editor::from_monitor(&self.sensor.stats)
                } else {
                    dashboard::Editor::default()
                };
                self.panel.group_scroll = 0.;
            }
            "saveBoard" => {
                let draft = &self.panel.board;
                ensure!(dashboard::valid(&draft.tiles), "组件位置无效，请重新调整");
                let mut next = self.cfg.clone();
                next.checkpoint();
                next.custom_layout.clone_from(&draft.tiles);
                next.save(&self.data)?;
                self.cfg = next;
                self.panel.board = dashboard::Editor::default();
                self.panel.desktop_board = dashboard::Viewport::default();
                self.panel.preview_board = dashboard::Viewport::default();
                self.panel.tile_pages.clear();
                self.panel.modal = None;
                self.widget_dirty = true;
                self.toast(
                    if self.cfg.custom_layout.is_empty() {
                        "自定义卡片已清空"
                    } else if self.widgets.contains_key("custom") {
                        "自定义卡片已保存"
                    } else {
                        "卡片已保存，打开右上角开关可放到桌面"
                    },
                    false,
                );
            }
            "scrollBoard" => {
                self.board_viewport(h).step(id.parse()?);
                self.pointer_dirty.insert(h.0 as usize);
            }
            "tilePrev" | "tileNext" => {
                let page = self.panel.tile_pages.entry(id.into()).or_default();
                *page = page.saturating_add_signed(if name == "tileNext" { 1 } else { -1 });
                self.widget_dirty = true;
            }
            "search" | "note" | "group" => self.edit(h, &hit)?,
            "editGroup" => self.open_group_editor(h, &hit)?,
            "collapse" => self.collapse_widget(id)?,
            "select" => {
                if self.starting.as_ref().is_some_and(|s| s.id != id) {
                    self.starting = None;
                }
                self.panel.selection = if self.current().as_deref() == Some(id) {
                    None
                } else {
                    Some(id.into())
                };
                self.panel.manual_pause = false;
                if let Err(e) = self.sync_preview() {
                    self.panel.selection = None;
                    self.sync_preview()?;
                    return Err(e);
                }
                self.panel.set_expanded(false, Instant::now());
            }
            "back" => {
                self.starting = None;
                self.panel.selection = None;
                self.panel.manual_pause = false;
                self.sync_preview()?;
            }
            "filter" => self.panel.select_filter(id.parse()?, Instant::now()),
            "expand" => self.panel.toggle_shelf(Instant::now()),
            "full" => self.panel.full = !self.panel.full,
            "apply" => self.apply(id)?,
            "reset" => self.reset()?,
            "pause" => {
                if self.panel.selection.is_some() {
                    self.panel.manual_pause = !self.panel.manual_pause;
                } else {
                    if self.live.is_none() && self.engine.running.is_some() {
                        self.engine
                            .send(if self.paused { "play" } else { "pause" }, None)?;
                    }
                    self.set_paused(!self.paused);
                    if let Some(v) = &mut self.live {
                        v.pause(self.paused);
                    }
                }
            }
            "favorite" => {
                self.panel.files.invalidate();
                if self.cfg.favorites.iter().any(|x| x == id) {
                    self.cfg.favorites.retain(|x| x != id);
                } else {
                    self.cfg.favorites.push(id.into());
                }
                self.save()?;
            }
            "deleteGroup" | "forgetWall" => self.review(name, id.into()),
            "import" | "add" | "newGroup" | "assign" => {
                self.panel.modal = Some((name, id.into()));
                self.panel.new_group.clear();
                if name == "assign" {
                    self.panel.group_scroll = 0.;
                }
            }
            "pickWall" | "pickProject" => {
                self.panel.modal = None;
                self.add_walls(name == "pickProject")?;
            }
            "dismiss" => self.dismiss_dialog(),
            "confirm" => self.confirm_review(id)?,
            "keyDefault" => self.reset_recording(),
            "create" => {
                self.app_action("group", "", &self.panel.new_group.clone())?;
                self.panel.modal = None;
                self.panel.reset_scroll();
            }
            "moveTo" => {
                if let Some((_, item)) = self.panel.modal.take() {
                    self.app_action("assign", &item, id)?;
                }
            }
            "addFolder" | "addFiles" | "rescan" | "forget" => {
                self.panel.modal = None;
                self.app_action(name, id, if name.starts_with("add") { id } else { "" })?;
                if name == "rescan" {
                    self.toast("正在扫描桌面，手动分组会保留", false);
                }
            }
            "launch" | "tileLaunch" => apps::launch(
                self.entries
                    .iter()
                    .find(|e| e.id == id)
                    .context("应用已移走")?,
            )?,
            "fetchDefaults" => self.fetch_defaults(),
            "refresh" => {
                self.reload()?;
                self.panel.files.refresh();
                self.gpu.images.clear();
                self.toast("正在后台刷新壁纸和扩展状态", false);
            }
            "widget" => {
                ensure!(WIDGETS.iter().any(|w| w.0 == id), "未知的组件");
                self.toggle_widget(id)?;
            }
            "pinGroup" => {
                ensure!(self.valid_group(id), "分组已移除");
                self.toggle_widget(&group_key(id))?;
                if h == main && self.panel.modal.is_none() && self.panel.page == 2 {
                    self.toast(
                        &format!(
                            "{}{}",
                            self.cfg.group_label(id),
                            if self.cfg.pinned(id) {
                                "已放到桌面"
                            } else {
                                "已从桌面收起"
                            }
                        ),
                        false,
                    );
                }
            }
            "pickGroups" => {
                if h != main {
                    self.change_page(1)?;
                    native::show(main);
                }
                self.panel.modal = Some(("pickGroups", String::new()));
                self.panel.group_scroll = 0.;
            }
            "groupPrev" | "groupNext" => {
                self.step_group(id, if name == "groupPrev" { -1 } else { 1 })
            }
            "toggleAll" => {
                self.hidden = !self.hidden;
                self.widget_sync()?;
            }
            "resetWidgets" => {
                self.cfg.checkpoint();
                self.cfg.positions.clear();
                self.cfg.sizes.clear();
                self.cfg.collapsed.clear();
                self.panel.group_pages.clear();
                for view in self.widgets.values() {
                    self.panel.hits.remove(&(view.hwnd.0 as usize));
                }
                self.widgets.clear();
                self.widget_sync()?;
                self.save()?;
            }
            "autostart" => {
                use autostart::Request;
                use config::StartupLevel;
                if self.autostart.busy() {
                    return Ok(true);
                }
                let active = self.autostart.status.active;
                let request = match id {
                    "check" => Request::Check,
                    "toggle" if active.is_some() => Request::Change(None),
                    "toggle" => Request::Change(Some(self.cfg.startup_level)),
                    "highest" | "normal" => {
                        let level = if id == "highest" {
                            StartupLevel::Highest
                        } else {
                            StartupLevel::Normal
                        };
                        if active.is_none() {
                            let mut next = self.cfg.clone();
                            next.startup_level = level;
                            next.save(&self.data)?;
                            self.cfg = next;
                            return Ok(true);
                        }
                        if active == Some(level) && !self.autostart.status.moved {
                            return Ok(true);
                        }
                        Request::Change(Some(level))
                    }
                    _ => return Ok(true),
                };
                self.autostart.begin(main, request);
            }
            "menuStyle" => {
                use config::MenuStyle;
                let mut next = self.cfg.clone();
                next.menu_style = match id {
                    "classic" => MenuStyle::Classic,
                    "compact" => MenuStyle::Compact,
                    _ => MenuStyle::Auto,
                };
                next.save(&self.data)?;
                self.cfg = next;
            }
            "desktopIcons" => {
                use config::IconMode;
                let previous = self.cfg.desktop_icons;
                self.cfg.desktop_icons = match id {
                    "hide" => IconMode::Hide,
                    "show" => IconMode::Show,
                    _ => IconMode::Auto,
                };
                if let Some(c) = self.desktop_icons.as_mut() {
                    c.invalidate();
                }
                if let Err(err) = self.sync_icons().and_then(|_| self.save()) {
                    self.cfg.desktop_icons = previous;
                    if let Some(c) = self.desktop_icons.as_mut() {
                        c.invalidate();
                    }
                    let _ = self.sync_icons();
                    return Err(err);
                }
            }
            "option" | "mute" | "lock" | "opacity" => {
                let opt = match name {
                    "mute" => "muted",
                    "lock" => "locked",
                    "opacity" => "opacity",
                    _ => id,
                };
                match opt {
                    "glass" => {
                        self.cfg.glass = !self.cfg.glass;
                        self.acrylic = native::acrylic(main, self.cfg.glass);
                    }
                    "follow" => self.cfg.follow = !self.cfg.follow,
                    "system_accent" => {
                        if self.cfg.system_accent {
                            self.accent.restore()?;
                        }
                        self.cfg.system_accent = !self.cfg.system_accent;
                    }
                    "tray" => self.cfg.tray = !self.cfg.tray,
                    "locked" => {
                        self.panel.studio.editing = false;
                        self.cfg.locked = !self.cfg.locked;
                        self.cursor = None;
                        self.widget_sync()?;
                    }
                    "auto_scan" => self.cfg.auto_scan = !self.cfg.auto_scan,
                    "extension" => {
                        self.cfg.extension = !self.cfg.extension;
                        self.starting = None;
                        if !view::page_enabled(self.panel.target(), &self.cfg) {
                            self.panel.jump(0);
                        }
                        self.reload()?;
                    }
                    "muted" => {
                        self.cfg.muted = !self.cfg.muted;
                        if let Some(p) = &mut self.player {
                            p.command(if self.cfg.muted { b'm' } else { b's' });
                        }
                    }
                    "opacity" => {
                        self.cfg.opacity =
                            (self.cfg.opacity as i32 + id.parse::<i32>()?).clamp(50, 100) as u8;
                        self.widget_sync()?;
                    }
                    _ => {}
                }
                self.widget_dirty = true;
                self.save()?;
            }
            "month" => {
                self.panel.month = (self.panel.month + id.parse::<i32>()?).clamp(-1200, 1200);
                self.widget_dirty = true;
            }
            "diskPage" => {
                if h == main {
                    self.panel.preview_disks.step(id.parse()?);
                } else {
                    self.panel.desktop_disks.step(id.parse()?);
                    self.pointer_dirty.insert(h.0 as usize);
                }
            }
            _ => {}
        }
        Ok(true)
    }
    fn forget_wall(&mut self, id: &str) -> Result<()> {
        let wall = self
            .walls
            .iter()
            .find(|w| w.id == id && w.source == "import")
            .context("请刷新壁纸库")?;
        let project = wall.project.as_deref().map(wallpaper::key);
        let mut next = self.cfg.clone();
        next.imports.retain(|file| {
            let key = wallpaper::key(file);
            key != id && Some(&key) != project.as_ref()
        });
        next.favorites.retain(|v| v != id);
        next.studio.forget(id);
        let playing = next.current.as_deref() == Some(id);
        if playing {
            next.current = None;
        }
        next.save(&self.data)?;
        self.cfg = next;
        if playing {
            self.outputs.clear();
            self.player = None;
            self.live = None;
            self.paused = false;
        }
        if self.starting.as_ref().is_some_and(|s| s.id == id) {
            self.starting = None;
        }
        if self.panel.selection.as_deref() == Some(id) {
            self.panel.selection = None;
            self.panel.manual_pause = false;
        }
        self.walls.retain(|w| w.id != id);
        self.panel.files.reconcile(&self.walls);
        self.sync_outputs()?;
        if self.catalog.busy {
            self.catalog.request(&self.cfg, true);
        }
        self.thumbs.requested.remove(id);
        self.gpu.images.remove(id);
        self.sync_preview()?;
        self.toast("已从壁纸库删除，文件已保留", false);
        Ok(())
    }
    fn handle(&mut self, h: HWND, v: Value) -> Result<bool> {
        let name = v["cmd"].as_str().unwrap_or("");
        let main = self.main.hwnd;
        let point = [
            v["x"].as_f64().unwrap_or_default() as f32,
            v["y"].as_f64().unwrap_or_default() as f32,
        ];
        match self.utility_event(h, name, point, &v) {
            Ok(true) => return Ok(true),
            Err(e) => {
                self.utility_notice(&format!("{e:#}"), true);
                return Ok(true);
            }
            Ok(false) => {}
        }
        if h != main && !unsafe { IsWindow(Some(h)).as_bool() } {
            return Ok(true);
        }
        if self
            .group_editor
            .as_ref()
            .is_some_and(|e| e.screen.hwnd == h)
        {
            self.group_editor_event(name, point)?;
            return Ok(true);
        }
        match name {
            "trayMenu" => return self.tray(),
            "blurKeys" if h == main => {
                if let Some(r) = &mut self.panel.recording {
                    r.blur();
                    self.dirty = true;
                }
            }
            "hotkey" => {
                // A notification may still be queued after unregistering.
                if !self.cfg.studio.hotkeys || self.panel.studio.key_status.is_some() {
                    return Ok(true);
                }
                // Registered combinations can arrive as WM_HOTKEY instead of a keydown.
                // They must never switch desktops while the user is recording.
                if self.panel.reviewing() {
                    if let Some(id) = v["id"].as_i64().filter(|_| h == main) {
                        self.review_hotkey(id as i32);
                    }
                    return Ok(true);
                }
                if let Some(cmd) = v["id"].as_i64().and_then(|id| shortcuts::action(id as i32)) {
                    self.quick(cmd)?;
                }
            }
            "fileHover" => {
                if let Some(id) = v["id"].as_str() {
                    self.set_file_hover(Some((h, id.to_owned())));
                } else if self
                    .panel
                    .file_hover
                    .as_ref()
                    .is_some_and(|(old, _)| *old == h)
                {
                    self.set_file_hover(None);
                }
            }
            "openFiles" => {
                let id = v["id"].as_str().context("未找到目标应用")?;
                let paths = v["files"]
                    .as_array()
                    .context("无法读取文件列表，请分批拖入本地文件")?;
                let files: Vec<_> = paths
                    .iter()
                    .filter_map(Value::as_str)
                    .map(PathBuf::from)
                    .collect();
                self.open_dropped_files(id, &files)?;
            }
            "pointer" | "up"
                if self
                    .pressed
                    .as_ref()
                    .is_some_and(|(hit, _)| hit.name == "boardTrack") =>
            {
                self.board_viewport(h).scrub(point[1], false);
                if name == "up" {
                    self.pressed = None;
                }
                self.dirty |= h == main;
                self.pointer_dirty.insert(h.0 as usize);
            }
            "context" => {
                if self.shell_menu.is_some()
                    || self.panel.icon_press.is_some()
                    || self.cursor.is_some()
                    || self.pressed.is_some()
                    || self.panel.drag.is_some()
                {
                    return Ok(true);
                }
                let hit = self.panel.hit(h, point);
                let extended = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
                if let Some(id) = self.panel.wallpaper_at(h, point).filter(|_| h == main) {
                    let wall = self
                        .walls
                        .iter()
                        .find(|w| w.id == id)
                        .context("请刷新壁纸库")?;
                    let style = if extended {
                        config::MenuStyle::Classic
                    } else {
                        self.cfg.menu_style
                    };
                    self.panel.goal = self.panel.scroll;
                    self.shell_menu = Some(shell_menu::wallpaper(
                        main,
                        icon_drag::screen_point(h, &v, point)?,
                        wall.clone(),
                        self.current().as_ref() == Some(&wall.id),
                        self.cfg.favorites.contains(&wall.id),
                        style,
                    )?);
                } else if matches!(hit.name, "launch" | "assign" | "tileLaunch") {
                    let entry = self
                        .entries
                        .iter()
                        .find(|e| e.id == hit.id)
                        .context("图标已移走")?;
                    let at = icon_drag::screen_point(h, &v, point)?;
                    self.shell_menu = Some(shell_menu::open(
                        main,
                        h,
                        entry,
                        at,
                        extended,
                        self.cfg.menu_style,
                    )?);
                    if h != main {
                        self.hover_widget(h, Some(point));
                    }
                }
            }
            "leave" => {
                if h == main {
                    self.panel.mouse = [-400.; 2];
                    self.dirty = true;
                } else {
                    self.hover_widget(h, None);
                }
            }
            "paint" | "resize" | "active" if h == main => {
                if name == "active"
                    && matches!(self.panel.modal, Some(("city", _)))
                    && self.panel.tools.position.error.is_some()
                {
                    self.panel.tools.position.refresh();
                }
                if name == "active" && self.panel.target() == view::SETTINGS {
                    self.autostart.begin(main, autostart::Request::Check);
                }
                self.visible = unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() };
                self.main.wake();
                self.dirty = true;
                if name == "resize" {
                    self.end_edit()?;
                    self.panel.board.finish(true);
                }
            }
            "paint" | "resize" | "active" => {
                if self.drag_preview.as_ref().is_some_and(|s| s.hwnd == h) {
                    if let Some(press) = &mut self.panel.icon_press {
                        press.repaint = true;
                    }
                } else {
                    self.pointer_dirty.insert(h.0 as usize);
                }
            }
            "refreshRate" => self.motion_interval = native::motion_interval(main),
            "display" | "taskbar" => {
                self.motion_interval = native::motion_interval(main);
                self.screen_change()?;
                self.main.wake();
                self.dirty = true;
                if name == "taskbar" {
                    if let Some(c) = self.desktop_icons.as_mut() {
                        c.invalidate();
                    }
                    self.in_tray = native::tray(main, true);
                }
                self.widget_sync()?;
            }
            "background" if self.live.is_none() => self.reload()?,
            "tick" => {
                self.check_startup()?;
                self.run_schedule()?;
                self.ticks += 1;
                self.dirty |= self.panel.page == 1 || self.panel.toast.is_some();
                if self.ticks.is_multiple_of(3) {
                    if self.cfg.auto_scan && self.desktop_stamp != apps::desktop_stamp() {
                        self.scan();
                    }
                    if !cfg!(test) && self.cfg.extension && self.starting.is_none() {
                        self.catalog.request(&self.cfg, false);
                    }
                    if self.widgets.len() < self.cfg.widgets.len()
                        || self
                            .widgets
                            .values()
                            .any(|v| unsafe { !IsWindow(Some(v.hwnd)).as_bool() })
                    {
                        self.widget_sync()?;
                    }
                }
            }
            "edited" => self.edited()?,
            "blurEdit"
                if self
                    .editor
                    .as_ref()
                    .is_some_and(|e| Some(e.hwnd.0 as u64) == v["handle"].as_u64()) =>
            {
                self.end_edit()?
            }
            "down" | "double" => {
                let hit = self.panel.hit(h, point);
                if h == main && self.panel.reviewing() {
                    self.panel.dialog_focus = None;
                }
                if self.editor.is_some() {
                    self.end_edit()?;
                }
                if hit.name == "boardTrack" {
                    self.board_viewport(h).scrub(point[1], true);
                    self.pressed = Some((hit, point));
                    self.dirty |= h == main;
                    self.pointer_dirty.insert(h.0 as usize);
                    return Ok(true);
                }
                if h == main {
                    self.panel.mouse = point;
                    if matches!(hit.name, "moveTile" | "sizeTile") {
                        self.panel
                            .board
                            .start(hit.id.parse()?, point, hit.name == "sizeTile");
                        self.pressed = None;
                        self.dirty = true;
                        return Ok(true);
                    }
                    if hit.name == "scrollbar" {
                        self.panel.press_scrollbar(&hit, point[1]);
                        self.pressed = None;
                        self.dirty = true;
                        return Ok(true);
                    }
                } else if let Some((key, _)) = self.widgets.iter().find(|(_, s)| s.hwnd == h) {
                    let old_size = self.cfg.sizes.get(key).copied();
                    let old_page =
                        group_name(key).and_then(|name| self.panel.group_pages.get(name).copied());
                    let collapsed = self.cfg.collapsed.contains(key);
                    self.hover_widget(h, Some(point));
                    let bounds = native::bounds(h)?;
                    let start = icon_drag::screen_point(h, &v, point)?;
                    let edges = if collapsed {
                        native::Edges::default()
                    } else {
                        native::Edges::at(bounds, start)
                    };
                    if (!self.cfg.locked || self.panel.studio.editing)
                        && (edges != native::Edges::default()
                            || matches!(hit.name, "moveStart" | "editGroup"))
                    {
                        self.cursor = Some(WidgetDrag {
                            hwnd: h,
                            start,
                            bounds,
                            edges,
                            click: (hit.name == "editGroup" && edges == native::Edges::default())
                                .then_some(hit),
                            guides: None,
                            old_size,
                            old_page,
                        });
                        self.pressed = None;
                        return Ok(true);
                    }
                    if matches!(hit.name, "launch" | "tileLaunch") {
                        self.press_icon(h, hit.id, start);
                        return Ok(true);
                    }
                }
                if hit.name == "drag" {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if name == "double" {
                        return self.action(
                            h,
                            Hit {
                                name: "max",
                                ..Default::default()
                            },
                        );
                    }
                    unsafe {
                        PostMessageW(
                            Some(main),
                            WM_NCLBUTTONDOWN,
                            WPARAM(HTCAPTION as usize),
                            LPARAM(GetMessagePos() as isize),
                        )?;
                    }
                } else {
                    self.pressed = Some((hit, point));
                }
            }
            "pointer" => {
                if h == main {
                    if point != self.panel.mouse {
                        self.dirty = true;
                    }
                    self.panel.mouse = point;
                    if self.panel.board.motion(point) {
                        self.dirty = true;
                        return Ok(true);
                    }
                    if !cfg!(test) && self.panel.modal.as_ref().is_some_and(|m| m.0 == "editCard") {
                        let cursor = match self.panel.hit(h, point).name {
                            "moveTile" => IDC_SIZEALL,
                            "sizeTile" => IDC_SIZENWSE,
                            "toggleTile" => IDC_HAND,
                            _ => IDC_ARROW,
                        };
                        unsafe {
                            SetCursor(LoadCursorW(None, cursor).ok());
                        }
                    }
                    if self.panel.drag_scrollbar(point[1]) {
                        self.dirty = true;
                        return Ok(true);
                    }
                    if let Some((hit, down)) = &self.pressed {
                        if self.panel.page == 2
                            && self.panel.drag.is_none()
                            && hit.name == "launch"
                            && ((point[0] - down[0]).abs() + (point[1] - down[1]).abs() > 7.)
                        {
                            self.panel.drag = Some(hit.id.clone());
                        }
                    }
                    if let Some(id) = &self.panel.drag {
                        self.set_file_hover(self.organizer_target(id, point));
                    }
                } else {
                    self.hover_widget(h, Some(point));
                    if self.panel.icon_press.is_some() {
                        self.track_icon(icon_drag::screen_point(h, &v, point)?);
                        return Ok(true);
                    }
                    if let Some(drag) = self
                        .cursor
                        .as_mut()
                        .filter(|d| d.hwnd == h && (!self.cfg.locked || self.panel.studio.editing))
                    {
                        let pt = icon_drag::screen_point(h, &v, point)?;
                        if let Some((key, _)) = self.widgets.iter().find(|(_, s)| s.hwnd == h) {
                            let delta = (pt.x - drag.start.x, pt.y - drag.start.y);
                            if drag.guides.is_none() {
                                if delta.0.abs().max(delta.1.abs())
                                    < (3. * native::scale()).round() as i32
                                {
                                    return Ok(true);
                                }
                                self.cfg.checkpoint();
                                drag.click = None;
                                drag.guides = Some(guides::Guides::new(
                                    self.widgets
                                        .values()
                                        .filter(|s| s.hwnd != h)
                                        .filter_map(|s| native::bounds(s.hwnd).ok())
                                        .collect(),
                                ));
                            }
                            let delta = drag.guides.as_mut().unwrap().align(
                                drag.bounds,
                                drag.edges,
                                delta,
                                key,
                                v["free"].as_bool().unwrap_or(false),
                            );
                            let pos = if drag.edges == native::Edges::default() {
                                native::place(
                                    h,
                                    drag.bounds.left + delta.0,
                                    drag.bounds.top + delta.1,
                                )?
                            } else {
                                let r = drag.edges.resize(drag.bounds, delta, key);
                                if native::bounds(h)? != r {
                                    let size = native::resize_widget(
                                        h,
                                        r,
                                        self.cfg.studio.style(key).radius(),
                                    )?;
                                    self.cfg.sizes.insert(key.clone(), size);
                                    if let Some(name) = group_name(key) {
                                        self.panel.group_pages.remove(name);
                                    }
                                }
                                if let Some(id) = drag.edges.cursor() {
                                    unsafe {
                                        SetCursor(LoadCursorW(None, id).ok());
                                    }
                                }
                                (r.left, r.top)
                            };
                            self.cfg.positions.insert(key.clone(), pos);
                            self.pointer_dirty.insert(h.0 as usize);
                        }
                    }
                }
            }
            "cancelDrag" => {
                if h == main {
                    self.dirty |= self.panel.board.finish(true);
                    if self.panel.drag.take().is_some() {
                        self.set_file_hover(None);
                        self.dirty = true;
                    }
                }
                if self
                    .panel
                    .icon_press
                    .as_ref()
                    .is_some_and(|p| p.source == h)
                {
                    self.cancel_icon();
                }
                self.dirty |= self.panel.release_scrollbar();
                if self.cursor.take().is_some_and(|d| d.guides.is_some()) {
                    self.save()?;
                }
                self.pressed = None;
            }
            "up" => {
                if h == main && self.panel.board.dragging() {
                    self.panel.board.motion(point);
                    self.panel.board.finish(false);
                    self.dirty = true;
                    return Ok(true);
                }
                if self.panel.icon_press.is_some() {
                    self.finish_icon(h, icon_drag::screen_point(h, &v, point)?, point)?;
                    return Ok(true);
                }
                if h == main && self.panel.drag_scrollbar(point[1]) {
                    self.panel.release_scrollbar();
                    self.dirty = true;
                    return Ok(true);
                }
                if let Some(drag) = self.cursor.take() {
                    self.pressed = None;
                    if let Some(hit) = drag
                        .click
                        .filter(|hit| drag.hwnd == h && view::contains(hit.area, point))
                    {
                        self.action(h, hit)?;
                    } else if drag.guides.is_some() {
                        self.save()?;
                    }
                    return Ok(true);
                }
                if let Some(id) = self.panel.drag.take() {
                    self.pressed = None;
                    self.dirty = true;
                    self.set_file_hover(None);
                    if let Some((_, app)) = self.organizer_target(&id, point) {
                        self.open_dragged_item(&id, &app)?;
                        return Ok(true);
                    }
                    let group = self
                        .panel
                        .hits
                        .get(&(h.0 as usize))
                        .and_then(|list| {
                            list.iter().find(|target| {
                                target.name == "drop" && view::contains(target.area, point)
                            })
                        })
                        .map(|hit| hit.id.clone());
                    if let Some(group) = group {
                        self.app_action("assign", &id, &group)?;
                    }
                } else if let Some((hit, _)) = self.pressed.take() {
                    if view::contains(hit.area, point) {
                        return self.action(h, hit);
                    }
                }
            }
            "wheel" => {
                let delta = -(v["amount"].as_i64().unwrap_or_default() as f32) / 120.;
                if self.editor.as_ref().is_some_and(|e| e.kind == "note") {
                    self.end_edit()?;
                }
                if h == main {
                    self.panel.wheel(delta);
                    self.dirty = true;
                } else if self.widgets.get("system").is_some_and(|s| s.hwnd == h)
                    && !self.cfg.collapsed.contains("system")
                {
                    self.panel.desktop_disks.step(delta.signum() as i32);
                    self.pointer_dirty.insert(h.0 as usize);
                } else if self.widgets.get("custom").is_some_and(|s| s.hwnd == h)
                    && !self.cfg.collapsed.contains("custom")
                {
                    self.panel.desktop_board.step(delta.signum() as i32);
                    self.pointer_dirty.insert(h.0 as usize);
                } else if let Some(group) = self
                    .widgets
                    .iter()
                    .find(|(_, s)| s.hwnd == h)
                    .and_then(|(key, _)| group_name(key))
                    .map(str::to_owned)
                {
                    self.step_group(&group, delta.signum() as i32);
                }
            }
            "close" | "quit" | "toggleAll" => {
                return self.action(
                    h,
                    Hit {
                        name: match name {
                            "close" => "close",
                            "quit" => "quit",
                            _ => "toggleAll",
                        },
                        ..Default::default()
                    },
                )
            }
            _ => {}
        }
        Ok(true)
    }

    fn player_failed(&mut self, cause: anyhow::Error) {
        // One fallback only. A device that cannot create a desktop swap chain
        // can still use the manager's decoder and the compatibility stream.
        if self.player.as_ref().is_some_and(|p| p.direct) {
            if let Err(error) = self.play_compatible() {
                self.player_failed(error);
            }
            return;
        }
        let message = match self.reset() {
            Ok(()) => cause.to_string(),
            Err(e) => format!("{cause}，{e}"),
        };
        self.toast(&message, true);
    }

    fn play_compatible(&mut self) -> Result<()> {
        let output = self.output();
        self.player = None;
        let live = self.live.as_mut().context("当前壁纸已移除")?;
        let wall = self
            .walls
            .iter()
            .find(|w| w.id == live.id)
            .context("壁纸已移除")?;
        let mut player = player::Player::start(&self.data, wall, self.cfg.muted, false, &output)?;
        if player.preparing() {
            live.prepare_cache()?;
        }
        if self.paused {
            player.command(b'p');
        }
        self.player = Some(player);
        self.toast("原视频直放不可用，已切换到兼容播放", false);
        Ok(())
    }

    fn render(&mut self) -> Result<()> {
        let frame_start = Instant::now();
        self.collect();
        self.update_library();
        self.update_outputs();
        self.update_tools();
        if let Err(e) = self.refresh_icon_drag() {
            self.cancel_icon();
            self.toast(&e.to_string(), true);
        }
        if self.visible && self.panel.animating() {
            self.dirty |= self.panel.frame_time.elapsed() >= self.motion_interval;
            if self.panel.advance(Instant::now()) {
                if let Err(e) = self.sync_preview() {
                    self.toast(&e.to_string(), true);
                }
            }
            self.dirty |= !self.panel.animating();
        }
        if let Some(p) = &mut self.player {
            if let Err(e) = p.check() {
                self.player_failed(e);
            }
        }
        let preparing = self.player.as_ref().is_some_and(player::Player::preparing);
        let keeping = self
            .player
            .as_ref()
            .is_some_and(player::Player::pending_keep);
        let mut changed = false;
        let power = self.cfg.studio.power;
        let auto = power.automatic(&self.outputs.sensor.current);
        let rate = power.rate(&self.outputs.sensor.current, true);
        if let Some(bg) = &mut self.live {
            bg.fps = if preparing { 0 } else { rate };
            let idle = !preparing && (!self.visible || self.preview.is_some() || auto.is_some());
            // A paused desktop stays paused. Only the isolated encoder needs
            // the rest of the frames to finish a pending keep request.
            bg.pause((self.paused && !(keeping && preparing)) || idle);
            if idle {
                bg.release_decoder();
            }
            let result = bg.update(&self.gpu).and_then(|updated| {
                changed = updated;
                if updated || (preparing && bg.ended) {
                    if let Some(player) = &mut self.player {
                        player.frame(&self.gpu, bg)?;
                    }
                }
                Ok(())
            });
            if let Err(e) = result {
                self.player_failed(e);
            }
        }
        if let Some(preview) = &mut self.preview {
            preview.fps = rate;
            preview.pause(
                !self.visible
                    || auto.is_some()
                    || if self.panel.selection.is_some() {
                        self.panel.manual_pause
                    } else {
                        self.paused
                    },
            );
            if !self.visible || auto.is_some() {
                preview.release_decoder();
            }
            match preview.update(&self.gpu) {
                Ok(true) => {
                    self.dirty = true;
                    changed |= self.live.is_none();
                }
                Ok(false) => {}
                Err(e) => {
                    self.preview = None;
                    self.widget_dirty = true;
                    self.toast(&e.to_string(), true);
                }
            }
        } else if changed {
            self.dirty = true;
        }
        // No wallpaper (or an unavailable preview) must never suppress the UI.
        let bg = self
            .preview
            .as_ref()
            .or(self.live.as_ref())
            .unwrap_or(&self.fallback);
        let current = self.current();
        if self.cfg.system_accent {
            // An uncommitted preview never becomes the system theme source.
            let active = self.live.as_ref().unwrap_or(bg);
            if let Err(e) = self.accent.sync(current.as_deref(), active, &self.gpu) {
                self.cfg.system_accent = false;
                let rollback = self.accent.restore().and_then(|_| self.save());
                let msg = if rollback.is_err() {
                    "配色恢复失败，请检查 Windows 个性化设置".to_string()
                } else {
                    format!("系统主题色同步已关闭 · {e}")
                };
                self.panel.toast = Some((msg, Instant::now()));
                self.dirty = true;
            }
        }
        let preview_status = self.visible && (self.panel.page == 1 || self.panel.target() == 1);
        let system = self
            .widgets
            .get("system")
            .filter(|_| !self.hidden && !self.cfg.collapsed.contains("system"));
        let custom = self
            .widgets
            .get("custom")
            .filter(|_| !self.hidden && !self.cfg.collapsed.contains("custom"));
        let sensors = custom.filter(|_| {
            self.cfg.custom_layout.iter().any(|t| {
                matches!(t.key.as_str(), "cpu" | "ram" | "up" | "down")
                    || t.key.starts_with("disk:")
            })
        });
        if self
            .sensor
            .poll(preview_status || system.is_some() || sensors.is_some())
        {
            self.dirty |= preview_status;
            for screen in system.into_iter().chain(sensors) {
                self.pointer_dirty.insert(screen.hwnd.0 as usize);
            }
        }
        let model = view::Model {
            accent: self.accent.color,
            autostart: &self.autostart,
            updates: &self.updates,
            fetching_defaults: self.fetching_defaults.is_some(),
            displays: &self.outputs.devices,
            auto_pause: self
                .cfg
                .studio
                .power
                .automatic(&self.outputs.sensor.current),
            scene_preview: bg.scene_preview,
            cfg: &self.cfg,
            walls: &self.walls,
            entries: &self.entries,
            active: current.as_deref(),
            paused: self.paused,
            local: self.live.is_some(),
            keeping,
            hidden: self.hidden,
            engine: self.engine.running.is_some(),
            acrylic: self.acrylic,
            stats: &self.sensor.stats,
        };
        if self.last_clock.elapsed() >= Duration::from_secs(1) {
            self.last_clock = Instant::now();
            for key in ["clock", "calendar", "countdown", "pomodoro"] {
                if let Some(card) = self
                    .widgets
                    .get(key)
                    .filter(|_| !self.cfg.collapsed.contains(key))
                {
                    self.pointer_dirty.insert(card.hwnd.0 as usize);
                }
            }
            if let Some(card) = custom.filter(|_| {
                self.cfg
                    .custom_layout
                    .iter()
                    .any(|t| matches!(t.key.as_str(), "clock" | "calendar"))
            }) {
                self.pointer_dirty.insert(card.hwnd.0 as usize);
            }
            self.dirty |= self.panel.page == 1;
        }
        let wallpaper = self.live.as_ref().unwrap_or(bg);
        if let Some(editor) = &mut self.group_editor {
            if let Err(e) = editor.render(&mut self.gpu, &self.cfg, wallpaper) {
                self.group_editor = None;
                self.panel.toast = Some((format!("无法绘制分组编辑窗口 · {e}"), Instant::now()));
                self.dirty = true;
            }
        }
        let mut presented = false;
        if self.visible && self.dirty {
            // Pace motion in the interruptible wait below. A blocking v-sync
            // here would also stall decoder read-ahead and pointer input.
            presented = self.main.frame(&mut self.gpu, false, |g, s| {
                view::draw(g, s, &mut self.panel, &model, bg)
            })?;
            if presented {
                if let Some(meter) = &mut self.panel.meter {
                    if bg.animated() && view::library(self.panel.page) {
                        meter.record(Instant::now(), &bg.id, bg.frames);
                    } else {
                        meter.reset();
                    }
                }
                if let Some(drops) = &self.main.drops {
                    drops.present(&self.panel.hits[&(self.main.hwnd.0 as usize)]);
                }
            }
            self.dirty = !presented;
        }
        if !self.visible {
            if let Some(meter) = &mut self.panel.meter {
                meter.reset();
            }
        }
        if !self.hidden {
            let all = std::mem::take(&mut self.widget_dirty);
            // Prime large layouts progressively while previewing. Reveal each
            // new window just before its first draw, never as a blank card.
            let initializing = self.widgets.values().any(Screen::awaiting_first_frame);
            let stagger = initializing
                && self.visible
                && wallpaper.animated()
                && self.widgets.len() > 2
                && unsafe { IsWindowVisible(self.main.hwnd) }.as_bool();
            let mut primed = false;
            // Each layered widget has its own blocking Present. Spread the glass
            // reflections over new wallpaper frames, oldest first. Changes to
            // content, interaction and window recovery bypass this budget.
            let reflection = if !all
                && !initializing
                && changed
                && (!self.visible || presented)
                && self.cfg.glass
                && wallpaper.animated()
                && !self.panel.animating()
                && self.pointer_dirty.is_empty()
                && frame_start >= self.glass_after
                && frame_start.elapsed() < Duration::from_millis(8)
            {
                self.widgets
                    .iter()
                    .filter(|(key, s)| {
                        s.retry_delay().is_none()
                            && s.presented_at
                                .is_none_or(|at| at.elapsed() >= Duration::from_millis(42))
                            && self.cfg.studio.style(key).glass != Some(0)
                    })
                    .min_by_key(|(_, s)| s.presented_at)
                    .map(|(_, s)| s.hwnd)
            } else {
                None
            };
            // Explorer may destroy an individual child between two events.
            // Reattach missing children now. The periodic sync also retries
            // if the desktop host itself is still being recreated.
            let mut detached = false;
            self.widgets.retain(|key, s| {
                let first = s.awaiting_first_frame();
                if first && stagger && primed {
                    return true;
                }
                if !first
                    && !self.pointer_dirty.remove(&(s.hwnd.0 as usize))
                    && !all
                    && reflection != Some(s.hwnd)
                    && s.retry_delay() != Some(0)
                {
                    return true;
                }
                let attached = unsafe { IsWindow(Some(s.hwnd)).as_bool() };
                detached |= !attached;
                if first && attached {
                    primed = true;
                    unsafe {
                        let _ = ShowWindow(s.hwnd, SW_SHOWNOACTIVATE);
                    }
                }
                let decorative = reflection == Some(s.hwnd);
                let started = Instant::now();
                let valid = attached
                    && s.frame(&mut self.gpu, decorative, |g, s| {
                        view::widget(g, s, key, &mut self.panel, &model, wallpaper)
                    })
                    .inspect(|presented| {
                        if *presented {
                            if let Some(drops) = &s.drops {
                                drops.present(&self.panel.hits[&(s.hwnd.0 as usize)]);
                            }
                        }
                    })
                    .is_ok();
                // Some layered-window drivers still block with DO_NOT_WAIT.
                // Back off reflections after a slow submission, then probe
                // again. Required paints and the main preview never wait here.
                if decorative {
                    let over = started.elapsed().saturating_sub(Duration::from_millis(6));
                    self.glass_after = Instant::now() + (over * 16).min(Duration::from_millis(500));
                }
                if !valid {
                    self.panel.hits.remove(&(s.hwnd.0 as usize));
                }
                valid
            });
            if detached {
                if let Err(e) = self.widget_sync() {
                    self.toast(&e.to_string(), true);
                }
            }
        }
        self.pointer_dirty.clear();
        if presented {
            self.focus_prompt();
            self.request_thumbs();
        }
        Ok(())
    }
    fn meter_key(&mut self, msg: &MSG) -> bool {
        if msg.hwnd != self.main.hwnd
            || !view::library(self.panel.page)
            || self.panel.modal.is_some()
            || self.editor.is_some()
        {
            return false;
        }
        if msg.lParam.0 & (1 << 30) == 0 {
            self.panel.meter = self.panel.meter.is_none().then(Default::default);
            self.dirty = true;
        }
        true
    }
    fn key(&mut self, msg: &MSG) -> Result<bool> {
        match self.utility_key(msg) {
            Ok(Some(handled)) => return Ok(handled),
            Err(e) => {
                self.utility_notice(&format!("{e:#}"), true);
                return Ok(true);
            }
            Ok(None) => {}
        }
        if self.review_key(msg)? {
            return Ok(true);
        }
        if msg.message != WM_KEYDOWN {
            return Ok(false);
        }
        let key = msg.wParam.0 as u16;
        if key == VK_F3.0
            && [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
                .iter()
                .all(|k| unsafe { GetKeyState(k.0 as i32) } >= 0)
        {
            return Ok(self.meter_key(msg));
        }
        if let Some(editor) = &self.group_editor {
            if msg.hwnd == editor.input.hwnd || msg.hwnd == editor.screen.hwnd {
                if key == VK_ESCAPE.0 || key == VK_RETURN.0 {
                    self.group_editor_event(
                        if key == VK_RETURN.0 {
                            "saveEditor"
                        } else {
                            "dismissEditor"
                        },
                        [0.; 2],
                    )?;
                    return Ok(true);
                }
                return Ok(false);
            }
        }
        if self.panel.modal.as_ref().is_some_and(|m| m.0 == "editCard")
            && msg.hwnd == self.main.hwnd
        {
            if key == VK_ESCAPE.0 {
                if self.panel.board.finish(true) {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                } else {
                    self.panel.modal = None;
                    self.panel.board = dashboard::Editor::default();
                }
                self.dirty = true;
                return Ok(true);
            }
            if key == VK_DELETE.0 && !self.panel.board.dragging() {
                if let Some(i) = self.panel.board.selected {
                    let id = self.panel.board.tiles[i].key.clone();
                    self.panel.board.toggle(&id);
                    self.dirty = true;
                }
                return Ok(true);
            }
        }
        if key == VK_ESCAPE.0 {
            if self.panel.icon_press.is_some() || self.panel.drag.is_some() || self.cursor.is_some()
            {
                self.cancel_icon();
                self.panel.drag = None;
                self.set_file_hover(None);
                self.pressed = None;
                if let Some(d) = self.cursor.take() {
                    if let Some((key, _)) = self.widgets.iter().find(|(_, s)| s.hwnd == d.hwnd) {
                        native::resize_widget(
                            d.hwnd,
                            d.bounds,
                            self.cfg.studio.style(key).radius(),
                        )?;
                        self.cfg
                            .positions
                            .insert(key.clone(), (d.bounds.left, d.bounds.top));
                        if let Some(sz) = d.old_size {
                            self.cfg.sizes.insert(key.clone(), sz);
                        } else {
                            self.cfg.sizes.remove(key);
                        }
                        if let (Some(name), Some(page)) = (group_name(key), d.old_page) {
                            self.panel.group_pages.insert(name.to_owned(), page);
                        }
                    }
                    self.widget_dirty = true;
                }
                unsafe {
                    let _ = ReleaseCapture();
                }
                self.dirty = true;
                return Ok(true);
            }
            if self.editor.is_some() {
                self.end_edit()?;
                if matches!(self.panel.modal, Some(("city", _))) {
                    self.studio_action("cityReset")?;
                } else if matches!(self.panel.modal, Some(("input", _))) {
                    self.dismiss_dialog();
                }
            } else if self.panel.modal.is_some() {
                self.dismiss_dialog();
            } else if self.panel.studio.editing {
                self.edit_layout()?;
            } else if self.panel.full {
                self.panel.full = false;
            } else if self.panel.selection.is_some() {
                self.panel.selection = None;
                self.sync_preview()?;
            } else {
                self.panel.query.clear();
                self.panel.reset_scroll();
            }
            self.dirty = true;
            return Ok(true);
        }
        if key == VK_RETURN.0 && self.editor.as_ref().is_some_and(|e| e.kind != "note") {
            if self.editor.as_ref().is_some_and(|e| e.kind == "input") {
                self.submit()?;
                return Ok(true);
            }
            let group = self.editor.as_ref().is_some_and(|e| e.kind == "group");
            self.end_edit()?;
            if group {
                self.action(
                    self.main.hwnd,
                    Hit {
                        name: "create",
                        ..Default::default()
                    },
                )?;
            }
            return Ok(true);
        }
        if key == 0x4b && unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 {
            let h = self.main.hwnd;
            if let Some(hit) = self
                .panel
                .hits
                .get(&(h.0 as usize))
                .and_then(|v| v.iter().find(|x| matches!(x.name, "search" | "citySearch")))
                .cloned()
            {
                self.action(h, hit)?;
            }
            return Ok(true);
        }
        Ok(false)
    }
    fn pump(&mut self) -> Result<bool> {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return Ok(false);
                }
                if self.key(&msg)? {
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Some((h, v)) = native::next() {
            match self.handle(h, v) {
                Ok(false) => return Ok(false),
                Ok(true) => {}
                Err(err) => self.toast(&format!("{err:#}"), true),
            }
        }
        if let Err(e) = self.poll_utilities() {
            self.utility_notice(&format!("{e:#}"), true);
        }
        match self.finish_keep() {
            Ok(true) => return Ok(false),
            Ok(false) => {}
            Err(e) => {
                if let Some(p) = &mut self.player {
                    p.cancel_keep();
                    self.outputs.cancel();
                }
                self.exit_prompt();
                self.toast(&format!("无法保留壁纸引擎 · {e:#}"), true);
            }
        }
        self.render()?;
        // Finish edits, imports and drag operations before a normal shutdown.
        if self.updates.ready_to_exit()
            && !self.utilities.busy()
            && !self
                .player
                .as_ref()
                .is_some_and(player::Player::pending_keep)
            && self.fetching_defaults.is_none()
            && self.importing.is_none()
            && self.starting.is_none()
            && self.editor.is_none()
            && self.group_editor.is_none()
            && self.shell_menu.is_none()
            && self.cursor.is_none()
            && self.pressed.is_none()
            && !self.autostart.busy()
            && self.panel.drag.is_none()
            && self.panel.icon_press.is_none()
            && matches!(&self.panel.modal, None | Some(("updates", _)))
        {
            if let Err(e) = self.save() {
                self.updates.cancel();
                self.updates.state = update::State::Error(e.to_string());
            } else if self.updates.commit(!self.visible) {
                return Ok(false);
            }
            self.dirty = true;
        }
        Ok(true)
    }
    fn present_startup(&mut self, logon: bool) -> Result<()> {
        // Never flash the management window over the desktop on sign-in.
        // If Explorer could not add the tray icon, keep the UI reachable.
        self.visible = !logon || !self.in_tray;
        // Prime the swap chain before revealing the Acrylic window. Request
        // a visible paint as well, since DWM can skip a hidden presentation.
        self.render()?;
        if self.visible {
            native::show(self.main.hwnd);
        }
        Ok(())
    }
    fn wait_for_frame(&mut self) {
        let now = Instant::now();
        let mut delay = self.utilities.delay();
        if let Some(due) = self.note_due {
            delay = delay.min(due.saturating_duration_since(now).as_millis().clamp(1, 500) as u32);
        }
        if self
            .player
            .as_ref()
            .is_some_and(player::Player::pending_keep)
        {
            delay = delay.min(8);
        }
        if let Some(ms) = self.hover_delay() {
            delay = delay.min(ms);
        }
        if self.visible && self.dirty {
            delay = delay.min(self.main.retry_delay().unwrap_or(0));
        }
        if let Some(press) = &self.panel.icon_press {
            delay = delay.min(press.delay());
        }
        if let Some(ms) = self
            .group_editor
            .as_ref()
            .and_then(|e| e.screen.retry_delay())
        {
            delay = delay.min(ms);
        }
        if !self.hidden {
            for widget in self.widgets.values() {
                if widget.awaiting_first_frame() {
                    delay = delay.min(8);
                } else if let Some(retry) = widget.retry_delay() {
                    delay = delay.min(retry);
                }
            }
        }
        let now = Instant::now();
        let wait = self
            .live
            .iter()
            .chain(&self.preview)
            .chain(self.outputs.feeds())
            .filter_map(|b| b.frame_delay(now))
            .fold(Duration::from_millis(delay.into()), Duration::min);
        let wait = if self.visible && self.panel.animating() && !self.dirty {
            wait.min(
                self.motion_interval
                    .saturating_sub(self.panel.frame_time.elapsed()),
            )
        } else {
            wait
        };
        self.frame_clock.wait(wait);
    }
    fn run(&mut self) -> Result<()> {
        while self.pump()? {
            self.wait_for_frame();
        }
        Ok(())
    }
}
struct Runtime;
impl Runtime {
    fn new() -> Result<Self> {
        memory::limit(278_000_000).context("无法设置主程序工作集上限")?;
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            RoInitialize(RO_INIT_SINGLETHREADED)?;
            OleInitialize(None)?;
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        }
        Ok(Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            OleUninitialize();
            RoUninitialize();
        }
    }
}
fn start(logon: bool, after_update: bool, update_failed: bool) -> Result<()> {
    if native::existing(!logon) {
        return Ok(());
    }
    let _runtime = Runtime::new()?;
    if logon {
        native::wait_for_shell();
    }
    if !native::existing(!logon) {
        let mut desk = Desk::new()?;
        // Installed editions leave the choice to Setup. A portable upgrade
        // must also skip initialization even if the entire library was deleted.
        if !cfg!(any(test, debug_assertions))
            && desk.cfg.initialized_defaults.as_ref() != Some(&desk.defaults)
        {
            let download =
                !desk.updates.location.1 && update::media::first_use(&desk.defaults, after_update);
            desk.cfg.initialized_defaults = Some(desk.defaults.clone());
            let _ = desk.save();
            if download {
                desk.fetch_defaults();
            }
        }
        if update_failed {
            desk.cfg.auto_install_updates = false;
            let _ = desk.save();
            desk.panel.modal = Some(("updates", String::new()));
            desk.updates.state =
                update::State::Error("安装未完成，已关闭自动安装。请检查文件夹权限后重试。".into());
        }
        desk.present_startup(logon)?;
        // Covers both installer and portable upgrades, including older updaters.
        if !update_failed && !cfg!(any(test, debug_assertions)) {
            let _ = std::thread::Builder::new().spawn(update::cache::cleanup);
        }
        desk.run()?;
    }
    Ok(())
}
fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some(std::ffi::OsStr::new(autostart::CONFIGURE)) {
        let params: Vec<_> = args.map(|a| a.to_string_lossy().into_owned()).collect();
        std::process::exit(autostart::configure(&params));
    }
    let mode = first.as_ref().and_then(|s| s.to_str());
    if mode == Some("--cleanup-updates") {
        update::cache::cleanup();
        return;
    }
    if mode == Some("--install-wallpapers") {
        if update::media::installer().is_err() {
            std::process::exit(1);
        }
        return;
    }
    if mode == Some(update::install::APPLY) {
        update::install::run_helper();
        return;
    }
    let failed = mode == Some(update::install::FAILED);
    let after_update = failed || mode == Some(update::install::UPDATED);
    let logon = if after_update {
        if let Some(name) = args.next().and_then(|s| s.into_string().ok()) {
            update::install::cleanup(&name);
        }
        args.next().as_deref() == Some(std::ffi::OsStr::new(autostart::LOGON))
    } else {
        mode == Some(autostart::LOGON)
    };
    if let Err(e) = start(logon, after_update, failed) {
        eprintln!("{e:#}");
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(format!("StarDesk 启动失败\n{e:#}")),
                w!("StarDesk"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}
