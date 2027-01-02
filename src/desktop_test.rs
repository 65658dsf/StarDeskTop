//! Opt in on Windows. Uses an isolated profile and never sends commands to Wallpaper Engine.
use super::*;
mod outputs_test;
pub(crate) mod preview_perf;
mod review_test;
pub(crate) use outputs_test::engine_command;
struct HiddenParent;
impl HiddenParent {
    fn new(h: HWND) -> Self {
        assert!(!unsafe { IsWindowVisible(h) }.as_bool());
        native::TEST_PARENT.set(Some(h));
        Self
    }
}
impl Drop for HiddenParent {
    fn drop(&mut self) {
        native::TEST_PARENT.set(None);
    }
}

use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess};
fn memory() {
    unsafe {
        let mut mem = PROCESS_MEMORY_COUNTERS_EX2::default();
        let bytes = std::mem::size_of_val(&mem) as u32;
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut mem as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            bytes,
        )
        .unwrap();
        memory::verify(GetCurrentProcess(), 300_000_000).unwrap();
        assert!(mem.PeakWorkingSetSize <= 300_000_000);
        println!(
            "working set {:.1} MB, peak {:.1} MB, private commit {:.1} MB, private WS {:.1} MB",
            mem.WorkingSetSize as f64 / 1e6,
            mem.PeakWorkingSetSize as f64 / 1e6,
            mem.PrivateUsage as f64 / 1e6,
            mem.PrivateWorkingSetSize as f64 / 1e6
        );
    }
}
pub(crate) fn save_png(p: &std::path::Path, mut img: gpu::Pixels) -> Result<()> {
    for color in img.bytes.as_chunks_mut::<4>().0 {
        color.swap(0, 2);
        color[3] = 255;
    }
    let mut encoder = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(p)?),
        img.w,
        img.h,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&img.bytes)?;
    Ok(())
}

fn pump(d: &mut Desk, ms: u64) -> Result<()> {
    let now = Instant::now();
    while now.elapsed().as_millis() < ms as u128 {
        ensure!(d.pump()?);
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}
fn snapshot(d: &mut Desk, name: &str) -> Result<()> {
    d.dirty = true;
    d.render()?;
    let img = d.gpu.readback(&d.main.texture()?, 0)?;
    save_png(&d.data.join(name), img)
}
fn click(d: &mut Desk, name: &'static str, id: &str) -> Result<()> {
    click_window(d, d.main.hwnd, name, id)
}
fn click_window(d: &mut Desk, h: HWND, name: &'static str, id: &str) -> Result<()> {
    let hit = d.panel.hits[&(h.0 as usize)]
        .iter()
        // Match Ui::hit z-order, particularly the close button above the
        // full-screen dismiss backdrop.
        .rev()
        .find(|button| button.name == name && button.id == id)
        .with_context(|| format!("missing {name} {id}"))?;
    let [x, y, w, height] = hit.area;
    for cmd in ["down", "up"] {
        d.handle(
            h,
            serde_json::json!({"cmd":cmd,"x":x+w*0.5,"y":y+height*0.5}),
        )?;
    }
    Ok(())
}
fn show_in_background(h: HWND) -> Result<()> {
    unsafe {
        SetWindowPos(
            h,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE,
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "weather picker with an isolated profile and a hidden manager window"]
fn city_picker_roundtrip() -> Result<()> {
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    let _parent = HiddenParent::new(d.main.hwnd);
    d.panel.jump(view::STUDIO);
    d.panel.studio.tab = 5;
    println!("Weather picker screenshots at {}", d.data.display());
    let draw = |d: &mut Desk, name: &str| {
        d.main.wake();
        snapshot(d, name)
    };
    let pick = |d: &mut Desk, name: &str| -> Result<()> {
        let index = d
            .panel
            .studio
            .city
            .items
            .iter()
            .find(|&&i| studio::places::PLACES[i].name == name)
            .context("missing place")?;
        click(d, "studio", &format!("cityPick|{index}"))
    };
    d.studio_action("city")?;
    draw(&mut d, "country.png")?;
    ensure!(d.panel.studio.city.automatic);
    pick(&mut d, "中国")?;
    draw(&mut d, "province.png")?;
    pick(&mut d, "北京市")?;
    draw(&mut d, "district.png")?;
    pick(&mut d, "朝阳区")?;
    draw(&mut d, "selected.png")?;
    click(&mut d, "studio", "citySave")?;
    let saved = Config::read(&d.data)?.studio;
    ensure!(saved.manual_weather && saved.city == "北京市 · 朝阳区" && saved.city_point.is_some());
    d.studio_action("city")?;
    draw(&mut d, "reopen.png")?;
    click(&mut d, "citySearch", "")?;
    unsafe {
        SetWindowTextW(d.editor.as_ref().unwrap().hwnd, w!("南山"))?;
    }
    d.edited()?;
    draw(&mut d, "search.png")?;
    unsafe {
        SetWindowTextW(d.editor.as_ref().unwrap().hwnd, w!("深圳南山"))?;
    }
    d.edited()?;
    draw(&mut d, "compound.png")?;
    pick(&mut d, "南山区")?;
    ensure!(d.panel.studio.city.selection().unwrap().0 == "深圳市 · 南山区");
    draw(&mut d, "search-selected.png")?;
    click(&mut d, "dismiss", "")?;
    ensure!(d.cfg.studio == saved);
    d.studio_action("city")?;
    draw(&mut d, "cancel.png")?;
    click(&mut d, "studio", "cityAuto")?;
    d.cfg.widgets = vec!["weather".into()];
    d.widget_sync()?;
    d.panel.tools.position.test_fix = Some(Some((26.4059, 106.2561)));
    draw(&mut d, "auto.png")?;
    ensure!(d.panel.studio.city.automatic && d.cfg.studio.manual_weather);
    ensure!(d.panel.studio.city.selection().unwrap().0 == "安顺市 · 平坝区");
    ensure!(d.panel.tools.weather.city == saved.city);
    click(&mut d, "studio", "citySave")?;
    let automatic = Config::read(&d.data)?.studio;
    ensure!(!automatic.manual_weather && automatic.city_point == saved.city_point);
    d.studio_action("city")?;
    draw(&mut d, "auto-reopen.png")?;
    ensure!(d.panel.tools.weather.city == "安顺市 · 平坝区");
    d.panel.tools.position.refresh();
    d.panel.tools.position.test_fix = Some(None);
    draw(&mut d, "denied.png")?;
    ensure!(d.panel.tools.position.denied() && d.panel.tools.weather.city == saved.city);
    ensure!(d.panel.studio.city.selection().unwrap().0 == saved.city);
    click(&mut d, "studio", "cityAuto")?;
    draw(&mut d, "manual.png")?;
    ensure!(!d.panel.studio.city.automatic);
    click(&mut d, "dismiss", "")?;
    ensure!(d.cfg.studio == automatic);
    d.studio_action("city")?;
    draw(&mut d, "before-clear.png")?;
    click(&mut d, "studio", "cityClear")?;
    draw(&mut d, "clear.png")?;
    click(&mut d, "studio", "citySave")?;
    let cleared = Config::read(&d.data)?.studio;
    ensure!(cleared.manual_weather && cleared.city.is_empty() && cleared.city_point.is_none());
    Ok(())
}
// Drag inward from the top-left. Pass screen coordinates just like the
// captured Win32 pointer events, without moving the user's mouse.
fn resize_inward(d: &mut Desk, key: &str, dx: i32, dy: i32) -> Result<RECT> {
    let hwnd = d.widgets[key].hwnd;
    let r = native::bounds(hwnd)?;
    let inset = (10. * native::scale()) as i32;
    for (cmd, x, y) in [("down", 0, 0), ("pointer", dx, dy), ("up", dx, dy)] {
        d.handle(
            hwnd,
            serde_json::json!({"cmd":cmd,"x":10,"y":10,"sx":r.left+inset+x,"sy":r.top+inset+y,"free":true}),
        )?;
    }
    pump(d, 75)?;
    native::bounds(hwnd)
}

#[test]
#[ignore = "registers temporary desktop drop targets and launches an isolated argument recorder"]
fn file_drop_roundtrip() -> Result<()> {
    use std::fs;
    use windows::{
        core::Interface,
        Win32::{
            Graphics::Gdi::ClientToScreen,
            System::{Ole::*, SystemServices::MK_LBUTTON},
            UI::Shell::*,
        },
    };
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    println!("isolated drop profile {}", d.data.display());
    d.icons = None;
    d.cfg.auto_scan = false;
    // Shell PIDLs use native backslashes, including the test profile prefix.
    let folder = PathBuf::from(d.data.to_string_lossy().replace('/', r"\"));
    let exe = folder.join("Drop Probe.exe");
    let result = exe.with_extension("out");
    let shortcut = folder.join("测试编辑器.lnk");
    let docs = [
        folder.join("测试 文件 & 1.txt"),
        folder.join("第二份 (2).txt"),
    ];
    for path in &docs {
        fs::write(path, "untouched")?;
    }
    let source = d.data.join("drop_probe.rs");
    fs::write(
        &source,
        r#"#![windows_subsystem = "windows"]
        fn main() {
            let path = std::env::current_exe().unwrap().with_extension("out");
            std::fs::write(path, std::env::args().skip(1).collect::<Vec<_>>().join("\n")).unwrap();
        }"#,
    )?;
    ensure!(std::process::Command::new("rustc")
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .status()?
        .success());
    let check_args = |expected: &[&str]| -> Result<()> {
        let start = Instant::now();
        loop {
            if let Ok(record) = fs::read_to_string(&result) {
                if !record.is_empty() {
                    assert_eq!(record, expected.join("\n"));
                    fs::remove_file(&result)?;
                    return Ok(());
                }
            }
            ensure!(start.elapsed() < Duration::from_secs(4), "未收到文件参数");
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    let data: IDataObject = unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        link.SetArguments(w!("--profile test"))?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(shortcut.as_os_str()), true)?;
        let ids = docs
            .each_ref()
            .map(|p| ILCreateFromPathW(&HSTRING::from(p.as_os_str())).cast_const());
        ensure!(ids.iter().all(|id| !id.is_null()), "缺少测试文件 PIDL");
        let items = SHCreateShellItemArrayFromIDLists(&ids);
        for id in ids {
            CoTaskMemFree(Some(id.cast()));
        }
        items
            .context("无法创建 Shell 多选项")?
            .BindToHandler(None, &BHID_DataObject)
            .context("无法构建拖放数据")?
    };
    d.cfg.additions = vec![docs[0].clone(), exe.clone(), shortcut.clone()];
    d.entries = apps::scan(&d.cfg, &workers::Shutdown::default())
        .into_iter()
        .filter(|e| e.added)
        .collect();
    ensure!(d.entries.len() == 3);
    for e in &mut d.entries {
        assert_eq!(e.accepts_files, e.path != docs[0]);
        e.group = if e.is_app() { "开发工具" } else { "文档" }.into();
        e.auto.clone_from(&e.group);
    }
    let app = wallpaper::key(&shortcut);
    let direct = wallpaper::key(&exe);
    let doc = wallpaper::key(&docs[0]);
    let g = group_key("开发工具");
    let f = group_key("文档");
    d.cfg.widgets = vec![g.clone(), f.clone(), "custom".into()];
    d.cfg.custom_layout = vec![config::Tile {
        key: g.clone(),
        x: 0,
        y: 0,
        w: 12,
        h: 4,
    }];
    d.widget_sync().context("创建测试分组")?;
    let main = d.main.hwnd;
    show_in_background(main).context("显示图标整理窗口")?;
    d.change_page(2).context("切换到图标整理")?;
    pump(&mut d, 550).context("渲染图标整理")?;
    let center = |d: &Desk, hwnd: HWND, id: &str| -> Result<([f32; 2], POINTL)> {
        let hit = d.panel.hits[&(hwnd.0 as usize)]
            .iter()
            .find(|h| matches!(h.name, "launch" | "tileLaunch") && h.id == id)
            .context("找不到图标")?;
        let [x, y, w, h] = hit.area;
        let p = [x + w * 0.5, y + h * 0.5];
        let dpi = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.;
        let mut pt = POINT {
            x: (p[0] * dpi).round() as i32,
            y: (p[1] * dpi).round() as i32,
        };
        ensure!(unsafe { ClientToScreen(hwnd, &mut pt) }.as_bool());
        Ok((p, POINTL { x: pt.x, y: pt.y }))
    };
    let group = d.widgets[&g].hwnd;
    let from = d.widgets[&f].hwnd;
    let (_, on_app) = center(&d, group, &app)?;
    let files = docs.each_ref().map(|p| p.to_str().unwrap());
    let all = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
    for hwnd in [main, d.widgets["custom"].hwnd, group] {
        let s = if hwnd == main {
            &d.main
        } else {
            d.widgets.values().find(|s| s.hwnd == hwnd).unwrap()
        };
        let drop = s.drops.as_ref().context("缺少拖放注册")?.target();
        let (_, pt) = center(&d, hwnd, &app)?;
        unsafe {
            if hwnd == main {
                let (_, on_doc) = center(&d, main, &doc)?;
                let mut effect = all;
                drop.DragEnter(&data, MK_LBUTTON, on_doc, &mut effect)?;
                ensure!(effect == DROPEFFECT_NONE);
                effect = DROPEFFECT_COPY;
                drop.DragOver(MK_LBUTTON, pt, &mut effect)?;
                ensure!(effect == DROPEFFECT_COPY);
                effect = all;
                drop.Drop(&data, Default::default(), on_doc, &mut effect)?;
                ensure!(effect == DROPEFFECT_NONE);
            }
            let mut effect = DROPEFFECT_MOVE;
            drop.DragEnter(&data, MK_LBUTTON, pt, &mut effect)?;
            ensure!(effect == DROPEFFECT_NONE);
            effect = all;
            drop.DragOver(MK_LBUTTON, pt, &mut effect)?;
            ensure!(effect == DROPEFFECT_LINK);
            pump(&mut d, 40)?;
            ensure!(d.panel.file_hover == Some((hwnd, app.clone())));
            if hwnd == group {
                save_png(
                    &d.data.join("file-hover.png"),
                    d.gpu.readback(&d.widgets[&g].texture()?, 0)?,
                )?;
            }
            drop.DragLeave()?;
            pump(&mut d, 25)?;
            ensure!(d.panel.file_hover.is_none() && !result.exists());
            if hwnd == group {
                effect = all;
                drop.DragEnter(&data, MK_LBUTTON, pt, &mut effect)?;
                drop.Drop(&data, Default::default(), pt, &mut effect)?;
                ensure!(effect == DROPEFFECT_LINK);
            }
        }
    }
    pump(&mut d, 100)?;
    check_args(&["--profile", "test", files[0], files[1]])?;
    let (origin, _) = center(&d, from, &doc)?;
    d.handle(
        from,
        serde_json::json!({"cmd":"down","x":origin[0],"y":origin[1]}),
    )?;
    for cmd in ["pointer", "up"] {
        d.handle(
            from,
            serde_json::json!({"cmd":cmd,"sx":on_app.x,"sy":on_app.y}),
        )?;
    }
    check_args(&["--profile", "test", files[0]])?;
    let (start, _) = center(&d, main, &doc)?;
    let (end, _) = center(&d, main, &direct)?;
    for (cmd, p) in [("down", start), ("pointer", end), ("up", end)] {
        d.handle(main, serde_json::json!({"cmd":cmd,"x":p[0],"y":p[1]}))?;
    }
    check_args(&[files[0]])?;
    ensure!(!d.cfg.assignments.contains_key(&doc) && d.panel.file_hover.is_none());
    // A file can also be opened by a program in the very same group.
    d.app_action("assign", &doc, "开发工具")?;
    pump(&mut d, 100)?;
    let same = d.widgets[&g].hwnd;
    let (origin, _) = center(&d, same, &doc)?;
    let (_, destination) = center(&d, same, &direct)?;
    d.handle(
        same,
        serde_json::json!({"cmd":"down","x":origin[0],"y":origin[1]}),
    )?;
    for cmd in ["pointer", "up"] {
        d.handle(
            same,
            serde_json::json!({"cmd":cmd,"sx":destination.x,"sy":destination.y}),
        )?;
    }
    check_args(&[files[0]])?;
    ensure!(d.cfg.assignments[&doc] == "开发工具");
    for file in docs {
        ensure!(fs::read_to_string(file)? == "untouched");
    }
    println!("OLE, shortcut flags, multiple files, group and organizer drops OK");
    Ok(())
}

// Exercise the composited BGRA surface before Present. PNG screenshots
// discard the alpha channel that DWM uses on an extended Acrylic frame.
fn compositor_roundtrip(d: &mut Desk) -> Result<()> {
    let h = d.main.hwnd;
    let hwnd = h.0 as usize;
    let old = d.preview.take();
    ensure!(d.live.is_none());
    d.toggle_widget("clock")?;
    let mut bad = d.walls.iter().find(|w| w.id == "moon").unwrap().clone();
    bad.id = "missing".into();
    bad.file = d.data.join("missing.png");
    d.walls.push(bad);
    d.panel.selection = Some("missing".into());
    ensure!(d.sync_preview().is_err());
    d.panel.hits.clear();
    d.render()?;
    let clock = d.widgets["clock"].hwnd;
    // This test stays behind the user's windows. If DXGI deferred a frame,
    // allow the normal occlusion retry to complete before inspecting controls.
    let started = Instant::now();
    while !d.panel.hits.contains_key(&hwnd) || !d.panel.hits.contains_key(&(clock.0 as usize)) {
        ensure!(
            started.elapsed() < Duration::from_millis(750),
            "控件没有恢复 (visible={}, dirty={}, retry={:?})",
            d.visible,
            d.dirty,
            d.main.retry_delay()
        );
        pump(d, 10)?;
    }
    ensure!(d.panel.hits[&(clock.0 as usize)]
        .iter()
        .any(|hit| hit.name == "manage"));
    let controls = &d.panel.hits[&hwnd];
    ensure!(controls.iter().any(|hit| hit.name == "close"));
    ensure!(controls.iter().filter(|hit| hit.name == "nav").count() == view::NAV.len());
    println!(
        "Missing wallpaper: {} main controls + clock rendered",
        controls.len()
    );
    let search = controls
        .iter()
        .find(|hit| hit.name == "search")
        .unwrap()
        .area;
    d.panel.selection = None;
    d.walls.pop();
    d.panel.toast = None;
    check_page_frames(d, search)?;
    // Losing one widget must not stop the main surface. Then simulate a
    // failed target and verify a fresh target at the same window size.
    unsafe {
        DestroyWindow(clock)?;
    }
    d.widget_dirty = true;
    d.dirty = true;
    d.panel.hits.clear();
    d.render()?;
    ensure!(d.panel.hits.contains_key(&hwnd));
    d.render()?;
    let restored = d.widgets["clock"].hwnd;
    ensure!(restored != clock && d.panel.hits.contains_key(&(restored.0 as usize)));
    d.toggle_widget("clock")?;
    ensure!(!d
        .main
        .frame(&mut d.gpu, false, |_, _| bail!("test target loss"))?);
    ensure!(d.main.retry_delay().is_some());
    d.panel.hits.clear();
    d.dirty = true;
    pump(d, 230)?;
    ensure!(d.main.retry_delay().is_none() && d.panel.hits.contains_key(&hwnd));
    d.preview = old;
    d.change_page(0)?;
    pump(d, 300)?;
    for mode in [SW_HIDE, SW_HIDE, SW_SHOWMINNOACTIVE, SW_HIDE] {
        unsafe {
            let _ = ShowWindow(h, mode);
        }
        pump(d, 80)?;
        ensure!(!d.visible);
        d.panel.hits.remove(&hwnd);
        native::show(h);
        pump(d, 200)?;
        ensure!(d.visible && d.panel.hits[&hwnd].iter().any(|hit| hit.name == "search"));
    }
    for page in [1, 2, 5, 0, 3, 4, 1, 5, 2, 1, 0] {
        click(d, "nav", &page.to_string())?;
        pump(d, 29)?;
    }
    pump(d, 300)?;
    ensure!(!d.panel.animating() && d.panel.page == 0);
    ensure!(d.panel.hits[&hwnd].iter().any(|hit| hit.name == "search"));
    println!("Target recreation, widget recreation, 4 window restores and 11 rapid switches OK");
    Ok(())
}

fn check_page_frames(d: &mut Desk, search: gpu::Rect) -> Result<()> {
    let hwnd = d.main.hwnd.0 as usize;
    let model = view::Model {
        keeping: false,
        accent: None,
        autostart: &d.autostart,
        updates: &d.updates,
        fetching_defaults: false,
        displays: &d.outputs.devices,
        auto_pause: None,
        scene_preview: None,
        cfg: &d.cfg,
        walls: &d.walls,
        entries: &d.entries,
        active: None,
        paused: false,
        local: false,
        hidden: false,
        engine: false,
        acrylic: d.acrylic,
        stats: &d.sensor.stats,
    };
    let start = Instant::now();
    d.panel.navigate(1, start);
    for ms in [0, 38, 64, 80, 117, 180, 221, 260] {
        d.panel.advance(start + Duration::from_millis(ms));
        ensure!(d.main.frame(&mut d.gpu, false, |g, s| view::draw(
            g,
            s,
            &mut d.panel,
            &model,
            &d.fallback
        ))?);
        let p = d.gpu.readback(&d.main.texture()?, 0)?;
        let holes = p
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] != 255)
            .count();
        ensure!(holes == 0, "{ms}ms: {holes} non-opaque pixels");
        let hits = &d.panel.hits[&hwnd];
        ensure!(hits.iter().any(|hit| hit.name == "nav"));
        ensure!(
            hits.iter().any(|hit| hit.name == "widget") == (ms >= 40),
            "widget hit testing at {ms}ms"
        );
        if ms >= 80 {
            ensure!(
                d.panel.page == 1 && !d.panel.hits[&hwnd].iter().any(|hit| hit.name == "search")
            );
            // With a flat wallpaper the right half of the header has no
            // horizontal gradient. Compare the former search area with the
            // adjacent uncovered background on the same scanlines.
            let k = p.w as f32 / d.main.width;
            let [x, y, w, h] = search;
            let a = ((x + w * 0.5) * k) as usize;
            let b = ((x + w + 5.) * k) as usize;
            for row in (y * k) as usize..((y + h) * k) as usize {
                let line = &p.bytes[row * p.w as usize * 4..];
                ensure!(
                    line[a * 4..a * 4 + 3] == line[b * 4..b * 4 + 3],
                    "search residue at {ms}ms"
                );
            }
        }
    }
    println!("8 GPU frames opaque, search area clear after handoff");
    // The page handoff should not expose a much darker patch of raw wallpaper.
    // Sample the content region (excluding the header and permanent sidebar).
    let start = Instant::now();
    d.panel.navigate(5, start);
    let mut levels = Vec::new();
    let mut margin = None;
    for ms in [0, 20, 40, 60, 80, 240] {
        d.panel.advance(start + Duration::from_millis(ms));
        ensure!(d.main.frame(&mut d.gpu, false, |g, s| view::draw(
            g,
            s,
            &mut d.panel,
            &model,
            &d.fallback
        ))?);
        let p = d.gpu.readback(&d.main.texture()?, 0)?;
        // A whole-page average masks the flash in uncovered wallpaper.
        let pixel = p.bytes.as_chunks::<4>().0[(p.h / 2 * p.w + p.w - 3) as usize];
        let first = *margin.get_or_insert(pixel);
        ensure!(
            pixel
                .into_iter()
                .zip(first)
                .all(|(a, b)| a.abs_diff(b) <= 1),
            "background changed at {ms}ms: {pixel:?}"
        );
        let mut sum = 0.;
        let mut count = 0.;
        for y in (p.h / 5..p.h).step_by(9) {
            for x in (p.w / 4..p.w).step_by(9) {
                let i = ((y * p.w + x) * 4) as usize;
                let c = &p.bytes[i..i + 3];
                sum += c[0] as f32 * 0.0722 + c[1] as f32 * 0.7152 + c[2] as f32 * 0.2126;
                count += 1.;
            }
        }
        levels.push(sum / count);
    }
    ensure!(
        (levels[2] - (levels[0] + levels[5]) * 0.5).abs() < 2.,
        "handoff brightness {levels:?}"
    );
    Ok(())
}

// Palette indices 0 and 1, with per-frame delay in hundredths.
fn fixture_gif(root: &std::path::Path, delays: &[u8]) -> Result<Wall> {
    let mut bytes = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\xff\x00".to_vec();
    for (i, delay) in delays.iter().enumerate() {
        bytes.extend([
            0x21,
            0xf9,
            4,
            0,
            *delay,
            0,
            0,
            0,
            0x2c,
            0,
            0,
            0,
            0,
            1,
            0,
            1,
            0,
            0,
            2,
            2,
            if i % 2 == 0 { 0x44 } else { 0x4c },
            1,
            0,
        ]);
    }
    bytes.push(0x3b);
    let path = root.join(format!("frames-{}.gif", delays.len()));
    std::fs::write(&path, bytes)?;
    wallpaper::load(&path, "import")
}
#[test]
#[ignore = "tests Direct3D, WIC and Media Foundation with two invisible, unparented render targets"]
fn media_outputs_roundtrip() -> Result<()> {
    let _runtime = Runtime::new()?;
    let root = config::data_dir()?;
    let gif = |delays: &[u8]| fixture_gif(&root, delays);
    let gpu = Gpu::new()?;
    let still = gif(&[10])?;
    let mut poster = Background::open(&gpu, Some(&still))?;
    ensure!(poster.still() && !poster.animated() && !poster.update(&gpu)?);
    let anim = gif(&[4, 12])?;
    let info = library::Details::read(&anim);
    ensure!(
        info.resolution == Some((1, 1)) && info.seconds == Some(0.16) && info.rate == Some(12.5),
        "{}",
        info.describe()
    );
    let mut bg = Background::open(&gpu, Some(&anim))?;
    ensure!(bg.animated() && !bg.still());
    ensure!(poster.frame_delay(Instant::now()).is_none());
    bg.pause(true);
    ensure!(bg.frame_delay(Instant::now()).is_none());
    bg.pause(false);
    bg.prepare_cache()?;
    let start = Instant::now();
    let mut timeline = Vec::new();
    let mut polls = 0;
    while !bg.ended && start.elapsed() < Duration::from_secs(2) {
        if bg.update(&gpu)? && !bg.ended {
            timeline.push((bg.position, gpu.readback(&bg.tex.tex, 0)?.bytes));
        }
        if !bg.ended {
            polls += 1;
            let delay = bg
                .frame_delay(Instant::now())
                .context("missing animation delay")?;
            std::thread::sleep(delay);
        }
    }
    println!("GIF 160ms loop needed {polls} waits");
    ensure!(polls <= 8);
    ensure!(
        timeline.len() == 2
            && timeline[0].0 == 0
            && timeline[1].0 == 40
            && timeline[0].1 != timeline[1].1
    );
    ensure!(bg.loop_end == Some(160));
    let video = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui/videos/ningning-bridal.mp4");
    if !video.is_file() {
        println!("No bundled video. GIF tests passed.");
        return Ok(());
    }
    let file = wallpaper::load(&video, "import")?;
    let info = library::Details::read(&file);
    println!("Video metadata {}", info.describe());
    ensure!(
        info.resolution.is_some_and(|v| v.0 >= 3840)
            && info.rate.is_some()
            && info.seconds.is_some()
    );
    let small = media::video_cover(&video, &mut Some(gpu))?;
    ensure!(small.w.max(small.h) <= 396 && small.w > 150 && !small.bytes.is_empty());
    struct Hidden(HWND);
    impl Hidden {
        fn new(w: i32, h: i32) -> Result<Self> {
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    w,
                    h,
                    None,
                    None,
                    None,
                    None,
                )?
            };
            ensure!(!unsafe { IsWindowVisible(hwnd) }.as_bool());
            Ok(Self(hwnd))
        }
    }
    impl Drop for Hidden {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    let views = [Hidden::new(800, 450)?, Hidden::new(306, 520)?];
    let mut live = desktop_video::Video::open(&video)?;
    let mut frames = 0;
    let mut skipped = 0;
    let mut cap = display::Limiter::default();
    for _ in 0..40 {
        let update = live
            .decoder
            .advance(&live.ctx, None, |t| cap.accept(t, 15))?;
        if matches!(update, video::Update::Skipped) {
            skipped += 1;
        }
        if let video::Update::Frame(_) = update {
            for window in &views {
                live.draw(window.0)?;
            }
            frames += 1;
            if frames == 2 {
                live.discard_targets();
            }
            if frames == 4 {
                break;
            }
        }
    }
    println!(
        "At 15 FPS, drew {frames} frames on both outputs and skipped {skipped} texture uploads"
    );
    ensure!(frames == 4 && skipped >= 6);
    Ok(())
}

#[test]
#[ignore = "renders the new UI with Direct3D in a hidden manager and a temporary profile"]
fn studio_roundtrip() -> Result<()> {
    // Leave the user's visible manager, wallpaper, global keys and taskbar untouched.
    ensure!(!config::data_dir()?.join("settings.json").exists());
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    let h = d.main.hwnd;
    ensure!(!unsafe { IsWindowVisible(h) }.as_bool());
    ensure!(d.cfg.widgets.is_empty() && d.cfg.current.is_none());
    d.walls.retain(|v| v.source != "system");
    println!("Rendered test snapshots at {}", d.data.display());
    let render = |d: &mut Desk| -> Result<()> {
        d.main.wake();
        d.dirty = true;
        d.render()?;
        Ok(())
    };
    let take = |d: &mut Desk, n: &str| -> Result<()> {
        d.main.wake();
        snapshot(d, n)
    };
    let button = |d: &mut Desk, cmd: &str| -> Result<()> {
        render(d)?;
        click(d, "studio", cmd)
    };
    let submit = |d: &mut Desk, v: &str| -> Result<()> {
        render(d)?;
        let edit = d.editor.as_ref().context("input was not focused")?;
        unsafe {
            SetWindowTextW(edit.hwnd, &windows::core::HSTRING::from(v))?;
        }
        button(d, "submit")
    };
    d.panel.selection = Some("wind".into());
    d.sync_preview()?;
    d.panel.jump(view::STUDIO);
    d.studio_action("onboard|0")?;
    take(&mut d, "welcome.png")?;
    button(&mut d, "onboard|1")?;
    button(&mut d, "onboard|2")?;
    button(&mut d, "start|wall")?;
    d.panel.jump(view::STUDIO);
    d.panel.selection = Some("wind".into());
    d.sync_preview()?;
    button(&mut d, "save")?;
    take(&mut d, "profile-prompt.png")?;
    submit(&mut d, "测试桌面")?;
    ensure!(d.cfg.studio.profiles[0].name == "测试桌面");
    button(&mut d, "template|work")?;
    button(&mut d, "template|game")?;
    button(&mut d, "template|night")?;
    d.panel.toast = None;
    button(&mut d, "at|0")?;
    submit(&mut d, "08:35")?;
    button(&mut d, "process|0")?;
    submit(&mut d, "example.exe")?;
    ensure!(d.cfg.studio.profiles[0].rule.time == Some(515));
    ensure!(d.cfg.studio.profiles[0].rule.process == "example.exe");
    take(&mut d, "profiles.png")?;
    button(&mut d, "tab|1")?;
    button(&mut d, "pick|day")?;
    take(&mut d, "chooser.png")?;
    button(&mut d, "choose|wind")?;
    button(&mut d, "pick|night")?;
    button(&mut d, "choose|moon")?;
    button(&mut d, "rotation|day")?;
    ensure!(d.cfg.studio.playlist.scheduled(12 * 60) == Some("wind"));
    d.studio_action("rotation|off")?;
    d.studio_action("pick|playlist")?;
    button(&mut d, "choose|moon")?;
    button(&mut d, "choose|city")?;
    button(&mut d, "choose|wind")?;
    render(&mut d)?;
    click(&mut d, "dismiss", "")?;
    d.studio_action("moveUp|1")?;
    ensure!(d.cfg.studio.playlist.items == ["city", "moon", "wind"]);
    d.studio_action("removeItem|0")?;
    take(&mut d, "playback.png")?;
    button(&mut d, "tab|2")?;
    button(&mut d, "display|separate")?;
    take(&mut d, "displays.png")?;
    button(&mut d, "tab|3")?;
    button(&mut d, "style|opacity-")?;
    button(&mut d, "style|radius-")?;
    button(&mut d, "style|glass-")?;
    button(&mut d, "style|font")?;
    d.studio_action("style|tint")?;
    submit(&mut d, "#786AB3")?;
    let theme = d.cfg.studio.style("clock");
    ensure!(theme.radius() == 16 && theme.font == 1 && theme.tint == Some(0x786ab3));
    ensure!(d.cfg.studio.style("note") == Default::default());
    take(&mut d, "appearance.png")?;
    button(&mut d, "tab|4")?;
    button(&mut d, "key|0")?;
    review_test::chord(&mut d, &[VK_CONTROL, VK_SHIFT, VK_F5])?;
    render(&mut d)?;
    click(&mut d, "confirm", "prev")?;
    ensure!(shortcuts::binding(&d.cfg.studio, 0) == "Ctrl+Shift+F5");
    button(&mut d, "tab|5")?;
    button(&mut d, "task")?;
    submit(&mut d, "整理工作区")?;
    d.studio_action("done|0")?;
    ensure!(d.cfg.studio.tasks[0].done);
    d.studio_action("timer|countdown")?;
    ensure!(d.panel.tools.countdown.running());
    d.studio_action("timer|reset")?;
    button(&mut d, "tab|6")?;
    button(&mut d, "report")?;
    render(&mut d)?;
    click(&mut d, "dismiss", "")?;
    d.show_details("moon")?;
    for _ in 0..50 {
        render(&mut d)?;
        if d.panel.files.details.contains_key("moon") {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    ensure!(d
        .panel
        .files
        .details
        .get("moon")
        .and_then(|d| d.resolution)
        .is_some());
    button(&mut d, "tags|moon")?;
    submit(&mut d, "夜景，备用,夜景")?;
    ensure!(d.cfg.studio.tags["moon"] == ["夜景", "备用"]);
    take(&mut d, "details.png")?;
    click(&mut d, "dismiss", "")?;
    d.cfg.export(&d.data.join("copy.json"))?;
    let backup = Config::import(&d.data.join("copy.json"))?;
    ensure!(backup.studio == d.cfg.studio);
    for (width, height) in [(1150, 765), (880, 610)] {
        unsafe {
            SetWindowPos(
                h,
                None,
                0,
                0,
                (width as f64 * native::scale()) as i32,
                (height as f64 * native::scale()) as i32,
                SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
            )?;
        }
        d.panel.jump(view::STUDIO);
        for i in 0..studio::TABS.len() {
            button(&mut d, &format!("tab|{i}"))?;
            ensure!(d.panel.studio.tab == i);
            take(&mut d, &format!("page-{width}-{i}.png"))?;
        }
        d.panel.jump(1);
        take(&mut d, &format!("widgets-{width}.png"))?;
        d.panel.scroll = d.panel.limit;
        d.panel.goal = d.panel.limit;
        take(&mut d, &format!("tools-{width}.png"))?;
        button(&mut d, "media|toggle")?;
        d.panel.jump(0);
        d.panel.selection = Some("wind".into());
        d.sync_preview()?;
        d.panel.files.import = crate::library::Progress {
            running: true,
            total: 50,
            completed: 27,
            ..Default::default()
        };
        take(&mut d, &format!("library-{width}.png"))?;
        d.panel.files.import = Default::default();
    }
    ensure!(!unsafe { IsWindowVisible(h) }.as_bool());
    Ok(())
}

#[test]
#[ignore = "renders the manager in an isolated profile without changing the desktop"]
fn manager_transitions() -> Result<()> {
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    let hwnd = d.main.hwnd.0 as usize;
    show_in_background(d.main.hwnd)?;
    pump(&mut d, 350)?;
    let control = |d: &Desk, name: &str| {
        d.panel.hits[&hwnd]
            .iter()
            .find(|h| h.name == name)
            .map(|h| h.area)
    };
    let search = control(&d, "search").context("missing search")?;
    let closed = control(&d, "expand").context("missing shelf")?;
    click(&mut d, "expand", "")?;
    ensure!(d.panel.animating());
    pump(&mut d, 300)?;
    let open = control(&d, "expand").context("missing expanded shelf")?;
    ensure!(open[1] < closed[1]);
    click(&mut d, "expand", "")?;
    pump(&mut d, 300)?;
    ensure!(control(&d, "expand") == Some(closed));
    click(&mut d, "filter", "1")?;
    pump(&mut d, 250)?;
    ensure!(d.panel.hits[&hwnd]
        .iter()
        .any(|h| h.name == "select" && h.id == "ningning-bridal"));
    ensure!(!d.panel.hits[&hwnd]
        .iter()
        .any(|h| h.name == "select" && h.id == "moon"));
    check_page_frames(&mut d, search)?;
    click(&mut d, "nav", "2")?;
    pump(&mut d, 250)?;
    for filter in ["1", "2", "0"] {
        click(&mut d, "filter", filter)?;
        ensure!(d.panel.animating());
        pump(&mut d, 25)?;
    }
    for page in ["1", "2", "5", "3", "0"] {
        click(&mut d, "nav", page)?;
        pump(&mut d, 25)?;
    }
    pump(&mut d, 300)?;
    ensure!(!d.panel.animating() && d.panel.page == 0);
    ensure!(control(&d, "expand") == Some(closed));
    Ok(())
}

fn check_flow_scroll(d: &mut Desk) -> Result<()> {
    let h = d.main.hwnd;
    let key = h.0 as usize;
    let targets = &d.panel.hits[&key];
    let [x, y, w, height] = targets
        .iter()
        .find(|v| v.name == "scrollbar")
        .context("missing icon scrollbar")?
        .area;
    ensure!(d.panel.limit > 0. && d.panel.scroll == 0.);
    ensure!(targets
        .iter()
        .filter(|v| v.name == "drop")
        .all(|v| v.area[0] + v.area[2] <= x));
    snapshot(d, "flow.png")?;
    let click_rail = |d: &mut Desk, cmd: &str, dy: f32| -> Result<()> {
        d.handle(h, serde_json::json!({"cmd":cmd, "x":x+w*0.5, "y":y+dy}))?;
        Ok(())
    };
    click_rail(d, "down", 6.)?;
    click_rail(d, "pointer", height + 30.)?;
    ensure!(d.panel.scroll == d.panel.limit && d.panel.drag.is_none());
    click_rail(d, "up", height + 30.)?;
    pump(d, 55)?;
    ensure!(d.panel.hits[&key]
        .iter()
        .any(|v| v.name == "launch" && v.id == "文档 21"));
    let bottom = d.panel.scroll;
    click(d, "assign", "文档 21")?;
    pump(d, 45)?;
    d.handle(h, serde_json::json!({"cmd":"wheel","amount":120}))?;
    d.action(
        h,
        Hit {
            name: "dismiss",
            ..Default::default()
        },
    )?;
    pump(d, 55)?;
    ensure!(d.panel.scroll == bottom, "group dialog moved the page");
    for cmd in ["down", "up"] {
        click_rail(d, cmd, 3.)?;
    }
    pump(d, 160)?;
    ensure!(d.panel.scroll < bottom, "track click didn't page up");
    d.panel.query = "开发工具".into();
    d.dirty = true;
    d.render()?;
    ensure!(d.panel.scroll == 0. && d.panel.limit == 0.);
    ensure!(!d.panel.hits[&key].iter().any(|v| v.name == "scrollbar"));
    d.panel.query.clear();
    d.dirty = true;
    d.render()?;
    println!("Icon layout, scrollbar drag, track click, modal and search reflow OK");
    Ok(())
}

fn desktop_interactions(d: &mut Desk) -> Result<()> {
    const SOURCE: &str = "apps:开发工具";
    const DEST: &str = "apps:文档";
    let source = d.widgets[SOURCE].hwnd;
    let target = d.widgets[DEST].hwnd;
    let original = native::bounds(target)?;
    let dev_pos = d.cfg.positions[SOURCE];
    let sizes = d.cfg.sizes.clone();
    let send = |d: &mut Desk, cmd: &str, x: f32, y: f32| {
        d.handle(source, serde_json::json!({"cmd":cmd,"x":x,"y":y}))
    };
    send(d, "pointer", 60., 24.)?;
    d.render()?;
    save_png(
        &d.data.join("title-hover.png"),
        d.gpu.readback(&d.widgets[SOURCE].texture()?, 0)?,
    )?;
    click_window(d, source, "editGroup", "开发工具")?;
    pump(d, 80)?;
    let editor = d.group_editor.as_ref().context("分组编辑弹窗未打开")?;
    let input = editor.input.hwnd;
    let dialog = editor.screen.hwnd;
    let button = |d: &mut Desk, x: f32, y: f32| -> Result<()> {
        for cmd in ["down", "up"] {
            d.handle(dialog, serde_json::json!({"cmd":cmd,"x":x,"y":y}))?;
        }
        Ok(())
    };
    unsafe {
        SetWindowTextW(input, w!("办公学习"))?;
    }
    button(d, 311., 308.)?;
    ensure!(d.group_editor.is_some() && d.cfg.group_styles.is_empty());
    unsafe {
        SetWindowTextW(input, w!("编程"))?;
    }
    button(d, 80., 230.)?;
    pump(d, 50)?;
    button(d, 311., 308.)?;
    pump(d, 80)?;
    let saved = Config::read(&d.data)?;
    ensure!(d.group_editor.is_none() && saved.group_label("开发工具") == "编程");
    ensure!(group_edit::icon(&saved, "开发工具").0 == "star" && saved.pinned("开发工具"));
    ensure!(saved.positions[SOURCE] == dev_pos && d.widgets[SOURCE].hwnd == source);
    ensure!(group_edit::validate(&saved, None, "编程").is_err());

    for key in ["system", "note", "calendar", "clock", "custom"] {
        let mut hwnd = d.widgets[key].hwnd;
        let before = native::bounds(hwnd)?;
        click_window(d, hwnd, "collapse", key)?;
        pump(d, 55)?;
        ensure!(d.cfg.collapsed.contains(key) && (d.widgets[key].height - 48.).abs() < 1.);
        if key == "clock" {
            d.toggle_widget(key)?;
            d.toggle_widget(key)?;
            pump(d, 75)?;
            hwnd = d.widgets[key].hwnd;
            ensure!(
                (d.widgets[key].height - 48.).abs() < 1.
                    && Config::read(&d.data)?.collapsed.contains(key)
            );
        }
        click_window(d, hwnd, "collapse", key)?;
        pump(d, 55)?;
        ensure!(native::bounds(hwnd)? == before && !d.cfg.collapsed.contains(key));
    }
    click_window(d, target, "collapse", DEST)?;
    pump(d, 80)?;
    ensure!(Config::read(&d.data)?.collapsed.contains(DEST));
    ensure!(d.panel.hits[&(target.0 as usize)]
        .iter()
        .all(|b| b.name != "launch"));
    let folded = native::bounds(target)?;
    ensure!(
        (d.widgets[DEST].height - 48.).abs() < 1.
            && folded.top == original.top
            && folded.left == original.left
    );
    let point = [50., 78.];
    send(d, "pointer", point[0], point[1])?;
    d.render()?;
    ensure!(d.panel.widget_mouse == Some((source, point)));
    save_png(
        &d.data.join("hover.png"),
        d.gpu.readback(&d.widgets[SOURCE].texture()?, 0)?,
    )?;
    send(d, "leave", 0., 0.)?;
    ensure!(d.panel.widget_mouse.is_none());
    send(d, "down", point[0], point[1])?;
    send(d, "pointer", -5000., -5000.)?;
    send(d, "up", -5000., -5000.)?;
    ensure!(d.panel.icon_press.is_none() && !d.cfg.assignments.contains_key("开发工具 01"));
    send(d, "down", point[0], point[1])?;
    let press = d.panel.icon_press.as_mut().context("未记录图标按下")?;
    ensure!(press.id == "开发工具 01" && !press.dragging);
    press.since -= Duration::from_millis(320);
    d.render()?;
    ensure!(d.panel.icon_press.as_ref().is_some_and(|p| p.dragging) && d.drag_preview.is_some());
    let dest_event = |cmd: &str| serde_json::json!({"cmd":cmd,"sx":folded.left+95,"sy":folded.top+31,"x":600.,"y":20.});
    d.handle(source, dest_event("pointer"))?;
    d.render()?;
    ensure!(d
        .panel
        .icon_press
        .as_ref()
        .is_some_and(|p| p.target == Some(target)));
    save_png(
        &d.data.join("folded-drop.png"),
        d.gpu.readback(&d.widgets[DEST].texture()?, 0)?,
    )?;
    d.handle(source, dest_event("up"))?;
    pump(d, 80)?;
    ensure!(d.panel.icon_press.is_none() && d.drag_preview.is_none());
    ensure!(Config::read(&d.data)?.assignments["开发工具 01"] == "文档");
    ensure!(d.cfg.collapsed.contains(DEST) && d.cfg.sizes == sizes);
    ensure!(
        d.panel.group_pages["文档"] == 1,
        "收起状态下应按展开尺寸计算页码"
    );
    d.handle(target, serde_json::json!({"cmd":"wheel","amount":120}))?;
    ensure!(d.panel.group_pages["文档"] == 1);
    click_window(d, target, "collapse", DEST)?;
    pump(d, 80)?;
    ensure!(
        native::bounds(target)? == original && !Config::read(&d.data)?.collapsed.contains(DEST)
    );
    ensure!(d.panel.hits[&(target.0 as usize)]
        .iter()
        .any(|b| b.name == "launch" && b.id == "开发工具 01"));
    d.app_action("assign", "开发工具 01", "")?;
    d.panel.group_pages.remove("文档");
    pump(d, 80)?;
    click_window(d, source, "editGroup", "开发工具")?;
    for cmd in ["down", "up"] {
        d.group_editor_event(cmd, [65., 310.])?;
    }
    d.group_editor_event("saveEditor", [0.; 2])?;
    ensure!(d.cfg.group_styles.is_empty());

    // A title drag must move the card, never open the editor. Escape
    // restores the original bounds after both snapping and Alt bypass.
    let bounds = native::bounds(source)?;
    let area = native::workarea();
    let start_x = bounds.left + 75;
    let start_y = bounds.top + 36;
    d.handle(
        source,
        serde_json::json!({"cmd":"down","x":50.,"y":24.,"sx":start_x,"sy":start_y}),
    )?;
    let to = |free| serde_json::json!({"cmd":"pointer","x":50.,"y":24.,"sx":area.left+78,"sy":area.top+40,"free":free});
    d.handle(source, to(false))?;
    let snapped = native::bounds(source)?;
    ensure!(
        snapped.left == area.left && snapped.top == area.top,
        "未吸附工作区边界"
    );
    ensure!(d
        .cursor
        .as_ref()
        .and_then(|c| c.guides.as_ref())
        .is_some_and(guides::Guides::has_overlay));
    d.handle(source, to(true))?;
    let free = native::bounds(source)?;
    ensure!(free.left == area.left + 3 && free.top == area.top + 4);
    d.key(&MSG {
        hwnd: source,
        message: WM_KEYDOWN,
        wParam: WPARAM(VK_ESCAPE.0 as usize),
        ..Default::default()
    })?;
    ensure!(d.cursor.is_none() && d.group_editor.is_none() && native::bounds(source)? == bounds);
    pump(d, 80)?;
    println!("All widget fold/restore, hover, group edit, drag into collapsed group, alignment, Alt and Esc OK");
    Ok(())
}

fn group_roundtrip(d: &mut Desk) -> Result<()> {
    let real = std::mem::take(&mut d.entries);
    let auto_scan = d.cfg.auto_scan;
    d.cfg.auto_scan = false;
    for (name, num) in [("办公学习", 18), ("文档", 21), ("开发工具", 2), ("视频", 1)] {
        for i in 1..=num {
            let title = format!("{name} {i:02}");
            d.entries.push(apps::Entry {
                id: title.clone(),
                title,
                path: PathBuf::new(),
                auto: name.into(),
                application: matches!(name, "办公学习" | "开发工具"),
                accepts_files: false,
                group: name.into(),
                icon: String::new(),
                added: false,
            });
        }
    }
    d.panel.toast = None;
    d.change_page(1)?;
    pump(d, 300)?;
    click(d, "pickGroups", "")?;
    pump(d, 70)?;
    for name in ["办公学习", "文档", "开发工具"] {
        click(d, "pinGroup", name)?;
        pump(d, 80)?;
        ensure!(d.cfg.pinned(name));
    }
    ensure!(d.widgets.len() == WIDGETS.len() + 3);
    snapshot(d, "group-picker.png")?;
    click(d, "dismiss", "")?;
    pump(d, 80)?;
    let source = d.widgets["apps:开发工具"].hwnd;
    // Keep the .lnk case deterministic. The first shortcut on the actual
    // desktop can depend on an unavailable target or a slow Shell handler.
    let shortcut = d.data.join("StarDesk Test.lnk");
    unsafe {
        use windows::{
            core::Interface,
            Win32::UI::Shell::{IShellLinkW, ShellLink},
        };
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(std::env::current_exe()?.as_os_str()))?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(shortcut.as_os_str()), true)?;
    }
    for file in [d.data.clone(), d.data.join("settings.json"), shortcut] {
        let kind = wallpaper::extension(&file);
        d.entries
            .iter_mut()
            .find(|e| e.id == "开发工具 01")
            .unwrap()
            .path = file;
        for style in [config::MenuStyle::Classic, config::MenuStyle::Compact] {
            d.cfg.menu_style = style;
            d.handle(
                source,
                serde_json::json!({"cmd":"context","x":50.,"y":78.,"sx":2550,"sy":1550}),
            )?;
            let menu = d.shell_menu.take().context("分组图标无法打开菜单")?;
            let start = Instant::now();
            loop {
                if let Ok(result) = menu.try_recv() {
                    ensure!(
                        matches!(result?, shell_menu::Outcome::Dismissed)
                            && d.panel.icon_press.is_none()
                    );
                    println!("{style:?} menu opened and dismissed ({kind})");
                    break;
                }
                ensure!(start.elapsed() < Duration::from_secs(6), "右键菜单超时");
                pump(d, 15)?;
            }
        }
        d.cfg.menu_style = config::MenuStyle::Auto;
    }
    desktop_interactions(d)?;
    let app = d.widgets["apps:办公学习"].hwnd;
    let doc = d.widgets["apps:文档"].hwnd;
    let screen = &d.widgets["apps:文档"];
    save_png(
        &d.data.join("group-card.png"),
        d.gpu.readback(&screen.texture()?, 0)?,
    )?;
    let a = native::bounds(app)?;
    let b = native::bounds(doc)?;
    ensure!(app != doc && (a.left != b.left || a.top != b.top));
    d.handle(doc, serde_json::json!({"cmd":"wheel","amount":-120}))?;
    pump(d, 80)?;
    ensure!(d.panel.group_pages.get("办公学习").copied().unwrap_or(0) == 0);
    ensure!(d.panel.group_pages["文档"] == 1);
    ensure!(d.panel.hits[&(doc.0 as usize)]
        .iter()
        .any(|h| h.name == "launch" && h.id == "文档 17"));
    click_window(d, app, "groupNext", "办公学习")?;
    click_window(d, doc, "groupPrev", "文档")?;
    pump(d, 80)?;
    ensure!(d.panel.group_pages["文档"] == 0 && d.panel.group_pages["办公学习"] == 1);
    let dx = (57. * native::scale()) as i32;
    let dy = (53. * native::scale()) as i32;
    let shrunk = resize_inward(d, "apps:文档", dx, dy)?;
    ensure!(
        shrunk.left == b.left + dx
            && shrunk.top == b.top + dy
            && shrunk.bottom == b.bottom
            && shrunk.right == b.right,
        "edge resize failed"
    );
    ensure!(native::bounds(app)? == a, "resized the wrong group");
    let size = d.cfg.sizes["apps:文档"];
    click_window(d, doc, "collapse", "apps:文档")?;
    pump(d, 75)?;
    ensure!(d.cfg.collapsed.contains("apps:文档"));
    click_window(d, doc, "collapse", "apps:文档")?;
    pump(d, 75)?;
    let expanded = native::bounds(doc)?;
    ensure!(
        expanded.left == shrunk.left
            && expanded.top == shrunk.top
            && (expanded.right - shrunk.right).abs() <= 1
            && (expanded.bottom - shrunk.bottom).abs() <= 1
    );
    ensure!(Config::read(&d.data)?.sizes["apps:文档"] == size);
    ensure!(config::group_grid(size.0 as f32, size.1 as f32, 21).0 == 3);
    ensure!(
        d.panel.hits[&(doc.0 as usize)]
            .iter()
            .filter(|h| h.name == "launch")
            .count()
            == 9
    );
    let lock = Hit {
        name: "lock",
        ..Default::default()
    };
    d.action(d.main.hwnd, lock.clone())?;
    ensure!(
        resize_inward(d, "apps:文档", 17, 17)? == expanded,
        "lock failed"
    );
    d.action(d.main.hwnd, lock)?;
    for key in ["clock", "calendar", "note", "system", "custom"] {
        let before = native::bounds(d.widgets[key].hwnd)?;
        let after = resize_inward(d, key, 9, 5)?;
        ensure!(
            before.left + 9 == after.left && before.top + 5 == after.top,
            "failed resize {key}"
        );
    }
    println!("Widget resize, reflow and lock OK");
    let pos = native::place(doc, b.left + 11, b.top + 9)?;
    d.cfg.positions.insert("apps:文档".into(), pos);
    click_window(d, doc, "pinGroup", "文档")?;
    ensure!(!d.cfg.pinned("文档") && d.widgets["apps:办公学习"].hwnd == app);
    ensure!(d.panel.group_pages["办公学习"] == 1);
    d.change_page(2)?;
    pump(d, 300)?;
    check_flow_scroll(d)?;
    click(d, "filter", "2")?;
    pump(d, 60)?;
    let main = d.main.hwnd.0 as usize;
    let launched = d.panel.hits[&main]
        .iter()
        .filter(|h| h.name == "launch")
        .collect::<Vec<_>>();
    ensure!(!launched.is_empty() && !launched.iter().any(|v| v.id.starts_with("办公学习")));
    click(d, "pinGroup", "文档")?;
    pump(d, 80)?;
    let r = native::bounds(d.widgets["apps:文档"].hwnd)?;
    ensure!((r.left, r.top) == pos);
    ensure!(((r.right - r.left) - (shrunk.right - shrunk.left)).abs() <= 1);
    ensure!(((r.bottom - r.top) - (shrunk.bottom - shrunk.top)).abs() <= 1);
    let saved = Config::read(&d.data)?;
    ensure!(saved.sizes["apps:文档"] == size);
    ensure!(saved.pinned_groups().count() == 3 && saved.positions["apps:文档"] == pos);
    click(d, "filter", "1")?;
    pump(d, 80)?;
    let launch = d.panel.hits[&main]
        .iter()
        .filter(|h| h.name == "launch")
        .collect::<Vec<_>>();
    ensure!(
        !launch.is_empty()
            && launch
                .iter()
                .all(|h| h.id.starts_with("办公学习") || h.id.starts_with("开发工具"))
    );
    d.app_action("group", "", "资料集")?;
    d.app_action("assign", "文档 01", "资料集")?;
    d.toggle_widget(&group_key("资料集"))?;
    ensure!(d.widgets.contains_key("apps:资料集"));
    d.app_action("deleteGroup", "", "资料集")?;
    ensure!(!d.widgets.contains_key("apps:资料集") && !d.cfg.positions.contains_key("apps:资料集"));
    d.action(
        d.main.hwnd,
        Hit {
            name: "resetWidgets",
            ..Default::default()
        },
    )?;
    ensure!(d.cfg.sizes.is_empty());
    d.cfg.auto_scan = auto_scan;
    d.entries = real;
    if !d.entries.iter().any(|e| e.group == "文档") && d.entries.iter().any(|e| e.group == "游戏")
    {
        d.toggle_widget(&group_key("文档"))?;
        d.toggle_widget(&group_key("游戏"))?;
    }
    d.regroup();
    d.widget_sync()?;
    d.change_page(0)?;
    d.panel.toast = None;
    pump(d, 350)?;
    println!(
        "Multiple native desktop groups, independent pages, filters, persistence and deletion OK"
    );
    Ok(())
}
// Read the actual composited edges of the test owner, not its swap chain.
// A modal dialog runs its own message loop and can repaint over the last frame.
fn owner_edges(h: HWND) -> Result<usize> {
    use windows::Win32::Graphics::{Dwm::DwmFlush, Gdi::*};
    unsafe {
        DwmFlush()?;
        let r = native::bounds(h)?;
        let mut count = 0;
        let mut white = 0;
        let dc = GetDC(None);
        for i in [70, 134, 209, 310] {
            for inset in [3, 5, 7] {
                for (x, y) in [
                    (r.left + i, r.top + inset),
                    (r.left + i, r.bottom - 1 - inset),
                    (r.left + inset, r.top + i),
                    (r.right - 1 - inset, r.top + i),
                ] {
                    if WindowFromPoint(POINT { x, y }) != h && IsWindowEnabled(h).as_bool() {
                        continue;
                    }
                    let color = GetPixel(dc, x, y).0;
                    if color == u32::MAX {
                        continue;
                    }
                    count += 1;
                    if color.to_le_bytes()[..3].iter().all(|c| *c > 245) {
                        white += 1;
                    }
                }
            }
        }
        let _ = ReleaseDC(None, dc);
        println!("Owner edge pixels: {white} white out of {count}");
        ensure!(count >= 24, "测试窗口被遮挡");
        Ok(white)
    }
}

#[test]
#[ignore = "briefly opens and cancels a real Windows file picker in a test instance"]
fn picker_roundtrip() -> Result<()> {
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    let h = d.main.hwnd;
    d.panel.selection = Some("moon".into());
    d.sync_preview()?;
    d.render()?;
    unsafe {
        SetWindowPos(
            h,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_SHOWWINDOW | SWP_NOSIZE | SWP_NOMOVE,
        )?;
        let _ = SetForegroundWindow(h);
        let _ = SetActiveWindow(h);
    }
    pump(&mut d, 450)?;
    ensure!(unsafe { GetActiveWindow() == h }, "测试窗口没有激活");
    let before = owner_edges(h)?;
    let pos = native::bounds(h)?;
    let handle = h.0 as usize;
    let observer = std::thread::spawn(move || -> Result<usize> {
        let start = Instant::now();
        let h = HWND(handle as _);
        loop {
            std::thread::sleep(Duration::from_millis(45));
            unsafe {
                if !IsWindowEnabled(h).as_bool() {
                    if let Ok(dialog) = GetWindow(h, GW_ENABLEDPOPUP) {
                        let mut pid = 0;
                        GetWindowThreadProcessId(dialog, Some(&mut pid));
                        if dialog != h
                            && pid == std::process::id()
                            && GetWindow(dialog, GW_OWNER) == Ok(h)
                            && IsWindowVisible(dialog).as_bool()
                        {
                            std::thread::sleep(Duration::from_millis(350));
                            let edge = owner_edges(h);
                            PostMessageW(Some(dialog), WM_CLOSE, WPARAM(0), LPARAM(0))?;
                            return edge;
                        }
                    }
                }
            }
            ensure!(
                start.elapsed() < Duration::from_secs(6),
                "未找到测试文件窗口"
            );
        }
    });
    ensure!(native::pick(h, false, false)?.is_empty());
    let during = observer.join().unwrap()?;
    pump(&mut d, 200)?;
    let after = owner_edges(h)?;
    ensure!(native::bounds(h)? == pos && unsafe { IsWindowEnabled(h).as_bool() });
    ensure!(
        before < 4 && during < 4 && after < 4,
        "文件选择器导致主窗口白边"
    );
    Ok(())
}

#[test]
#[ignore = "previews the bundled 4K video and briefly plays it on an isolated desktop layer"]
fn builtin_video_roundtrip() -> Result<()> {
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    println!("isolated video test {}", d.data.display());
    let id = "ningning-bridal";
    let wall = d
        .walls
        .iter()
        .find(|w| w.id == id)
        .context("内置视频缺失")?;
    ensure!(wall.source == "builtin" && wall.kind == "video");
    ensure!(wall.preview.as_ref().is_some_and(|p| p.is_file()));
    ensure!(d.cfg.imports.is_empty() && d.cfg.current.is_none());
    let size = video::Decoder::open(&d.gpu.device, &wall.file, None)?.size;
    ensure!(size == (3840, 2160));
    show_in_background(d.main.hwnd)?;
    pump(&mut d, 500)?;
    click(&mut d, "filter", "1")?;
    pump(&mut d, 300)?;
    ensure!(d.gpu.images.contains_key(id));
    click(&mut d, "select", id)?;
    pump(&mut d, 380)?;
    click(&mut d, "filter", "0")?;
    pump(&mut d, 440)?;
    ensure!(d.gpu.images.contains_key("moon"));
    ensure!(d
        .preview
        .as_ref()
        .is_some_and(|p| p.id == id && p.frames > 5));
    ensure!(d.player.is_none() && d.cfg.current.is_none());
    snapshot(&mut d, "builtin-video.png")?;
    click(&mut d, "apply", id)?;
    pump(&mut d, 1400)?;
    ensure!(Config::read(&d.data)?.current.as_deref() == Some(id));
    let player = d.player.as_ref().context("内置视频播放失败")?;
    ensure!(player.direct && !player.preparing() && bytes_read(player.id())? > 100_000);
    engine_memory(player)?;
    memory();
    d.reset()
}

#[test]
#[ignore = "set STARDESK_SCENE_VIDEO and STARDESK_SCENE_IMAGE to 4K scene projects"]
fn scene_preview_roundtrip() -> Result<()> {
    use media::ScenePreview;
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    println!("isolated scene preview test {}", d.data.display());
    unsafe {
        SetWindowPos(
            d.main.hwnd,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )?;
    }
    pump(&mut d, 300)?;
    for (name, expected) in [
        ("VIDEO", ScenePreview::Video),
        ("IMAGE", ScenePreview::Image),
        ("COVER", ScenePreview::Cover),
    ] {
        let Some(path) = std::env::var_os(format!("STARDESK_SCENE_{name}")) else {
            ensure!(name == "COVER", "missing {name} scene");
            continue;
        };
        let wall = wallpaper::load(&PathBuf::from(path), "workshop")?;
        ensure!(wall.kind == "scene");
        if expected != ScenePreview::Cover {
            scene::open(&wall.file)?;
        }
        if let Some(path) = &wall.preview {
            let dec = gpu::decoder(&d.gpu.wic, path)?;
            if unsafe { dec.GetContainerFormat()? }
                == windows::Win32::Graphics::Imaging::GUID_ContainerFormatGif
            {
                let mut canvas = gif_canvas::Canvas::new(&dec).context("缺少 GIF 画布")?;
                let count = unsafe { dec.GetFrameCount()? };
                let mut opaque = true;
                let mut holes = 0;
                for index in 0..count {
                    let raw = gpu::pixels(&d.gpu.wic, &dec, index, 2560)?;
                    let is_delta = raw.bytes.as_chunks::<4>().0.iter().any(|p| p[3] == 0);
                    if index == 0 {
                        opaque = !is_delta;
                    }
                    if is_delta {
                        holes += 1;
                    }
                    canvas.draw(&d.gpu.wic, &dec, index)?;
                    if opaque && expected == ScenePreview::Video {
                        ensure!(
                            canvas
                                .image
                                .bytes
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .all(|px| px[3] == 255),
                            "frame {index} has holes"
                        );
                    }
                }
                println!(
                    "{name} fallback {}x{}, {count} frames, {holes} raw transparent frames",
                    canvas.image.w, canvas.image.h
                );
            }
        }
        let id = wall.id.clone();
        d.walls.insert(0, wall);
        d.panel.selection = Some(id.clone());
        let start = Instant::now();
        d.sync_preview()?;
        println!(
            "{name} opened in {:?} as {:?}",
            start.elapsed(),
            d.preview.as_ref().unwrap().scene_preview
        );
        pump(&mut d, 900)?;
        snapshot(&mut d, &format!("preview-{name}.png"))?;
        let bg = d.preview.as_ref().context("场景预览未显示")?;
        println!(
            "{name} texture {}x{}, frames {}",
            bg.tex.w, bg.tex.h, bg.frames
        );
        ensure!(bg.scene_preview == Some(expected) && bg.id == id);
        ensure!(d.live.is_none() && d.player.is_none() && d.engine.running.is_none());
        if expected == ScenePreview::Cover {
            continue;
        }
        ensure!(bg.tex.w >= 1920 && bg.tex.h >= 1080);
        let (thumbnail, _) = d.gpu.images.get(&id).context("缺少高清缩略图")?;
        let size = unsafe { thumbnail.GetPixelSize() };
        ensure!(size.width > size.height && size.width <= 480);
        let image = d.gpu.readback(&bg.tex.tex, 2)?;
        ensure!(image.bytes.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        ensure!(image.bytes.as_chunks::<4>().0.iter().any(|px| px[1] > 100));
        save_png(&d.data.join(format!("scene-{name}.png")), image)?;
        if expected == ScenePreview::Video {
            let n = bg.frames;
            ensure!(n > 5);
            d.panel.manual_pause = true;
            pump(&mut d, 150)?;
            ensure!(d.preview.as_ref().unwrap().frames == n);
            d.panel.manual_pause = false;
            d.preview.as_mut().unwrap().release_decoder();
            pump(&mut d, 400)?;
            ensure!(d.preview.as_ref().unwrap().frames > n);
        }
        memory();
    }
    Ok(())
}

fn wallpaper_menu_roundtrip(d: &mut Desk, id: &str) -> Result<()> {
    let h = d.main.hwnd;
    let choose = |d: &mut Desk, action| -> Result<()> {
        let (tx, rx) = mpsc::channel();
        d.shell_menu = Some(rx);
        tx.send(Ok(shell_menu::Outcome::Wallpaper {
            action,
            id: id.into(),
        }))
        .unwrap();
        d.collect();
        d.render()
    };
    d.panel.jump(0);
    d.panel.toast = None;
    d.dirty = true;
    d.render()?;
    let [x, y, w, height] = d.panel.hits[&(h.0 as usize)]
        .iter()
        .find(|v| v.name == "select" && v.id == id)
        .context("missing wallpaper card")?
        .area;
    let at =
        |dy: f32| serde_json::json!({"cmd":"context","x":x+w*0.4,"y":y+dy,"sx":2550,"sy":1550});
    for (style, dy) in [
        (config::MenuStyle::Classic, height - 17.),
        (config::MenuStyle::Compact, height * 0.4),
    ] {
        d.cfg.menu_style = style;
        d.handle(h, at(dy))?;
        let menu = d.shell_menu.take().context("card click missed")?;
        let start = Instant::now();
        loop {
            if let Ok(result) = menu.try_recv() {
                ensure!(matches!(result?, shell_menu::Outcome::Dismissed));
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(6),
                "wallpaper menu timeout"
            );
            pump(d, 15)?;
        }
        ensure!(d.panel.selection.is_none());
    }
    d.cfg.menu_style = config::MenuStyle::Auto;
    choose(d, "favorite")?;
    ensure!(Config::read(&d.data)?.favorites == [id]);
    d.panel.jump(3);
    d.dirty = true;
    d.render()?;
    ensure!(d.panel.wallpaper_at(h, [x + 10., y + 10.]) == Some(id));
    choose(d, "favorite")?;
    ensure!(Config::read(&d.data)?.favorites.is_empty());
    d.panel.jump(0);
    d.dirty = true;
    d.render()?;
    click(d, "select", "moon")?;
    choose(d, "forgetWall")?;
    ensure!(d.panel.modal.as_ref().is_some_and(|m| m.1 == id));
    d.handle(h, at(10.))?;
    ensure!(d.shell_menu.is_none());
    snapshot(d, "wallpaper-delete.png")?;
    d.action(
        h,
        Hit {
            name: "dismiss",
            ..Default::default()
        },
    )?;
    ensure!(d.cfg.imports.len() == 1);
    choose(d, "forgetWall")?;
    click(d, "confirm", id)?;
    ensure!(Config::read(&d.data)?.imports.is_empty());
    ensure!(d.panel.selection.as_deref() == Some("moon"));
    println!("Classic/compact wallpaper menu, title, thumbnail, favorite, cancel and targeted library deletion OK");
    Ok(())
}

#[test]
#[ignore = "set STARDESK_TEST_MPKG to a local video package; uses an isolated profile"]
fn mpkg_roundtrip() -> Result<()> {
    let _runtime = Runtime::new()?;
    let path =
        PathBuf::from(std::env::var_os("STARDESK_TEST_MPKG").context("missing MPKG sample")?);
    let mut d = Desk::new()?;
    println!("isolated MPKG test {}", d.data.display());
    d.cfg.extension = false;
    d.cfg.muted = true;
    let h = d.main.hwnd;
    unsafe {
        SetWindowPos(
            h,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )?;
    }
    let id = wallpaper::key(&path);
    let wall = wallpaper::load(&path, "import")?;
    ensure!(wall.kind == "video" && wall.file == path && wall.id == id);
    println!("video title = {}", wall.title);
    if let Some(preview) = &wall.preview {
        let image = media::thumbnail(preview)?;
        println!("thumbnail {} x {}", image.w, image.h);
        ensure!(image.w > 0 && image.h > 0);
    }
    d.import_walls(vec![path.clone(), path.clone()], false)?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while d.importing.is_some() {
        ensure!(Instant::now() < deadline);
        pump(&mut d, 15)?;
    }
    let root = imports::folder(&d.data)?;
    let copy = root.join(path.file_stem().unwrap()).join("project.json");
    let extracted = wallpaper::load(&copy, "import")?;
    let pkg = mpkg::read(&path)?;
    ensure!(path.is_file() && !root.join(path.file_name().unwrap()).exists());
    ensure!(extracted.title == wall.title && extracted.kind == "video");
    ensure!(extracted.file.metadata()?.len() == pkg.video.len);
    ensure!(wall.preview.is_none() || extracted.preview.is_some());
    let id = extracted.id.clone();
    ensure!(d.cfg.imports == [copy.clone()] && d.panel.selection.as_deref() == Some(id.as_str()));
    pump(&mut d, 1200)?;
    let preview = d.preview.as_ref().context("preview failed")?;
    ensure!(preview.id == id && preview.frames > 8);
    println!(
        "preview {}x{} frames {} time {} ms",
        preview.tex.w, preview.tex.h, preview.frames, preview.position
    );
    if wall.preview.is_some() {
        ensure!(d.gpu.images.contains_key(&id), "thumbnail not registered");
    }
    d.apply(&id)?;
    pump(&mut d, 1700)?;
    let n = d.live.as_ref().context("video did not start")?.frames;
    let player = d.player.as_ref().context("player did not start")?;
    ensure!(player.direct && !player.preparing());
    ensure!(std::fs::read_dir(d.data.join("playback"))?.next().is_none());
    let io = bytes_read(player.id())?;
    ensure!(n > 8 && io > 100_000 && d.engine.installed.is_none());
    println!("desktop frames {n}, engine read {io} bytes");
    engine_memory(player)?;
    memory();
    let pause = Hit {
        name: "pause",
        ..Default::default()
    };
    d.action(h, pause.clone())?;
    pump(&mut d, 180)?;
    ensure!(d.live.as_ref().unwrap().frames == n);
    d.action(h, pause)?;
    pump(&mut d, 430)?;
    ensure!(d.live.as_ref().unwrap().frames > n);
    let saved = Config::read(&d.data)?;
    ensure!(saved.current.as_ref() == Some(&id) && saved.imports == [copy.clone()]);
    d.reset()?;
    d.reload()?;
    d.apply(&id)?;
    pump(&mut d, 640)?;
    ensure!(d.live.as_ref().is_some_and(|bg| bg.frames > 4));
    ensure!(d.player.as_ref().is_some_and(|p| p.direct));
    d.player_failed(anyhow::anyhow!("simulated device loss"));
    pump(&mut d, 800)?;
    let fallback = d.player.as_ref().context("compatibility playback failed")?;
    ensure!(!fallback.direct && bytes_read(fallback.id())? > 100_000);
    engine_memory(fallback)?;
    d.reset()?;
    wallpaper_menu_roundtrip(&mut d, &id)?;
    ensure!(copy.is_file() && path.is_file() && extracted.file.is_file());
    println!("MPKG unpack, original video playback, pause, resume, reopen and fallback OK");
    Ok(())
}

fn drag_tile(d: &mut Desk, control: &str, id: &str, cols: f32, rows: f32) -> Result<()> {
    let h = d.main.hwnd;
    let [x, y, w, height] = d.panel.hits[&(h.0 as usize)]
        .iter()
        .find(|hit| hit.name == control && hit.id == id)
        .context("missing grid hit area")?
        .area;
    let [cw, ch] = d.panel.board.unit;
    for (cmd, dx, dy) in [
        ("down", 0., 0.),
        ("pointer", cols, rows),
        ("up", cols, rows),
    ] {
        d.handle(
            h,
            serde_json::json!({"cmd":cmd,"x":x+w/2.+dx*cw,"y":y+height/2.+dy*ch}),
        )?;
    }
    pump(d, 70)
}

#[test]
#[ignore = "displays an isolated StarDesk card editor and a temporary desktop widget"]
fn board_roundtrip() -> Result<()> {
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    println!("isolated editor {}", d.data.display());
    let h = d.main.hwnd;
    show_in_background(h)?;
    d.change_page(1)?;
    d.toggle_widget("custom")?;
    d.toggle_widget("system")?;
    pump(&mut d, 1400)?;
    let monitor = d.widgets["system"].hwnd;
    let monitor_rect = native::bounds(monitor)?;
    ensure!(d.panel.hits[&(monitor.0 as usize)]
        .iter()
        .any(|hit| hit.name == "manage"));
    snapshot(&mut d, "cards.png")?;
    let widget = d.widgets["custom"].hwnd;
    let original = native::bounds(widget)?;
    click(&mut d, "editCard", "")?;
    pump(&mut d, 120)?;
    snapshot(&mut d, "board-editor.png")?;
    ensure!(d.panel.board.tiles.is_empty());
    click(&mut d, "monitorTemplate", "")?;
    pump(&mut d, 80)?;
    drag_tile(&mut d, "moveTile", "0", 6., 0.)?;
    ensure!(d.panel.board.tiles[0].x == 6 && d.panel.board.tiles[1].x == 0);
    drag_tile(&mut d, "sizeTile", "1", 0., 1.)?;
    ensure!(d.panel.board.tiles[1].h == 2 && dashboard::valid(&d.panel.board.tiles));
    click(&mut d, "toggleTile", "up")?;
    pump(&mut d, 80)?;
    ensure!(!d.panel.board.tiles.iter().any(|t| t.key == "up"));
    click(&mut d, "dismiss", "")?;
    pump(&mut d, 80)?;
    ensure!(d.cfg.custom_layout.is_empty());
    d.change_page(0)?;
    pump(&mut d, 290)?;
    click_window(&mut d, widget, "editCard", "")?;
    pump(&mut d, 310)?;
    ensure!(d.panel.page == 1 && d.panel.modal.as_ref().is_some_and(|m| m.0 == "editCard"));
    click(&mut d, "monitorTemplate", "")?;
    pump(&mut d, 75)?;
    let list = d.panel.hits[&(h.0 as usize)]
        .iter()
        .find(|a| a.name == "toggleTile")
        .unwrap()
        .area;
    d.panel.mouse = [list[0] + 20., list[1] + 10.];
    for _ in 0..12 {
        if d.panel.hits[&(h.0 as usize)]
            .iter()
            .any(|a| a.name == "toggleTile" && a.id == "clock" && a.area[3] > 25.)
        {
            break;
        }
        d.handle(h, serde_json::json!({"cmd":"wheel","amount":-120}))?;
        pump(&mut d, 40)?;
    }
    click(&mut d, "toggleTile", "clock")?;
    pump(&mut d, 80)?;
    let index = d.panel.board.selected.context("missing selected clock")?;
    drag_tile(&mut d, "sizeTile", &index.to_string(), 6., 0.)?;
    let card = d.panel.board.tiles.clone();
    ensure!(card[index].w == 12 && card[index].key == "clock");
    snapshot(&mut d, "board-clock.png")?;
    click(&mut d, "saveBoard", "")?;
    pump(&mut d, 160)?;
    ensure!(Config::read(&d.data)?.custom_layout == card && native::bounds(widget)? == original);
    save_png(
        &d.data.join("board-saved.png"),
        d.gpu.readback(&d.widgets["custom"].texture()?, 0)?,
    )?;
    click(&mut d, "editCard", "")?;
    pump(&mut d, 100)?;
    ensure!(d.panel.board.tiles == card);
    for name in ["calendar", "note"] {
        d.action(
            h,
            Hit {
                name: "toggleTile",
                id: name.into(),
                ..Default::default()
            },
        )?;
        pump(&mut d, 60)?;
    }
    let group = group_key(&d.entries.first().context("no test entries")?.group);
    d.action(
        h,
        Hit {
            name: "toggleTile",
            id: group,
            ..Default::default()
        },
    )?;
    pump(&mut d, 100)?;
    snapshot(&mut d, "board-mixed.png")?;
    click(&mut d, "saveBoard", "")?;
    pump(&mut d, 100)?;
    d.handle(widget, serde_json::json!({"cmd":"wheel","amount":-120}))?;
    pump(&mut d, 75)?;
    ensure!(d.panel.desktop_board.first == 1);
    click_window(&mut d, widget, "scrollBoard", "-1")?;
    pump(&mut d, 75)?;
    ensure!(d.panel.desktop_board.first == 0);
    let track = d.panel.hits[&(widget.0 as usize)]
        .iter()
        .find(|hit| hit.name == "boardTrack")
        .context("missing scroll track")?
        .area;
    for (cmd, y) in [
        ("down", track[1] + 5.),
        ("pointer", track[1] + track[3]),
        ("up", track[1] + track[3]),
    ] {
        d.handle(widget, serde_json::json!({"cmd":cmd,"x":track[0]+8.,"y":y}))?;
    }
    ensure!(d.panel.desktop_board.first == d.panel.desktop_board.limit);
    pump(&mut d, 70)?;
    save_png(
        &d.data.join("board-bottom.png"),
        d.gpu.readback(&d.widgets["custom"].texture()?, 0)?,
    )?;
    ensure!(d.panel.hits[&(widget.0 as usize)]
        .iter()
        .any(|hit| hit.name == "tileLaunch"));
    click_window(&mut d, widget, "note", "")?;
    ensure!(d.editor.as_ref().is_some_and(|e| e.kind == "note"));
    d.editor = None;
    for (profile, size) in [("compact", (296, 171)), ("narrow", (196, 146))] {
        d.cfg.sizes.insert("custom".into(), size);
        d.widgets.remove("custom");
        d.widget_sync()?;
        for (section, row) in [
            ("top", 0),
            ("calendar", card[index].y + card[index].h),
            ("bottom", 999),
        ] {
            d.panel.desktop_board.first = row;
            d.widget_dirty = true;
            pump(&mut d, 60)?;
            let screen = &d.widgets["custom"];
            save_png(
                &d.data.join(format!("board-{profile}-{section}.png")),
                d.gpu.readback(&screen.texture()?, 0)?,
            )?;
            if section == "calendar" {
                let win = screen.hwnd;
                click_window(&mut d, win, "month", "1")?;
                ensure!(d.panel.month == 1);
                click_window(&mut d, win, "month", "-1")?;
            }
        }
    }
    d.cfg.sizes.remove("custom");
    d.widgets.remove("custom");
    d.widget_sync()?;
    pump(&mut d, 70)?;
    let widget = d.widgets["custom"].hwnd;
    click(&mut d, "editCard", "")?;
    pump(&mut d, 80)?;
    click(&mut d, "clearBoard", "")?;
    pump(&mut d, 80)?;
    click(&mut d, "saveBoard", "")?;
    pump(&mut d, 80)?;
    ensure!(Config::read(&d.data)?.custom_layout.is_empty() && native::bounds(widget)? == original);
    ensure!(d.widgets["system"].hwnd == monitor && native::bounds(monitor)? == monitor_rect);
    d.toggle_widget("custom")?;
    ensure!(d.widgets.contains_key("system") && !d.widgets.contains_key("custom"));
    memory();
    println!(
        "Editor add, remove, swap, resize, cancel, apply, scrolling, embedded groups and reset OK"
    );
    Ok(())
}

fn status_roundtrip(d: &mut Desk) -> Result<()> {
    d.change_page(1)?;
    pump(d, 1150)?;
    let stats = &d.sensor.stats;
    println!("Live counters {stats:?}");
    ensure!(stats.cpu.is_some_and(|p| p <= 100) && stats.ram.is_some_and(|p| p <= 100));
    let disks = stats.disks.as_ref().context("disk scan did not finish")?;
    ensure!(disks
        .iter()
        .all(|disk| disk.total > 0 && disk.used <= disk.total));
    snapshot(d, "system-preview.png")?;
    let key = "system";
    for (name, size) in [
        ("system.png", None),
        ("system-compact.png", Some((296, 171))),
        ("system-min.png", Some((196, 146))),
    ] {
        if let Some(size) = size {
            d.cfg.sizes.insert(key.into(), size);
            d.widgets.remove(key);
            d.widget_sync()?;
            pump(d, 90)?;
        }
        let screen = &d.widgets[key];
        let h = screen.hwnd;
        save_png(&d.data.join(name), d.gpu.readback(&screen.texture()?, 0)?)?;
        if d.panel.hits[&(h.0 as usize)]
            .iter()
            .any(|hit| hit.name == "diskPage")
        {
            click_window(d, h, "diskPage", "1")?;
            pump(d, 60)?;
            save_png(
                &d.data.join(format!("next-{name}")),
                d.gpu.readback(&d.widgets[key].texture()?, 0)?,
            )?;
            d.handle(h, serde_json::json!({"cmd":"wheel","amount":120}))?;
            pump(d, 60)?;
        }
    }
    d.cfg.sizes.remove(key);
    d.widgets.remove(key);
    d.widget_sync()?;
    d.change_page(0)?;
    pump(d, 270)?;
    Ok(())
}

#[test]
fn exit_behavior_migrates_and_roundtrips() -> Result<()> {
    let mut cfg: Config = serde_json::from_str(r#"{"tray":false}"#)?;
    ensure!(!cfg.tray && cfg.exit_behavior == ExitBehavior::Ask);
    for behavior in [ExitBehavior::Ask, ExitBehavior::Stop, ExitBehavior::Keep] {
        cfg.exit_behavior = behavior;
        let saved: Config = serde_json::from_slice(&serde_json::to_vec(&cfg)?)?;
        ensure!(saved.exit_behavior == behavior && !saved.tray);
    }
    Ok(())
}

#[test]
#[ignore = "opens an isolated manager and exercises the standalone video process"]
fn exit_ui_roundtrip() -> Result<()> {
    use windows::Win32::System::Threading::*;
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    let h = d.main.hwnd;
    let quit = |d: &mut Desk| d.handle(h, serde_json::json!({"cmd":"quit"}));
    ensure!(!quit(&mut d)? && d.panel.modal.is_none());
    println!("isolated exit test {}", d.data.display());
    // Keep immediately, while the image encoder may still own the .part file.
    let still = d
        .walls
        .iter()
        .find(|w| w.id == "moon")
        .context("内置图片缺失")?
        .clone();
    d.apply(&still.id)?;
    let first = d.player.as_ref().unwrap().id();
    ensure!(d.request_exit(ExitBehavior::Keep)?);
    let started = Instant::now();
    while d.pump()? {
        ensure!(started.elapsed() < Duration::from_secs(4));
        std::thread::sleep(Duration::from_millis(4));
    }
    d.player = None;
    d.play_local(&still)?;
    ensure!(d.player.as_ref().unwrap().id() == first);
    println!("retained cached image {first} in {:?}", started.elapsed());
    d.reset()?;
    let wall = d
        .walls
        .iter()
        .find(|w| w.id == "ningning-bridal")
        .context("内置视频缺失")?
        .clone();
    show_in_background(h)?;
    d.apply(&wall.id)?;
    pump(&mut d, 1150)?;
    let player = d.player.as_ref().context("播放失败")?;
    let pid = player.id();
    ensure!(player.direct && bytes_read(pid)? > 100_000);
    engine_memory(player)?;
    // Closing to tray must not ask. Cancelling a tray quit restores that state.
    d.in_tray = true;
    ensure!(d.handle(h, serde_json::json!({"cmd":"close"}))?);
    ensure!(!unsafe { IsWindowVisible(h).as_bool() } && d.panel.modal.is_none());
    ensure!(quit(&mut d)?);
    pump(&mut d, 150)?;
    click(&mut d, "dismiss", "")?;
    ensure!(!unsafe { IsWindowVisible(h).as_bool() } && d.panel.modal.is_none());
    d.in_tray = false;
    show_in_background(h)?;
    pump(&mut d, 180)?;
    click(&mut d, "nav", "5")?;
    pump(&mut d, 450)?;
    d.panel.scroll = d.panel.limit;
    d.panel.goal = d.panel.limit;
    snapshot(&mut d, "exit-settings.png")?;
    for (id, expected) in [
        ("keep", ExitBehavior::Keep),
        ("stop", ExitBehavior::Stop),
        ("ask", ExitBehavior::Ask),
    ] {
        click(&mut d, "exitBehavior", id)?;
        ensure!(Config::read(&d.data)?.exit_behavior == expected);
    }
    click(&mut d, "quit", "")?;
    pump(&mut d, 160)?;
    click(&mut d, "exitRemember", "")?;
    snapshot(&mut d, "exit-dialog.png")?;
    click(&mut d, "dismiss", "")?;
    ensure!(Config::read(&d.data)?.exit_behavior == ExitBehavior::Ask);
    pump(&mut d, 100)?;
    // No tray, so the title-bar close should prompt as well.
    ensure!(d.handle(h, serde_json::json!({"cmd":"close"}))?);
    pump(&mut d, 120)?;
    click(&mut d, "exitRemember", "")?;
    click(&mut d, "exitChoice", "keep")?;
    d.dismiss_dialog();
    ensure!(!d.player.as_ref().unwrap().pending_keep());
    ensure!(Config::read(&d.data)?.exit_behavior == ExitBehavior::Ask);
    ensure!(quit(&mut d)?);
    pump(&mut d, 100)?;
    click(&mut d, "exitRemember", "")?;
    click(&mut d, "exitChoice", "keep")?;
    for attempt in 0..2 {
        if attempt == 1 {
            ensure!(quit(&mut d)? && d.panel.modal.is_none());
        }
        let start = Instant::now();
        while d.pump()? {
            ensure!(
                start.elapsed() < Duration::from_secs(4),
                "handoff failed {:?}",
                d.panel.toast
            );
            std::thread::sleep(Duration::from_millis(4));
        }
        println!("handoff #{} {:?}", attempt + 1, start.elapsed());
        d.panel.modal = None;
        d.player = None;
        std::thread::sleep(Duration::from_millis(400));
        ensure!(Config::read(&d.data)?.exit_behavior == ExitBehavior::Keep);
        d.play_local(&wall)?;
        ensure!(d.player.as_ref().unwrap().id() == pid);
        ensure!(!d.data.join("playback/retained.json").exists());
        pump(&mut d, 100)?;
        d.action(
            h,
            Hit {
                name: "pause",
                ..Default::default()
            },
        )?;
        ensure!(d.paused);
        d.action(
            h,
            Hit {
                name: "pause",
                ..Default::default()
            },
        )?;
        ensure!(!d.paused);
    }
    engine_memory(d.player.as_ref().unwrap())?;
    memory();
    d.set_exit_behavior(ExitBehavior::Ask)?;
    ensure!(quit(&mut d)?);
    pump(&mut d, 90)?;
    click(&mut d, "exitRemember", "")?;
    ensure!(!d.action(
        h,
        Hit {
            name: "exitChoice",
            id: "stop".into(),
            ..Default::default()
        }
    )?);
    ensure!(Config::read(&d.data)?.exit_behavior == ExitBehavior::Stop);
    d.panel.modal = None;
    ensure!(!quit(&mut d)? && d.panel.modal.is_none());
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid)? };
    let start = Instant::now();
    drop(d);
    let ended = unsafe { WaitForSingleObject(process, 0) };
    unsafe {
        CloseHandle(process)?;
    }
    ensure!(ended == WAIT_OBJECT_0);
    println!("manager and engine exited in {:?}", start.elapsed());
    Ok(())
}

#[test]
#[ignore = "opens the software update dialog in an isolated test profile"]
fn update_ui_roundtrip() -> Result<()> {
    use config::UpdateSource;
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    println!("isolated update profile {}", d.data.display());
    show_in_background(d.main.hwnd)?;
    pump(&mut d, 350)?;
    d.updates.release = Some(serde_json::from_value(serde_json::json!({
        "version": "65535.0.0", "filename": "test.zip", "size": 100, "sha256": ""
    }))?);
    d.updates.state = update::State::Available;
    snapshot(&mut d, "update-badge.png")?;
    click(&mut d, "nav", "5")?;
    pump(&mut d, 550)?;
    ensure!(d.panel.page == view::SETTINGS);
    d.updates = update::Controller::default();
    snapshot(&mut d, "settings.png")?;
    let h = d.main.hwnd.0 as usize;
    ensure!(d.panel.hits[&h].iter().any(|hit| hit.name == "menuStyle"));
    ensure!(d.panel.limit == 0. || d.panel.hits[&h].iter().any(|hit| hit.name == "scrollbar"));
    d.panel.scroll = d.panel.limit;
    d.panel.goal = d.panel.limit;
    snapshot(&mut d, "settings-bottom.png")?;
    for control in ["desktopIcons", "fetchDefaults", "quit"] {
        ensure!(
            d.panel.hits[&h].iter().any(|hit| hit.name == control),
            "missing {control}"
        );
    }
    click(&mut d, "update", "show")?;
    pump(&mut d, 200)?;
    snapshot(&mut d, "updates.png")?;
    let initial = d.cfg.auto_update_check;
    click(&mut d, "update", "autoCheck")?;
    ensure!(d.cfg.auto_update_check != initial && !d.cfg.auto_install_updates);
    click(&mut d, "update", "autoInstall")?;
    ensure!(d.cfg.auto_install_updates && d.cfg.auto_update_check);
    click(&mut d, "update", "autoCheck")?;
    ensure!(!d.cfg.auto_install_updates && !d.cfg.auto_update_check);
    for (id, source) in [
        ("mainland", UpdateSource::Mainland),
        ("github", UpdateSource::GitHub),
        ("auto", UpdateSource::Auto),
    ] {
        pump(&mut d, 80)?;
        click(&mut d, "update", id)?;
        ensure!(d.cfg.update_source == source);
        let saved: config::Config =
            serde_json::from_slice(&std::fs::read(d.data.join("settings.json"))?)?;
        ensure!(saved.update_source == source && saved.auto_update_check != initial);
    }
    click(&mut d, "dismiss", "")?;
    ensure!(d.panel.modal.is_none());
    Ok(())
}

#[test]
#[ignore = "shows a temporary tray icon and a settings window, never grants privileges"]
fn autostart_ui_roundtrip() -> Result<()> {
    use config::StartupLevel;
    let _runtime = Runtime::new()?;
    native::wait_for_shell();
    desktop_icons::explorer().context("无法获取桌面资源管理器")?;
    let mut d = Desk::new()?;
    println!("isolated logon profile {}", d.data.display());
    let h = d.main.hwnd;
    d.in_tray = native::tray(h, true);
    ensure!(d.in_tray, "无法添加测试托盘图标");
    d.toggle_widget("clock")?;
    d.present_startup(true)?;
    pump(&mut d, 240)?;
    ensure!(!d.visible && !unsafe { IsWindowVisible(h) }.as_bool());
    ensure!(unsafe { IsWindowVisible(d.widgets["clock"].hwnd) }.as_bool());
    ensure!(native::existing(false) && !unsafe { IsWindowVisible(h) }.as_bool());
    show_in_background(h)?;
    pump(&mut d, 250)?;
    ensure!(d.visible);
    click(&mut d, "nav", "5")?;
    pump(&mut d, 310)?;
    let until = Instant::now() + Duration::from_secs(5);
    while d.autostart.busy() && Instant::now() < until {
        pump(&mut d, 50)?;
    }
    ensure!(!d.autostart.busy() && !d.autostart.failed);
    ensure!(d.autostart.status.active.is_none() && d.cfg.startup_level == StartupLevel::Highest);
    snapshot(&mut d, "settings.png")?;
    for (id, level) in [
        ("normal", StartupLevel::Normal),
        ("highest", StartupLevel::Highest),
    ] {
        click(&mut d, "autostart", id)?;
        pump(&mut d, 100)?;
        ensure!(
            Config::read(&d.data)?.startup_level == level && d.autostart.status.active.is_none()
        );
    }
    // The test build rejects changes. Check that a rejected click rolls back
    // in either direction and does not change the last successful setting.
    for before in [None, Some(StartupLevel::Highest)] {
        d.autostart.status.active = before;
        d.panel.toast = None;
        snapshot(&mut d, "toggle.png")?;
        click(&mut d, "autostart", "toggle")?;
        pump(&mut d, 180)?;
        ensure!(!d.autostart.busy() && d.panel.toast.is_some());
        ensure!(d.autostart.status.active == before);
    }
    d.autostart.status = Default::default();
    d.panel.toast = None;
    unsafe {
        SetWindowPos(
            h,
            None,
            0,
            0,
            (880. * native::scale()) as i32,
            (610. * native::scale()) as i32,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
    }
    pump(&mut d, 140)?;
    ensure!(d.panel.limit > 0.);
    d.panel.scroll = d.panel.limit;
    d.panel.goal = d.panel.limit;
    snapshot(&mut d, "settings-small.png")?;
    let controls = &d.panel.hits[&(h.0 as usize)];
    ensure!(controls.iter().any(|h| h.name == "quit"));
    // The taller rows deliberately put the first desktop option above the
    // footer on a short screen. Scroll back up before testing the control.
    d.panel.scroll = d.panel.limit / 2.;
    d.panel.goal = d.panel.scroll;
    snapshot(&mut d, "settings-small-middle.png")?;
    ensure!(d.panel.hits[&(h.0 as usize)]
        .iter()
        .any(|h| h.name == "autostart" && h.id == "toggle"));
    click(&mut d, "autostart", "normal")?;
    ensure!(d.cfg.startup_level == StartupLevel::Normal);
    click(&mut d, "autostart", "highest")?;
    ensure!(d.cfg.startup_level == StartupLevel::Highest);
    click(&mut d, "close", "")?;
    pump(&mut d, 100)?;
    ensure!(!d.visible);
    native::tray(h, false);
    d.in_tray = false;
    d.present_startup(true)?;
    pump(&mut d, 100)?;
    ensure!(d.visible, "tray failure must not leave an inaccessible UI");
    println!("Hidden logon, desktop clock, existing instance, permission choices, cancellation and tray fallback OK");
    memory();
    Ok(())
}

#[test]
#[ignore = "opens test windows, displays a temporary desktop layer and restores it on exit"]
fn desktop_roundtrip() -> Result<()> {
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    println!("isolated profile {}", d.data.display());
    let h = d.main.hwnd;
    native::show(h);
    unsafe {
        SetWindowPos(
            h,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
        )?;
        let style = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        ensure!(!style.contains(WS_CAPTION));
        ensure!(style.contains(WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX));
        let mut window = RECT::default();
        let mut client = RECT::default();
        GetWindowRect(h, &mut window)?;
        GetClientRect(h, &mut client)?;
        ensure!(
            window.bottom - window.top == client.bottom
                && window.right - window.left == client.right
        );
    }
    pump(&mut d, 1500)?;
    for _ in 0..35 {
        if d.icons.is_none() {
            break;
        }
        pump(&mut d, 100)?;
    }
    println!(
        "independent startup, {} wallpapers, {} thumbnails, {} icons",
        d.walls.len(),
        d.gpu.images.len(),
        d.entries.len()
    );
    memory();
    ensure!(d.gpu.images.contains_key("moon"));
    ensure!(d.engine.running.is_none() && d.engine.installed.is_none());
    compositor_roundtrip(&mut d)?;
    click(&mut d, "nav", "5")?;
    pump(&mut d, 300)?;
    let workshop = |d: &Desk| {
        d.panel.hits[&(h.0 as usize)]
            .iter()
            .find(|v| v.name == "nav" && v.id == "4")
            .map(|v| v.area)
    };
    let [x, y, w, ht] = workshop(&d).context("扩展已开启，未显示创意工坊")?;
    for enabled in [false, true, false] {
        click(&mut d, "option", "extension")?;
        pump(&mut d, 90)?;
        ensure!(d.cfg.extension == enabled && Config::read(&d.data)?.extension == enabled);
        ensure!(workshop(&d).is_some() == enabled);
        ensure!((d.panel.hit(h, [x + w / 2., y + ht / 2.]).name == "nav") == enabled);
        if !enabled {
            d.change_page(view::WORKSHOP)?;
            ensure!(d.panel.target() == 5);
        }
    }
    click(&mut d, "nav", "0")?;
    pump(&mut d, 300)?;
    println!("Workshop entry hidden, restored and hit-tested with the extension");
    ensure!(!d.cfg.extension && d.engine.running.is_none());
    pump(&mut d, 100)?;
    click(&mut d, "select", "moon")?;
    pump(&mut d, 150)?;
    click(&mut d, "apply", "moon")?;
    ensure!(d.live.as_ref().unwrap().id == "moon");
    d.change_page(5)?;
    pump(&mut d, 300)?;
    for (id, style) in [
        ("classic", config::MenuStyle::Classic),
        ("compact", config::MenuStyle::Compact),
        ("auto", config::MenuStyle::Auto),
    ] {
        click(&mut d, "menuStyle", id)?;
        pump(&mut d, 50)?;
        ensure!(Config::read(&d.data)?.menu_style == style);
    }
    println!(
        "System default compact = {}",
        shell_menu::compact(config::MenuStyle::Auto)
    );
    click(&mut d, "option", "system_accent")?;
    pump(&mut d, 100)?;
    let color = d.accent.color.context("无法同步系统配色")?;
    ensure!(d.cfg.system_accent);
    d.panel.toast = None;
    snapshot(&mut d, "settings-accent.png")?;
    d.change_page(0)?;
    pump(&mut d, 260)?;
    click(&mut d, "select", "wind")?;
    pump(&mut d, 80)?;
    ensure!(d.accent.color == Some(color), "仅预览却更改了系统主题色");
    click(&mut d, "apply", "wind")?;
    pump(&mut d, 100)?;
    ensure!(d.accent.color.is_some() && d.accent.color != Some(color));
    println!(
        "Active wallpaper colors #{color:06X} -> #{:06X}",
        d.accent.color.unwrap()
    );
    d.change_page(5)?;
    pump(&mut d, 280)?;
    click(&mut d, "option", "system_accent")?;
    pump(&mut d, 80)?;
    ensure!(
        !d.cfg.system_accent
            && d.accent.color.is_none()
            && !d.data.join("accent.restore.json").exists()
    );
    accent::cleanup_test_key()?;
    d.change_page(0)?;
    pump(&mut d, 270)?;
    d.apply("moon")?;
    for (name, ..) in WIDGETS {
        d.action(
            h,
            Hit {
                name: "widget",
                id: name.into(),
                ..Default::default()
            },
        )?;
    }
    pump(&mut d, 500)?;
    status_roundtrip(&mut d)?;
    group_roundtrip(&mut d)?;
    println!("eleven native widgets + three group windows + local wallpaper");
    memory();
    engine_memory(d.player.as_ref().unwrap())?;
    ensure!(d.widgets.len() == WIDGETS.len() + 3);
    d.action(
        h,
        Hit {
            name: "toggleAll",
            ..Default::default()
        },
    )?;
    d.action(
        h,
        Hit {
            name: "toggleAll",
            ..Default::default()
        },
    )?;
    if let Some(item) = d.entries.first().map(|a| a.id.clone()) {
        d.app_action("group", "", "样例")?;
        d.app_action("assign", &item, "样例")?;
        ensure!(d.entries.iter().any(|a| a.id == item && a.group == "样例"));
        d.app_action("deleteGroup", "", "样例")?;
    }
    if let Some(path) = std::env::var_os("STARDESK_TEST_VIDEO").filter(|v| !v.is_empty()) {
        let wall = wallpaper::load(std::path::Path::new(&path), "import")?;
        let id = wall.id.clone();
        d.walls.push(wall);
        d.apply(&id)?;
        pump(&mut d, 2400)?;
        let n = d.live.as_ref().unwrap().frames;
        println!("local video frames {n}");
        engine_memory(d.player.as_ref().unwrap())?;
        ensure!(n > 25);
        memory();
        let pause = Hit {
            name: "pause",
            ..Default::default()
        };
        d.action(h, pause.clone())?;
        pump(&mut d, 250)?;
        ensure!(d.live.as_ref().unwrap().frames == n);
        d.action(h, pause)?;
        pump(&mut d, 300)?;
        ensure!(d.live.as_ref().unwrap().frames > n);
        ensure!(d.preview.is_none() && d.engine.installed.is_none());
    }
    for page in [1, 2, 5, 0, 3, 0, 1, 2, 0] {
        let start = Instant::now();
        click(&mut d, "nav", &page.to_string())?;
        let mut times = vec![];
        while start.elapsed().as_millis() < 236 {
            let now = Instant::now();
            d.pump()?;
            times.push(now.elapsed().as_secs_f32() * 1000.);
            if !d.panel.animating() {
                break;
            }
        }
        times.sort_by(f32::total_cmp);
        println!(
            "page {page} frames {} in {:.1}ms p95 {:.1}ms",
            times.len(),
            start.elapsed().as_secs_f32() * 1000.,
            times[times.len() * 95 / 100]
        );
        pump(&mut d, 80)?;
    }
    memory();
    engine_memory(d.player.as_ref().unwrap())?;
    if std::env::var_os("STARDESK_TEST_LOOP").is_some() && d.live.as_ref().unwrap().frames > 0 {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
        pump(&mut d, 500)?;
        let n = d.live.as_ref().unwrap().frames;
        let player = d.player.as_ref().unwrap();
        ensure!(player.direct && !player.preparing());
        let io = bytes_read(player.id())?;
        ensure!(std::fs::read_dir(d.data.join("playback"))?.next().is_none());
        pump(&mut d, 6000)?;
        ensure!(
            n == d.live.as_ref().unwrap().frames,
            "preview did not pause"
        );
        let delta = bytes_read(d.player.as_ref().unwrap().id())?.saturating_sub(io);
        ensure!(delta > 100000, "engine not reading original video");
        println!(
            "No cache, decoded with window hidden {:.1}MB",
            delta as f64 / 1e6
        );
        memory();
        engine_memory(d.player.as_ref().unwrap())?;
        show_in_background(h)?;
        pump(&mut d, 700)?;
        ensure!(
            d.live.as_ref().unwrap().frames > n,
            "preview did not resume"
        );
        memory();
        let id = d.live.as_ref().unwrap().id.clone();
        d.reset()?;
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
        pump(&mut d, 80)?;
        d.apply(&id)?;
        ensure!(!d.player.as_ref().unwrap().preparing(), "cache was rebuilt");
        pump(&mut d, 800)?;
        let replay = d.player.as_ref().unwrap();
        ensure!(
            bytes_read(replay.id())? > 100_000,
            "standalone engine didn't start"
        );
        ensure!(
            d.live.as_ref().unwrap().frames == 0,
            "unexpected manager decoding"
        );
        println!("original video reopened independently");
        engine_memory(replay)?;
        show_in_background(h)?;
    }
    d.reset()?;
    d.apply("moon")?;
    d.panel.toast = None;
    pump(&mut d, 300)?;
    snapshot(&mut d, "preview.png")?;
    for (page, file) in [(1, "widgets.png"), (2, "apps.png"), (5, "settings.png")] {
        d.change_page(page)?;
        pump(&mut d, 440)?;
        snapshot(&mut d, file)?;
        if page == 5 {
            d.panel.scroll = d.panel.limit;
            d.panel.goal = d.panel.limit;
            snapshot(&mut d, "settings-bottom.png")?;
            for mode in ["hide", "show", "auto"] {
                click(&mut d, "desktopIcons", mode)?;
                pump(&mut d, 60)?;
                ensure!(Config::read(&d.data)?.desktop_icons == d.cfg.desktop_icons);
            }
            ensure!(d.cfg.desktop_icons == config::IconMode::Auto);
        }
        if page == 1 {
            d.panel.mouse = [-100., -100.];
            click(&mut d, "pickGroups", "")?;
            pump(&mut d, 100)?;
            snapshot(&mut d, "desktop-groups.png")?;
            click(&mut d, "dismiss", "")?;
            pump(&mut d, 70)?;
        }
    }
    d.change_page(0)?;
    pump(&mut d, 320)?;
    click(&mut d, "max", "")?;
    pump(&mut d, 360)?;
    ensure!(unsafe { IsZoomed(h).as_bool() });
    click(&mut d, "max", "")?;
    pump(&mut d, 360)?;
    ensure!(!unsafe { IsZoomed(h).as_bool() });
    click(&mut d, "min", "")?;
    pump(&mut d, 260)?;
    ensure!(unsafe { IsIconic(h).as_bool() });
    unsafe {
        let _ = ShowWindow(h, SW_RESTORE);
    }
    pump(&mut d, 300)?;
    memory();
    engine_memory(d.player.as_ref().unwrap())?;
    Ok(())
}

fn bytes_read(id: u32) -> Result<u64> {
    use windows::Win32::System::Threading::*;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_INFORMATION, false, id)?;
        let mut counters = IO_COUNTERS::default();
        let result = GetProcessIoCounters(process, &mut counters);
        CloseHandle(process)?;
        result?;
        Ok(counters.ReadTransferCount)
    }
}

fn engine_memory(player: &player::Player) -> Result<()> {
    use windows::Win32::System::Threading::*;
    unsafe {
        let process = OpenProcess(
            PROCESS_QUERY_INFORMATION | PROCESS_VM_READ,
            false,
            player.id(),
        )?;
        memory::verify(process, 50_000_000)?;
        let mut mem = PROCESS_MEMORY_COUNTERS_EX2::default();
        let len = size_of_val(&mem) as u32;
        let result = GetProcessMemoryInfo(
            process,
            (&mut mem as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(),
            len,
        );
        CloseHandle(process)?;
        result?;
        println!(
            "engine {} working {:.1} MB peak {:.1} MB private WS {:.1} MB",
            player.id(),
            mem.WorkingSetSize as f64 / 1e6,
            mem.PeakWorkingSetSize as f64 / 1e6,
            mem.PrivateWorkingSetSize as f64 / 1e6
        );
        ensure!(mem.WorkingSetSize > 0 && mem.PeakWorkingSetSize <= 50_000_000);
    }
    Ok(())
}

#[test]
#[ignore = "uses a hidden parent window and an isolated profile"]
fn profiles_roundtrip() -> Result<()> {
    ensure!(!config::data_dir()?.join("settings.json").exists());
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    let h = d.main.hwnd;
    ensure!(!unsafe { IsWindowVisible(h) }.as_bool());
    ensure!(d.cfg.widgets.is_empty() && d.cfg.current.is_none());
    let _reset = HiddenParent::new(h);
    d.icons = None;
    d.entries.clear();
    d.walls.retain(|v| v.source != "system");
    println!("Hidden widget snapshots at {}", d.data.display());
    for name in ["work", "game", "night"] {
        d.studio_action(&format!("template|{name}"))?;
    }
    for p in &mut d.cfg.studio.profiles {
        p.desktop.wallpaper = None;
    }
    let capture = |d: &mut Desk| -> Result<()> {
        d.widget_dirty = true;
        for s in d.widgets.values_mut() {
            s.wake();
        }
        d.main.wake();
        d.render()?;
        for key in &d.cfg.widgets {
            let s = d
                .widgets
                .get(key)
                .with_context(|| format!("missing widget {key}"))?;
            ensure!(!unsafe { IsWindowVisible(s.hwnd) }.as_bool());
            ensure!(unsafe { GetParent(s.hwnd) }? == h);
            if group_name(key).is_none() {
                let img = d.gpu.readback(&s.texture()?, 0)?;
                save_png(&d.data.join(format!("widget-{key}.png")), img)?;
            }
        }
        Ok(())
    };
    d.switch_profile(0)?;
    ensure!(d.widgets.contains_key("todo") && d.widgets.contains_key("apps:办公学习"));
    capture(&mut d)?;
    let note = d.widgets["note"].hwnd;
    let hit = d.panel.hits[&(note.0 as usize)]
        .iter()
        .find(|v| v.name == "note")
        .context("note editor")?
        .clone();
    d.edit(note, &hit)?;
    let edit = d.editor.as_ref().unwrap().hwnd;
    unsafe {
        SetWindowTextW(edit, &windows::core::HSTRING::from("待保存"))?;
    }
    d.edited()?;
    ensure!(d.note_due.is_some() && d.cfg.note == "待保存");
    ensure!(Config::read(&d.data)?.note != "待保存");
    ensure!(d.quick("cycle").is_err());
    d.note_due = Some(Instant::now());
    d.collect();
    ensure!(Config::read(&d.data)?.note == "待保存");
    unsafe {
        SetWindowTextW(edit, &windows::core::HSTRING::from("保留这条便签"))?;
    }
    d.end_edit()?;
    ensure!(Config::read(&d.data)?.note == "保留这条便签");
    let original = d.cfg.widgets.clone();
    d.quick("hide")?;
    ensure!(d.hidden && d.cfg.widgets == original);
    d.quick("hide")?;
    ensure!(!d.hidden && d.cfg.widgets == original);
    d.quick("cycle")?;
    ensure!(d.widgets.contains_key("gpu") && d.cfg.studio.power.fullscreen);
    capture(&mut d)?;
    d.quick("use|2")?;
    ensure!(d.widgets.contains_key("weather") && d.cfg.muted);
    d.cfg.locked = true;
    d.widget_sync()?;
    let clock = d.widgets["clock"].hwnd;
    ensure!(unsafe { GetWindowLongPtrW(clock, GWLP_USERDATA) } == 0);
    d.edit_layout()?;
    ensure!(d.cfg.locked && d.panel.studio.editing);
    ensure!(unsafe { GetWindowLongPtrW(clock, GWLP_USERDATA) } != 0);
    ensure!(d.quick("cycle").is_err());
    d.edit_layout()?;
    ensure!(d.cfg.locked && !d.panel.studio.editing);
    d.panel.studio.style_key = "clock".into();
    for name in ["opacity-", "radius-", "glass-", "font"] {
        d.studio_action(&format!("style|{name}"))?;
    }
    let mut alpha = 0;
    unsafe {
        GetLayeredWindowAttributes(clock, None, Some(&mut alpha), None)?;
    }
    ensure!(alpha == d.cfg.studio.style("clock").alpha(d.cfg.opacity));
    ensure!(d.cfg.studio.style("weather").opacity.is_none());
    capture(&mut d)?;
    d.collapse_widget("clock")?;
    ensure!(d.cfg.collapsed.contains("clock"));
    d.studio_action("undo|0")?;
    ensure!(!d.cfg.collapsed.contains("clock") && d.widgets.contains_key("clock"));
    d.cfg.studio.profiles[0].desktop.wallpaper = Some("missing".into());
    ensure!(d.switch_profile(0).is_err());
    ensure!(d.cfg.studio.active.as_deref() == Some("夜间模式") && d.widgets.contains_key("clock"));
    d.cfg.studio.profiles[0].desktop.wallpaper = None;
    d.cfg.studio.automation = true;
    d.cfg.studio.profiles[0].rule.time = Some(0);
    d.run_schedule()?;
    ensure!(d.cfg.studio.active.as_deref() == Some("工作模式"));
    d.cfg.studio.profiles[1].rule.process = std::env::current_exe()?
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    d.run_schedule()?;
    ensure!(d.cfg.studio.active.as_deref() == Some("游戏模式"));
    d.cfg.studio.profiles[1].rule.process.clear();
    d.run_schedule()?;
    ensure!(d.cfg.studio.active.as_deref() == Some("工作模式"));
    ensure!(d.cfg.note == "保留这条便签");
    d.scheduler.rules_changed();
    d.cfg.studio.active = None;
    d.cfg.studio.profiles[0].rule.time = None;
    d.cfg.studio.profiles[1].rule.process = std::env::current_exe()?
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    d.cfg.opacity = 71;
    d.run_schedule()?;
    ensure!(d.cfg.studio.active.as_deref() == Some("游戏模式"));
    d.cfg.note = "切换时新增".into();
    d.cfg.studio.profiles[1].rule.process.clear();
    d.run_schedule()?;
    ensure!(d.cfg.studio.active.is_none() && d.cfg.widgets == original);
    ensure!(d.cfg.opacity == 71 && d.cfg.note == "切换时新增");
    d.cfg.note = "保留这条便签".into();
    d.cfg.studio.automation = false;
    d.switch_profile(0)?;
    d.cfg.favorites.push("wind".into());
    let file = d.data.join("profiles.json");
    d.cfg.export(&file)?;
    d.cfg.favorites.clear();
    d.cfg.note.clear();
    d.switch_profile(2)?;
    d.restore_backup(Config::import(&file)?)?;
    ensure!(d.cfg.note == "保留这条便签" && d.cfg.favorites == ["wind"]);
    ensure!(d.cfg.widgets == original && d.cfg.studio.active.as_deref() == Some("工作模式"));
    let mut duplicate = d.cfg.clone();
    duplicate
        .studio
        .bindings
        .insert("prev".into(), "Ctrl+Alt+N".into());
    ensure!(d.restore_backup(duplicate).is_err() && d.cfg.studio.bindings.is_empty());

    // Deliver WM_HOTKEY only to this private manager. No system key is registered
    // or pressed, and stale notifications after disabling keys must be ignored.
    let chord = |d: &mut Desk, index: i32| -> Result<()> {
        unsafe {
            SendMessageW(
                h,
                WM_HOTKEY,
                Some(WPARAM((shortcuts::FIRST + index) as usize)),
                Some(LPARAM(0)),
            );
        }
        while let Some((window, event)) = native::next() {
            if event["cmd"] == "hotkey" {
                ensure!(window == h && d.handle(window, event)?);
                return Ok(());
            }
        }
        anyhow::bail!("Manager did not receive shortcut")
    };
    d.studio_action("keys")?;
    chord(&mut d, 4)?;
    ensure!(d.hidden);
    chord(&mut d, 4)?;
    ensure!(!d.hidden);
    chord(&mut d, 5)?;
    ensure!(d.cfg.studio.active.as_deref() == Some("游戏模式"));
    d.studio_action("keys")?;
    chord(&mut d, 5)?;
    ensure!(d.cfg.studio.active.as_deref() == Some("游戏模式"));
    ensure!(!unsafe { IsWindowVisible(h) }.as_bool());
    Ok(())
}

#[test]
#[ignore = "isolated imports, corrupt media, retry and silent hover preview"]
fn import_roundtrip() -> Result<()> {
    use std::fs;
    ensure!(!config::data_dir()?.join("settings.json").exists());
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    ensure!(!unsafe { IsWindowVisible(d.main.hwnd) }.as_bool());
    let _parent = HiddenParent::new(d.main.hwnd);
    println!("Hidden import test at {}", d.data.display());
    d.icons = None;
    d.entries.clear();
    d.walls.retain(|w| w.source != "system");
    let sample = fixture_gif(&d.data, &[15])?;
    let other = d.data.join("另一名称.gif");
    let broken = d.data.join("损坏的动图.gif");
    let invalid_video = d.data.join("损坏的视频.mp4");
    fs::copy(&sample.file, &other)?;
    fs::write(&broken, b"GIF89a")?;
    fs::write(&invalid_video, b"not a video")?;
    let wait = |d: &mut Desk| -> Result<()> {
        let start = Instant::now();
        while d.importing.is_some() {
            d.collect();
            ensure!(start.elapsed() < Duration::from_secs(15));
            std::thread::sleep(Duration::from_millis(5));
        }
        ensure!(!d.panel.files.import.running);
        Ok(())
    };
    d.import_walls(
        vec![
            sample.file.clone(),
            sample.file.clone(),
            other.clone(),
            broken.clone(),
            invalid_video.clone(),
        ],
        false,
    )?;
    wait(&mut d)?;
    let report = &d.panel.files.import;
    ensure!(
        report.completed == 4 && report.total == 4 && report.added == 1 && report.reused() == 1,
        "{} {} {} {:?}",
        report.completed,
        report.total,
        report.added,
        report.errors
    );
    ensure!(report.retry == [broken.clone(), invalid_video.clone()]);
    ensure!(d.cfg.imports.len() == 1 && fs::read(&d.cfg.imports[0])? == fs::read(&sample.file)?);
    d.studio_action("report")?;
    d.main.wake();
    snapshot(&mut d, "failed-imports.png")?;
    let fixed = fixture_gif(&d.data, &[7, 8])?;
    fs::copy(fixed.file, &broken)?;
    let builtin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui/videos/ningning-bridal.mp4");
    let video = builtin.is_file();
    if video {
        fs::copy(&builtin, &invalid_video)?;
    }
    click(&mut d, "studio", "retry")?;
    wait(&mut d)?;
    let report = &d.panel.files.import;
    ensure!(
        report.completed == 2
            && report.added == 1 + usize::from(video)
            && report.errors.len() == usize::from(!video),
        "{:?}",
        report.errors
    );
    ensure!(d.cfg.imports.len() == 2 + usize::from(video));
    ensure!(Config::read(&d.data)?.imports == d.cfg.imports);
    ensure!(fs::read_dir(imports::folder(&d.data)?)?.count() == d.cfg.imports.len());
    if !video {
        return Ok(());
    }
    let id = d
        .walls
        .iter()
        .find(|w| w.kind == "video" && w.source == "import")
        .context("imported video")?
        .id
        .clone();
    d.cfg.studio.hover = true;
    d.panel.jump(0);
    d.dirty = true;
    d.main.wake();
    d.render()?;
    let [x, y, w, h] = d.panel.hits[&(d.main.hwnd.0 as usize)]
        .iter()
        .find(|v| v.name == "select" && v.id == id)
        .context("video not above fold")?
        .area;
    d.panel.mouse = [x + w / 2., y + h / 2.];
    d.update_library();
    ensure!(d.hover_delay().is_some() && d.panel.files.hover.is_none());
    let start = Instant::now();
    while d.panel.files.hover.is_none() {
        d.update_library();
        ensure!(start.elapsed() < Duration::from_secs(4));
        std::thread::sleep(Duration::from_millis(8));
    }
    ensure!(
        d.panel.files.hover.as_ref() == Some(&id) && d.gpu.images.contains_key(library::HOVER_KEY)
    );
    ensure!(d.player.is_none() && d.cfg.current.is_none());
    d.panel.mouse = [0., 0.];
    d.update_library();
    ensure!(
        d.hover.is_none()
            && d.panel.files.hover.is_none()
            && !d.gpu.images.contains_key(library::HOVER_KEY)
    );
    d.show_details(&id)?;
    let start = Instant::now();
    while !d.panel.files.details.contains_key(&id) {
        d.update_library();
        ensure!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    ensure!(d.panel.files.details[&id]
        .resolution
        .is_some_and(|res| res.0 >= 3840));
    Ok(())
}

#[test]
#[ignore = "renders the built-in desktop templates with private virtual desktop windows"]
fn gallery_roundtrip() -> Result<()> {
    ensure!(!config::data_dir()?.join("settings.json").exists());
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    let h = d.main.hwnd;
    let _parent = HiddenParent::new(h);
    d.icons = None;
    d.entries.clear();
    d.walls.retain(|v| v.source != "system");
    println!("Gallery snapshots at {}", d.data.display());
    let draw = |d: &mut Desk| -> Result<()> {
        d.main.wake();
        d.dirty = true;
        d.render()?;
        ensure!(!unsafe { IsWindowVisible(h) }.as_bool());
        Ok(())
    };
    d.panel.jump(view::STUDIO);
    d.apply("moon")?;
    d.panel.toast = None;
    d.panel.jump(view::STUDIO);
    let start = Instant::now();
    while !["wind", "city", "moon"]
        .iter()
        .all(|key| d.gpu.images.contains_key(*key))
    {
        draw(&mut d)?;
        ensure!(
            start.elapsed() < Duration::from_secs(5),
            "missing template thumbnail"
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    d.main.wake();
    snapshot(&mut d, "templates.png")?;
    for template in ["work", "game", "night"] {
        draw(&mut d)?;
        click(&mut d, "studio", &format!("template|{template}"))?;
    }
    d.cfg.studio.profiles[0].rule.time = Some(510);
    d.cfg.studio.profiles[1].rule.process = "steam.exe".into();
    d.cfg.studio.profiles[2].rule.time = Some(1320);
    draw(&mut d)?;
    click(&mut d, "studio", "auto")?;
    ensure!(d.cfg.studio.automation);
    draw(&mut d)?;
    click(&mut d, "studio", "use|2")?;
    ensure!(d.cfg.studio.active.as_deref() == Some("夜间模式"));
    d.panel.toast = None;
    d.main.wake();
    snapshot(&mut d, "desktop-profiles.png")?;
    unsafe {
        SetWindowPos(
            h,
            None,
            0,
            0,
            (880. * native::scale()) as i32,
            (610. * native::scale()) as i32,
            SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
        )?;
    }
    draw(&mut d)?;
    let actions = &d.panel.hits[&(h.0 as usize)];
    for id in [
        "use|0",
        "replace|0",
        "rename|0",
        "delete|0",
        "at|0",
        "process|0",
    ] {
        let action = actions
            .iter()
            .rev()
            .find(|hit| hit.id == id)
            .with_context(|| format!("missing {id}"))?;
        let [x, y, w, h] = action.area;
        ensure!(
            w >= 50.
                && h >= 30.
                && view::hit_at(actions, [x + w / 2., y + h / 2.]).is_some_and(|hit| hit.id == id)
        );
    }
    d.main.wake();
    snapshot(&mut d, "profiles-compact.png")?;
    d.reset()
}

#[test]
#[ignore = "exercises repeated graphics teardown with pending COM and video jobs"]
fn shutdown_roundtrip() -> Result<()> {
    let data = config::data_dir()?;
    ensure!(!data.join("settings.json").exists());
    let tiny = fixture_gif(&data, &[20])?;
    println!("Hidden shutdown test at {}", data.display());
    for round in 0..4 {
        let _runtime = Runtime::new()?;
        let mut d = Desk::new()?;
        let hwnd = d.main.hwnd;
        let _parent = HiddenParent::new(hwnd);
        d.walls.retain(|w| w.source != "system");
        d.panel.page = view::STUDIO;
        d.panel.studio.tab = 0;
        d.render()?;
        let wall = d
            .walls
            .iter()
            .find(|w| w.kind == "video")
            .unwrap_or(&tiny)
            .clone();
        if !d.walls.iter().any(|w| w.id == wall.id) {
            d.walls.push(wall.clone());
        }
        let (ready, started) = mpsc::channel();
        let (done, exited) = mpsc::channel();
        d.workers.spawn(move |closing| {
            ready.send(()).unwrap();
            while !closing.requested() {
                std::thread::park_timeout(Duration::from_millis(1));
            }
            done.send(()).unwrap();
        });
        started.recv_timeout(Duration::from_secs(5))?;
        d.scan();
        d.panel
            .tools
            .graphics
            .poll(true, hwnd.0 as usize, &mut d.workers);
        d.show_details(&wall.id)?;
        d.update_library();
        d.import_walls(vec![tiny.file.clone()], false)?;
        // Keep more thumbnails queued than can fit in the output channel.
        for i in 0..5 {
            d.thumbs
                .requests
                .try_send((format!("pending-{i}"), wall.file.clone()))?;
        }
        std::thread::sleep(Duration::from_millis([0, 5, 15, 40][round]));
        let start = Instant::now();
        drop(d);
        ensure!(
            exited.try_recv().is_ok(),
            "worker survived manager shutdown"
        );
        ensure!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        native::unregister_test_class()?;
        println!("Shutdown {} finished in {:?}", round + 1, start.elapsed());
    }
    Ok(())
}
