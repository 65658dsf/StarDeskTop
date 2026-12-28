//! Run the production playback loop in a test subprocess. All child surfaces
//! live under an invisible window and only use generated screen coordinates.
use crate::{
    display::{Display, Sensor},
    engine_main, native,
};
use anyhow::{ensure, Context, Result};
use std::{cell::RefCell, fs, path::PathBuf};
use windows::{
    core::w,
    Win32::{Foundation::RECT, UI::WindowsAndMessaging::*},
};

pub fn virtual_screens() -> Vec<Display> {
    let main = if std::env::var_os("STARDESK_PERF_DESKTOP").is_some() {
        ("landscape", 0, 2560, 1600)
    } else {
        ("landscape", 0, 800, 450)
    };
    [main, ("portrait", -300, 0, 520)]
        .into_iter()
        .map(|(name, left, right, bottom)| Display {
            id: name.into(),
            label: name.into(),
            primary: left == 0,
            bounds: RECT {
                left,
                top: 0,
                right,
                bottom,
            },
        })
        .collect()
}

thread_local! {
    static DIR: PathBuf = PathBuf::from(std::env::var_os("STARDESK_TEST_DIR").unwrap());
    static PREVIOUS: RefCell<String> = const {RefCell::new(String::new())};
    static PRESENTS: RefCell<Option<Vec<std::time::Instant>>> = RefCell::new(
        std::env::var_os("STARDESK_PERF_DESKTOP").map(|_|Vec::new()));
    static TIMELINE: RefCell<(u128,u32)> = const {RefCell::new((0,0))};
}
pub fn note_frame(time: std::time::Duration) -> Result<()> {
    TIMELINE.with_borrow_mut(|state| {
        let position = time.as_millis();
        PRESENTS.with_borrow_mut(|times| -> Result<()> {
            let Some(frames) = times else { return Ok(()) };
            if state.0 > position && frames.len() > 1 {
                let stats = crate::desktop_test::preview_perf::stats(frames);
                DIR.with(|dir| fs::write(dir.join("desktop-timing"), stats))?;
                frames.clear();
            }
            frames.push(std::time::Instant::now());
            Ok(())
        })?;
        if state.0 > position {
            let file = format!("loop-{}", std::process::id());
            DIR.with(|dir| fs::write(dir.join(file), format!("{} {}", state.0, state.1)))?;
            state.1 = 0;
        }
        *state = (position, state.1 + 1);
        Ok(())
    })
}
pub fn simulate_power(sensor: &mut Sensor) {
    let source = DIR.with(|dir| fs::read_to_string(dir.join("power")).unwrap_or_default());
    sensor.current.battery = source == "battery";
    sensor.current.locked = source == "lock";
    sensor.current.fullscreen = source == "full";
}
pub fn engine_report(bounds: &[RECT], paused: bool, rate: u8) -> Result<()> {
    let size = bounds
        .iter()
        .map(|r| format!("{}x{}", r.right - r.left, r.bottom - r.top))
        .collect::<Vec<_>>()
        .join("+");
    let status = format!("{size} {paused} {rate}");
    PREVIOUS.with_borrow_mut(|old| -> Result<()> {
        if status != *old {
            DIR.with(|dir| fs::write(dir.join(format!("engine-{}", std::process::id())), &status))?;
            *old = status;
        }
        Ok(())
    })
}

#[test]
#[ignore = "subprocess of the isolated manager and engine integration test"]
fn engine_peer() -> Result<()> {
    let path = std::env::var_os("STARDESK_TEST_STREAM").context("Expected parent")?;
    let source = std::env::var_os("STARDESK_TEST_SOURCE").map(PathBuf::from);
    let host = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            1100,
            520,
            None,
            None,
            None,
            None,
        )?
    };
    ensure!(!unsafe { IsWindowVisible(host) }.as_bool());
    native::TEST_PARENT.set(Some(host));
    let result = engine_main::run(path.into(), true, source);
    native::TEST_PARENT.set(None);
    unsafe {
        DestroyWindow(host)?;
    }
    result
}
