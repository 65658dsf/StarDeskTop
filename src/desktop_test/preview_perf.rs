//! Opt-in, off-screen measurement of the actual manager, with an isolated player.
use super::*;
use std::cell::RefCell;

#[derive(Default)]
struct Totals {
    main: usize,
    count: u32,
    hidden: u32,
    draw: Duration,
    present: Duration,
    widgets: u32,
    skipped: u32,
    widget_draw: Duration,
    widget_present: Duration,
    frames: Vec<Instant>,
}

thread_local! {
    static TRACE:RefCell<Option<Totals>> = const{RefCell::new(None)};
}
pub(crate) fn note(hwnd: HWND, draw: Duration, present: Duration, occluded: bool, busy: bool) {
    TRACE.with_borrow_mut(|trace| {
        let Some(t) = trace else { return };
        if draw + present > Duration::from_millis(15)
            && std::env::var_os("STARDESK_PERF_STALLS").is_some()
        {
            eprintln!(
                "{} #{} draw {:.2} present {:.2}",
                if t.main == hwnd.0 as usize {
                    "main"
                } else {
                    "widget"
                },
                t.count,
                draw.as_secs_f64() * 1000.,
                present.as_secs_f64() * 1000.
            );
        }
        if t.main == hwnd.0 as usize {
            t.draw += draw;
            t.present += present;
            t.hidden += occluded as u32;
            if busy {
                t.skipped += 1;
            } else {
                t.count += 1;
                t.frames.push(Instant::now());
            }
        } else {
            t.widgets += 1;
            t.skipped += u32::from(busy);
            t.widget_draw += draw;
            t.widget_present += present;
        }
    })
}
pub(crate) fn stats(frames: &[Instant]) -> String {
    let mut gaps = frames
        .windows(2)
        .map(|p| p[1].duration_since(p[0]).as_secs_f64() * 1000.)
        .collect::<Vec<_>>();
    gaps.sort_by(f64::total_cmp);
    let p = |q: usize| gaps[(gaps.len() * q).div_ceil(100) - 1];
    let fps = (frames.len() - 1) as f64
        / frames
            .last()
            .unwrap()
            .duration_since(frames[0])
            .as_secs_f64();
    format!(
        "{fps:.2} FPS, {} frames, gaps p50/p95/p99/max {:.2}/{:.2}/{:.2}/{:.2}ms",
        frames.len(),
        p(50),
        p(95),
        p(99),
        p(100)
    )
}
fn measure(d: &mut Desk, label: &str, duration: Duration, scroll: bool) -> Result<f64> {
    let shown = unsafe { IsWindowVisible(d.main.hwnd) }.as_bool();
    let started = Instant::now();
    let begin = d.live.as_ref().unwrap().frames;
    let mut idle = Duration::ZERO;
    let mut passes = 0;
    let mut wheel = 0;
    TRACE.set(Some(Totals {
        main: d.main.hwnd.0 as usize,
        ..Default::default()
    }));
    while started.elapsed() < duration {
        if scroll && started.elapsed().as_millis() >= wheel * 150 {
            d.panel
                .wheel(if wheel.is_multiple_of(2) { 1. } else { -1. });
            d.dirty = true;
            wheel += 1;
        }
        ensure!(d.pump()?);
        if !shown && !d.visible {
            d.visible = true;
            d.main.wake();
            d.render()?;
        }
        passes += 1;
        {
            let wait = Instant::now();
            d.wait_for_frame();
            idle += wait.elapsed();
        }
    }
    let elapsed = started.elapsed();
    let t = TRACE.take().unwrap();
    ensure!(
        d.live.is_some()
            && d.player.is_some()
            && shown == unsafe { IsWindowVisible(d.main.hwnd) }.as_bool()
    );
    let frames = d.live.as_ref().unwrap().frames - begin;
    ensure!(
        t.frames.len() >= 2 && t.hidden == 0,
        "not enough successful presents ({passes} pumps, {frames} samples, {} occluded)",
        t.hidden
    );
    let avg = |t1: Duration| t1.as_secs_f64() * 1000. / f64::from(t.count);
    let hz = elapsed.as_secs_f64();
    let actual = frames as f64 / hz;
    println!(
        "{label} {hz:.3}s: video {actual:.2}/s, {}, {passes} pumps, {} widgets {:.1} updates/s, {} busy, \
        avg ms per frame: main draw {:.2} swap {:.2}, widget draw {:.2} swap {:.2}, wait {:.2}, other {:.2}",
        stats(&t.frames), d.widgets.len(),t.widgets as f64/hz,t.skipped, avg(t.draw), avg(t.present),
        avg(t.widget_draw), avg(t.widget_present), avg(idle),
        avg(elapsed-t.draw-t.present-t.widget_draw-t.widget_present-idle)
    );
    Ok(actual)
}
#[test]
#[ignore = "isolated 4K60 preview benchmark, windows hidden unless STARDESK_PERF_COMPOSE is set"]
fn preview_throughput() -> Result<()> {
    ensure!(!config::data_dir()?.join("settings.json").exists());
    let _runtime = Runtime::new()?;
    struct Host(HWND);
    impl Drop for Host {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    let host = Host(unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            2560,
            1600,
            None,
            None,
            None,
            None,
        )?
    });
    let _parent = HiddenParent::new(host.0);
    let mut d = Desk::new()?;
    let shown = std::env::var_os("STARDESK_PERF_COMPOSE").is_some();
    let show = |h: HWND| -> Result<()> {
        if shown {
            unsafe {
                let x =
                    GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN) - 1;
                let y =
                    GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN) - 1;
                SetWindowLongW(
                    h,
                    GWL_EXSTYLE,
                    (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as i32,
                );
                SetWindowPos(
                    h,
                    Some(HWND_BOTTOM),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )?;
            }
        }
        Ok(())
    };
    show(d.main.hwnd)?;
    d.cfg.auto_scan = false;
    d.cfg.extension = false;
    d.icons = None;
    d.entries.clear();
    d.walls.retain(|v| v.source != "system");
    d.cfg.muted = true;
    d.cfg.system_accent = false;
    d.cfg.glass = true;
    d.cfg.studio.power = Default::default();
    d.cfg.studio.hover = false;
    let id = "ningning-bridal";
    // Exercise the same number of visible cards without opening any personal imports.
    let video = d
        .walls
        .iter()
        .find(|w| w.id == id)
        .context("缺少内置 4K 视频")?
        .clone();
    for i in 0..2 {
        d.walls.insert(
            0,
            Wall {
                id: format!("extra-{i}"),
                title: format!("本地视频 {i}"),
                source: "import",
                ..video.clone()
            },
        );
    }
    d.outputs.devices = crate::engine_test::virtual_screens();
    ensure!(d.pump()?);
    d.visible = true;
    d.apply(id)?;
    ensure!(d.player.as_ref().is_some_and(|p| p.direct));
    println!(
        "Manager {}x{} scale={} path={}",
        d.main.width,
        d.main.height,
        d.main.dpi,
        d.data.display()
    );
    let duration = Duration::from_secs(
        std::env::var("STARDESK_PERF_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(4),
    );
    measure(&mut d, "startup", Duration::from_millis(1000), false)?;
    let warmup = duration.min(Duration::from_secs(8));
    measure(&mut d, "library", warmup, false)?;
    d.cfg.widgets = vec!["system".into(), "weather".into()];
    for i in 1..=9 {
        let name = format!("分组{i}");
        d.cfg.groups.push(name.clone());
        d.cfg.widgets.push(group_key(&name));
        for j in 0..4 {
            let id = format!("app-{i}-{j}");
            d.entries.push(apps::Entry {
                id,
                title: format!("应用{j}"),
                path: Default::default(),
                group: name.clone(),
                auto: name.clone(),
                application: true,
                accepts_files: false,
                icon: String::new(),
                added: false,
            });
        }
    }
    d.widget_sync()?;
    ensure!(
        d.widgets.len() == 11
            && d.widgets
                .values()
                .all(|v| !unsafe { IsWindowVisible(v.hwnd) }.as_bool())
    );
    show(host.0)?;
    measure(&mut d, "warm widgets", Duration::from_millis(500), false)?;
    ensure!(d.widgets.values().all(|s| s.presented_at.is_some()));
    let f3 = MSG {
        hwnd: d.main.hwnd,
        message: WM_KEYDOWN,
        wParam: WPARAM(VK_F3.0 as usize),
        ..Default::default()
    };
    ensure!(d.meter_key(&f3) && d.panel.meter.is_some());
    ensure!(
        d.meter_key(&MSG {
            lParam: LPARAM(1 << 30),
            ..f3
        }) && d.panel.meter.is_some()
    );
    measure(&mut d, "11 widgets", duration, false)?;
    if duration >= Duration::from_secs(2) {
        let label = d.panel.meter.as_ref().unwrap().label(id);
        println!("F3: {label}");
        ensure!(label.contains("FPS"));
    }
    ensure!(d.meter_key(&f3) && d.panel.meter.is_none());
    ensure!(d.panel.limit > 0.);
    measure(&mut d, "scroll", Duration::from_secs(3), true)?;
    d.cfg.studio.power.preview_fps = 30;
    let capped = measure(&mut d, "30 cap", Duration::from_secs(3), false)?;
    ensure!(capped <= 31., "30 FPS preview limit was not honored");
    d.cfg.studio.power.preview_fps = 0;
    d.cfg.glass = false;
    measure(&mut d, "no glass", warmup, false)?;
    if std::env::var_os("STARDESK_PERF_SNAPSHOT").is_some() {
        d.cfg.glass = true;
        ensure!(d.meter_key(&f3));
        measure(&mut d, "meter", Duration::from_secs(3), false)?;
        snapshot(&mut d, "fps.png")?;
    }
    if let Ok(stats) = std::fs::read_to_string(d.data.join("desktop-timing")) {
        println!("desktop player {stats}");
    }
    memory();
    Ok(())
}

#[test]
#[ignore = "requires D3D11 with an isolated test window"]
fn last_presented_frame_is_preserved() -> Result<()> {
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    let s = &mut d.main;
    let g = &mut d.gpu;
    for rgb in [0x297add_u32, 0xfe3211, 0x323366] {
        let area = [0., 0., s.width, s.height];
        ensure!(s.frame(g, false, |g, s| {
            g.begin(s);
            g.fill(area, 0., rgb, 1.);
            g.end()
        })?);
        let old = s.snapshot(g)?;
        ensure!(s.frame(g, false, |g, s| {
            g.begin(s);
            g.fill(area, 0., 0, 1.);
            g.blend(&old, area, 1.);
            g.end()
        })?);
        let image = g.readback(&s.texture()?, 0)?;
        let (pixels, extra) = image.bytes.as_chunks::<4>();
        let expected = (0xff000000 | rgb).to_le_bytes();
        ensure!(extra.is_empty() && !pixels.is_empty() && pixels.iter().all(|p| *p == expected));
    }
    Ok(())
}
