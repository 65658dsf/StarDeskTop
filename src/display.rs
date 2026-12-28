//! Geometry and playback policy are shared with the detached engine.
use crate::config::{Battery, DisplayMode, Power};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use windows::{
    core::{BOOL, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Power::*, StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub id: String,
    pub label: String,
    pub bounds: RECT,
    pub primary: bool,
}
fn string(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())])
}
unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(h, &mut info.monitorInfo).as_bool() {
        let screens = &mut *(data.0 as *mut Vec<Display>);
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        let _ = EnumDisplayDevicesW(
            PCWSTR(info.szDevice.as_ptr()),
            0,
            &mut device,
            EDD_GET_DEVICE_INTERFACE_NAME,
        );
        let mut id = string(&device.DeviceID);
        if id.is_empty() || screens.iter().any(|s| s.id == id) {
            id = string(&info.szDevice);
        }
        let label = string(&device.DeviceString);
        screens.push(Display {
            id,
            label,
            bounds: info.monitorInfo.rcMonitor,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    BOOL(1)
}
pub fn displays() -> Vec<Display> {
    let mut screens = Vec::<Display>::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM((&mut screens as *mut Vec<Display>) as isize),
        );
        if screens.is_empty() {
            screens.push(Display {
                id: String::from("primary"),
                label: "主显示器".into(),
                primary: true,
                bounds: RECT {
                    left: 0,
                    top: 0,
                    right: GetSystemMetrics(SM_CXSCREEN),
                    bottom: GetSystemMetrics(SM_CYSCREEN),
                },
            });
        }
    }
    screens.sort_by_key(|s| (!s.primary, s.bounds.left, s.bounds.top));
    screens
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    pub mode: DisplayMode,
    /// Empty is the main engine. Secondary outputs must never fall back on
    /// top of the primary when unplugged.
    pub device: Option<String>,
    pub power: Power,
}
impl Output {
    #[allow(
        dead_code,
        reason = "shared implementation compiled separately by the manager and engine"
    )]
    pub fn rects(&self, screens: &[Display]) -> Vec<RECT> {
        if let Some(id) = &self.device {
            return screens
                .iter()
                .filter(|s| !s.primary && s.id == *id)
                .map(|s| s.bounds)
                .collect();
        }
        match self.mode {
            DisplayMode::Primary | DisplayMode::Separate => screens
                .iter()
                .filter(|v| v.primary)
                .map(|v| v.bounds)
                .collect(),
            DisplayMode::Mirror => screens.iter().map(|v| v.bounds).collect(),
            DisplayMode::Span => screens
                .iter()
                .map(|v| v.bounds)
                .reduce(|a, b| RECT {
                    left: a.left.min(b.left),
                    top: a.top.min(b.top),
                    right: a.right.max(b.right),
                    bottom: a.bottom.max(b.bottom),
                })
                .into_iter()
                .collect(),
        }
    }
}

// The manager may retarget an active engine without reopening the media.
pub const MODES: [DisplayMode; 4] = [
    DisplayMode::Primary,
    DisplayMode::Mirror,
    DisplayMode::Span,
    DisplayMode::Separate,
];

pub const RATES: [u8; 4] = [0, 15, 30, 60];
#[derive(Default, Debug, PartialEq)]
pub struct Conditions {
    pub locked: bool,
    pub fullscreen: bool,
    pub battery: bool,
}
impl Power {
    #[allow(
        dead_code,
        reason = "shared implementation compiled separately by the manager and engine"
    )]
    pub fn command(self) -> u8 {
        let rate = RATES
            .iter()
            .position(|x| *x == self.fps)
            .unwrap_or_default() as u8;
        0x80 | rate
            | (u8::from(self.lock) << 2)
            | (u8::from(self.fullscreen) << 3)
            | match self.battery {
                Battery::Normal => 0,
                Battery::Slow => 0x10,
                Battery::Pause => 0x20,
            }
    }
    #[allow(
        dead_code,
        reason = "shared implementation compiled separately by the manager and engine"
    )]
    pub fn parse(code: u8) -> Self {
        Self {
            fps: RATES[(code & 3) as usize],
            lock: code & 4 != 0,
            fullscreen: code & 8 != 0,
            battery: match code & 0x30 {
                0x10 => Battery::Slow,
                0x20 => Battery::Pause,
                _ => Battery::Normal,
            },
            preview_fps: 0,
        }
    }
    pub fn automatic(self, c: &Conditions) -> Option<&'static str> {
        if self.lock && c.locked {
            Some("已锁屏")
        } else if self.fullscreen && c.fullscreen {
            Some("全屏应用")
        } else if self.battery == Battery::Pause && c.battery {
            Some("电池供电")
        } else {
            None
        }
    }
    pub fn rate(self, c: &Conditions, preview: bool) -> u8 {
        let base = if preview { self.preview_fps } else { self.fps };
        if c.battery && self.battery == Battery::Slow {
            15
        } else {
            base
        }
    }
}
fn locked() -> bool {
    unsafe {
        let Ok(desktop) = GetThreadDesktop(GetCurrentThreadId()) else {
            return false;
        };
        let mut active = BOOL(0);
        GetUserObjectInformationW(
            HANDLE(desktop.0),
            UOI_IO,
            Some((&mut active as *mut BOOL).cast()),
            size_of::<BOOL>() as u32,
            None,
        )
        .is_ok()
            && !active.as_bool()
    }
}
fn fullscreen() -> bool {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid()
            || IsIconic(h).as_bool()
            || !IsWindowVisible(h).as_bool()
            || h == GetShellWindow()
        {
            return false;
        }
        let mut name = [0u16; 96];
        let _ = GetClassNameW(h, &mut name);
        if matches!(
            string(&name).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "NingMeng123.StarDesk"
        ) {
            return false;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut r = RECT::default();
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).as_bool()
            || GetClientRect(h, &mut r).is_err()
        {
            return false;
        }
        let mut origin = POINT::default();
        if !ClientToScreen(h, &mut origin).as_bool() {
            return false;
        }
        let m = info.rcMonitor;
        origin.x <= m.left + 1
            && origin.y <= m.top + 1
            && origin.x + r.right >= m.right - 1
            && origin.y + r.bottom >= m.bottom - 1
    }
}
#[derive(Default)]
pub struct Sensor {
    pub current: Conditions,
    next: Option<Instant>,
    last: Power,
}
impl Sensor {
    pub fn poll(&mut self, power: Power) -> bool {
        if self.last == power && self.next.is_some_and(|v| Instant::now() < v) {
            return false;
        }
        self.last = power;
        self.next = Some(Instant::now() + Duration::from_millis(600));
        let mut power_status = SYSTEM_POWER_STATUS::default();
        let now = Conditions {
            locked: power.lock && locked(),
            fullscreen: power.fullscreen && fullscreen(),
            battery: power.battery != Battery::Normal
                && unsafe { GetSystemPowerStatus(&mut power_status) }.is_ok()
                && power_status.ACLineStatus == 0,
        };
        if self.current == now {
            return false;
        }
        self.current = now;
        true
    }
}

/// Bucket by source time, not elapsed decoding time. A 29.97 FPS source must
/// not lose every other frame at a 30 FPS limit.
#[derive(Default)]
pub struct Limiter {
    last: Option<(u8, u128)>,
}
impl Limiter {
    pub fn accept(&mut self, time: Duration, rate: u8) -> bool {
        if rate == 0 {
            self.last = None;
            return true;
        }
        // Truncated frame timestamps may miss a boundary by a microsecond.
        // Rounding to the nearest *slot* instead alternates between one and
        // three source frames when taking 30 FPS out of a 60 FPS stream.
        let slot = ((time.as_micros() + 1) * u128::from(rate)) / 1_000_000;
        self.last.replace((rate, slot)) != Some((rate, slot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(id: &str, x: i32, y: i32, primary: bool) -> Display {
        Display {
            id: id.into(),
            label: id.into(),
            primary,
            bounds: RECT {
                left: x,
                top: y,
                right: x + 1920,
                bottom: y + 1080,
            },
        }
    }
    #[test]
    fn span_mirror_and_hot_unplug() {
        let devices = [screen("A", 0, 0, true), screen("B", -1920, -120, false)];
        let mut out = Output::default();
        assert_eq!(out.rects(&devices), vec![devices[0].bounds]);
        out.mode = DisplayMode::Span;
        assert_eq!(
            out.rects(&devices),
            vec![RECT {
                left: -1920,
                top: -120,
                right: 1920,
                bottom: 1080
            }]
        );
        out.mode = DisplayMode::Mirror;
        assert_eq!(out.rects(&devices).len(), 2);
        out.mode = DisplayMode::Separate;
        out.device = Some("B".into());
        assert_eq!(out.rects(&devices), vec![devices[1].bounds]);
        assert!(out.rects(&devices[..1]).is_empty());
        assert!(out.rects(&[screen("B", 0, 0, true)]).is_empty());
    }
    #[test]
    fn policy_roundtrips_and_independent_reasons() {
        for fps in RATES {
            for battery in [Battery::Normal, Battery::Slow, Battery::Pause] {
                let p = Power {
                    lock: true,
                    fullscreen: true,
                    battery,
                    fps,
                    preview_fps: 0,
                };
                assert_eq!(Power::parse(p.command()), p);
                let mut c = Conditions {
                    fullscreen: true,
                    locked: true,
                    battery: true,
                };
                assert_eq!(p.automatic(&c), Some("已锁屏"));
                c.locked = false;
                assert_eq!(p.automatic(&c), Some("全屏应用"));
                c.fullscreen = false;
                assert_eq!(p.automatic(&c).is_some(), battery == Battery::Pause);
                assert_eq!(
                    p.rate(&c, false),
                    if battery == Battery::Slow { 15 } else { fps }
                );
            }
        }
    }
    #[test]
    fn accept_source_rates_below_cap_and_preserve_fractional_rates() {
        for (numerator, denominator) in [(24, 1), (25, 1), (30_000, 1001), (60_000, 1001)] {
            let mut gate = Limiter::default();
            for i in 0..3_600 {
                let time = Duration::from_nanos(i * 1_000_000_000 * denominator / numerator);
                assert!(gate.accept(time, 60));
            }
        }
    }
    #[test]
    fn limit_without_slow_motion() {
        for fps in RATES {
            let mut gate = Limiter::default();
            let accepted: Vec<_> = (0..960)
                .filter(|i| gate.accept(Duration::from_micros(*i * 1_000_000 / 60), fps))
                .collect();
            let step = if fps == 0 { 1 } else { 60 / fps as usize };
            assert_eq!(accepted, (0..960).step_by(step).collect::<Vec<_>>());
        }
    }
}
