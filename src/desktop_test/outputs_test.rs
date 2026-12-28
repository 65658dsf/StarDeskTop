//! Safe native integration tests. The child is this same test executable,
//! running the engine under its own private, invisible parent window.
use super::*;
use config::DisplayMode;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

pub(crate) fn engine_command(
    dir: &Path,
    path: &Path,
    wall: &Wall,
    direct: bool,
) -> Result<Command> {
    let root = config::data_dir()?;
    ensure!(dir.starts_with(&root));
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.args([
        "--ignored",
        "--exact",
        "engine_test::engine_peer",
        "--nocapture",
    ])
    .env("STARDESK_TEST_DIR", root)
    .env(
        "STARDESK_TEST_STREAM",
        if direct { Path::new("--direct") } else { path },
    )
    .stdout(Stdio::null());
    if direct {
        cmd.env("STARDESK_TEST_SOURCE", &wall.file);
    }
    Ok(cmd)
}

fn wait_for(d: &mut Desk, screen: &str, expected: &str) -> Result<()> {
    let id = |d: &Desk| -> Option<u32> {
        if screen.is_empty() {
            d.player.as_ref().map(player::Player::id)
        } else {
            d.outputs.extra.get(screen).map(|s| s.player.id())
        }
    };
    let pid = id(d).context("Player not started")?;
    let file = d.data.join(format!("engine-{pid}"));
    let start = Instant::now();
    loop {
        d.render()?;
        ensure!(
            id(d) == Some(pid),
            "Engine exited unexpectedly {:?}",
            d.panel.toast
        );
        let got = fs::read_to_string(&file).unwrap_or_default();
        if got == expected {
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(10),
            "Screen {screen}, wanted {expected}, got {got}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[test]
#[ignore = "uses native manager, real playback processes and two invisible virtual screens"]
fn outputs_roundtrip() -> Result<()> {
    ensure!(!config::data_dir()?.join("settings.json").exists());
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    ensure!(!unsafe { IsWindowVisible(d.main.hwnd) }.as_bool());
    let _parent = HiddenParent::new(d.main.hwnd);
    println!("Hidden engine outputs at {}", d.data.display());
    d.icons = None;
    d.entries.clear();
    d.walls.retain(|v| v.source != "system");
    d.cfg.muted = true;
    d.outputs.devices = crate::engine_test::virtual_screens();
    d.apply("wind")?;
    wait_for(&mut d, "", "800x450 false 0")?;
    let primary = d.player.as_ref().unwrap().id();
    d.set_display_mode(DisplayMode::Mirror)?;
    wait_for(&mut d, "", "800x450+300x520 false 0")?;
    d.quick("pause")?;
    d.set_display_mode(DisplayMode::Span)?;
    wait_for(&mut d, "", "1100x520 true 0")?;
    d.quick("pause")?;
    wait_for(&mut d, "", "1100x520 false 0")?;
    d.set_display_mode(DisplayMode::Separate)?;
    d.assign_screen("portrait", "moon")?;
    wait_for(&mut d, "", "800x450 false 0")?;
    wait_for(&mut d, "portrait", "300x520 false 0")?;
    ensure!(d.player.as_ref().unwrap().id() == primary);
    let secondary = d.outputs.extra["portrait"].player.id();
    let broken = d.data.join("broken.png");
    fs::write(&broken, b"invalid")?;
    let mut wall = d.walls.iter().find(|w| w.id == "wind").unwrap().clone();
    wall.id = "broken".into();
    wall.file = broken;
    d.walls.push(wall);
    ensure!(d.assign_screen("portrait", "broken").is_err());
    ensure!(d.outputs.extra["portrait"].player.id() == secondary);
    ensure!(d.cfg.studio.screens.assignments["portrait"] == "moon");
    ensure!(Config::read(&d.data)?.studio.screens == d.cfg.studio.screens);
    // A profile changes both monitors together. A broken secondary must not
    // restart the current primary, resume playback, or show hidden widgets.
    d.cfg.store_profile("original", false)?;
    let mut attempted = d.cfg.clone();
    attempted.current = Some("city".into());
    attempted
        .studio
        .screens
        .assignments
        .insert("portrait".into(), "broken".into());
    attempted.store_profile("unavailable", false)?;
    d.cfg.studio.profiles = attempted.studio.profiles;
    d.save()?;
    d.quick("pause")?;
    d.quick("hide")?;
    ensure!(d.switch_profile(1).is_err());
    ensure!(
        d.player.as_ref().unwrap().id() == primary,
        "primary replaced on failed switch"
    );
    ensure!(d.outputs.extra["portrait"].player.id() == secondary);
    ensure!(d.paused && d.hidden && d.cfg.current.as_deref() == Some("wind"));
    ensure!(d.cfg.studio.active.as_deref() == Some("original"));
    ensure!(Config::read(&d.data)?.studio == d.cfg.studio);
    d.quick("hide")?;
    d.quick("pause")?;
    d.studio_action("power|lock")?;
    d.studio_action("power|fullscreen")?;
    d.studio_action("power|fps")?;
    let sensor = d.data.join("power");
    fs::write(&sensor, "lock")?;
    wait_for(&mut d, "", "800x450 true 15")?;
    wait_for(&mut d, "portrait", "300x520 true 15")?;
    d.quick("pause")?;
    fs::write(&sensor, "")?;
    wait_for(&mut d, "", "800x450 true 15")?;
    d.quick("pause")?;
    wait_for(&mut d, "", "800x450 false 15")?;
    fs::write(&sensor, "full")?;
    wait_for(&mut d, "portrait", "300x520 true 15")?;
    d.studio_action("power|fps")?;
    d.studio_action("power|battery")?;
    fs::write(&sensor, "battery")?;
    wait_for(&mut d, "", "800x450 false 15")?;
    wait_for(&mut d, "portrait", "300x520 false 15")?;
    d.studio_action("power|battery")?;
    wait_for(&mut d, "", "800x450 true 30")?;
    fs::write(&sensor, "")?;
    wait_for(&mut d, "", "800x450 false 30")?;
    wait_for(&mut d, "portrait", "300x520 false 30")?;
    let pids = (
        d.player.as_ref().unwrap().id(),
        d.outputs.extra["portrait"].player.id(),
    );
    d.quick("pause")?;
    d.player.as_mut().unwrap().prepare_keep(true)?;
    d.outputs.prepare(true)?;
    let start = Instant::now();
    while !d.outputs.ready()? || !d.player.as_mut().unwrap().keep_ready()? {
        ensure!(start.elapsed() < Duration::from_secs(6));
        std::thread::sleep(Duration::from_millis(10));
    }
    d.outputs.commit(d.player.as_mut().unwrap())?;
    d.player = None;
    d.outputs.clear();
    d.apply("wind")?;
    ensure!(d.paused);
    ensure!(
        pids == (
            d.player.as_ref().unwrap().id(),
            d.outputs.extra["portrait"].player.id()
        )
    );
    d.quick("pause")?;
    wait_for(&mut d, "portrait", "300x520 false 30")?;
    d.assign_screen("portrait", "")?;
    ensure!(d.outputs.extra.is_empty());
    // A short (20 ms) frame must not be filtered by video rate limiting.
    let gif = fixture_gif(&d.data, &[2, 12])?;
    let gifid = gif.id.clone();
    d.walls.push(gif);
    d.apply(&gifid)?;
    let start = Instant::now();
    while d.player.as_ref().unwrap().preparing() {
        ensure!(start.elapsed() < Duration::from_secs(5));
        d.render()?;
        std::thread::sleep(Duration::from_millis(3));
    }
    wait_for(&mut d, "", "800x450 false 30")?;
    let cache = fs::read_dir(d.data.join("playback"))?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|s| s == "sdw"))
        .context("GIF cache")?;
    let bytes = fs::read(cache)?;
    let mut pos = 8;
    for target in [0, 20, 140] {
        let time = u32::from_le_bytes(bytes[pos..pos + 4].try_into()?);
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into()?);
        ensure!(time == target && (size == 0) == (time == 140));
        pos += 8 + size as usize;
    }
    ensure!(pos == bytes.len());
    d.cfg.studio.playlist.items = vec!["wind".into(), "moon".into()];
    d.cfg.studio.playlist.mode = config::Rotation::Sequence;
    d.cfg.studio.playlist.minutes = 1;
    d.scheduler.last = Some(Instant::now() - Duration::from_secs(61));
    // The virtual engines read the test power file. Drive the manager's
    // matching state here too, independent of the real foreground window.
    d.outputs.sensor.current = display::Conditions {
        fullscreen: true,
        ..Default::default()
    };
    d.run_schedule()?;
    ensure!(d.cfg.current.as_ref() == Some(&gifid));
    d.outputs.sensor.current = display::Conditions::default();
    d.run_schedule()?;
    ensure!(d.cfg.current.as_deref() == Some("wind"));
    d.quick("next")?;
    ensure!(d.cfg.current.as_deref() == Some("moon"));
    d.quick("random")?;
    ensure!(d.cfg.current.as_deref() == Some("wind"));
    d.cfg.studio.playlist.mode = config::Rotation::DayNight;
    d.cfg.studio.playlist.day = Some("moon".into());
    d.cfg.studio.playlist.night = Some("moon".into());
    d.run_schedule()?;
    ensure!(d.cfg.current.as_deref() == Some("moon"));
    d.cfg.studio.playlist.mode = config::Rotation::Off;
    let video = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/videos/ningning-bridal.mp4");
    if video.is_file() {
        let wall = wallpaper::load(&video, "import")?;
        let id = wall.id.clone();
        d.walls.push(wall);
        d.set_display_mode(DisplayMode::Mirror)?;
        d.apply(&id)?;
        wait_for(&mut d, "", "800x450+300x520 false 30")?;
        ensure!(d.player.as_ref().unwrap().direct);
        d.quick("pause")?;
        wait_for(&mut d, "", "800x450+300x520 true 30")?;
        d.quick("pause")?;
        d.visible = false;
        let pid = d.player.as_ref().unwrap().id();
        let report = d.data.join(format!("loop-{pid}"));
        let start = Instant::now();
        let (last, count) = loop {
            d.render()?;
            ensure!(d.player.as_ref().is_some_and(|p| p.id() == pid && p.direct));
            if let Ok(summary) = fs::read_to_string(&report) {
                if let Some((last, count)) = summary.split_once(' ') {
                    break (last.parse::<u64>()?, count.parse::<u32>()?);
                }
            }
            ensure!(
                start.elapsed() < Duration::from_secs(45),
                "No loop after 45s"
            );
            std::thread::sleep(Duration::from_millis(40));
        };
        println!("Mirrored 4K 60 FPS at cap 30 across full loop: last {last}ms, {count} presented frames");
        ensure!((15_900..16_000).contains(&last) && (479..=481).contains(&count));
        engine_memory(d.player.as_ref().unwrap())?;
    }
    d.reset()?;
    ensure!(d.player.is_none() && d.outputs.extra.is_empty() && !d.paused);
    Ok(())
}
