//! One-shot Windows location requests. Keep only a catalog entry in memory.
use super::*;
use crate::studio::places::{display_name, nearest, PLACES};
use windows::{
    core::HSTRING,
    Devices::Geolocation::{GeolocationAccessStatus, Geolocator, Geoposition},
    Security::Authorization::AppCapabilityAccess::{AppCapability, AppCapabilityAccessStatus},
    Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow},
};
use windows_future::{AsyncStatus, IAsyncOperation};

const DENIED: &str = "请在 Windows 设置中允许桌面应用访问位置";
const UNAVAILABLE: &str = "暂时无法定位，可重试或手动选城市";
const FOREGROUND: &str = "请打开 StarDesk 窗口以允许定位";

enum Pending {
    Access(IAsyncOperation<GeolocationAccessStatus>),
    Position(IAsyncOperation<Geoposition>),
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = match self {
            Self::Access(request) => request.Cancel(),
            Self::Position(request) => request.Cancel(),
        };
    }
}

pub struct Nearby {
    pub index: usize,
    pub name: String,
    pub point: [i32; 2],
}

#[derive(Default)]
pub struct Position {
    pub nearby: Option<Nearby>,
    pub error: Option<&'static str>,
    pending: Option<Pending>,
    next: Option<Instant>,
    authorized: bool,
    #[cfg(test)]
    pub test_fix: Option<Option<(f64, f64)>>,
}

impl Position {
    pub fn denied(&self) -> bool {
        self.error == Some(DENIED)
    }

    pub fn refresh(&mut self) {
        self.next = None;
    }

    pub fn poll(&mut self, enabled: bool, window: HWND) -> bool {
        if !enabled {
            let changed = self.nearby.is_some() || self.error.is_some() || self.pending.is_some();
            *self = Self::default();
            return changed;
        }
        #[cfg(test)]
        if self.test_fix.is_none() {
            return false;
        }
        if self.next.is_some_and(|due| Instant::now() < due) {
            return false;
        }
        let foreground = unsafe { GetForegroundWindow() } == window;
        if !foreground && self.error == Some(FOREGROUND) {
            return false;
        }
        let was_pending = self.pending.is_some();
        match self.advance(foreground) {
            Ok(Some(index)) => {
                self.nearby = Some(Nearby {
                    index,
                    name: display_name(index),
                    point: PLACES[index].point.unwrap(),
                });
                self.error = None;
                self.pending = None;
                self.next = Some(Instant::now() + Duration::from_secs(1800));
            }
            Ok(None) => {
                self.error = None;
                self.next = Some(Instant::now() + Duration::from_millis(200));
                return !was_pending;
            }
            Err(message) => {
                self.pending = None;
                self.error = Some(message);
                if self.denied() {
                    self.nearby = None;
                }
                self.authorized = false;
                self.next =
                    (message != FOREGROUND).then(|| Instant::now() + Duration::from_secs(300));
            }
        }
        true
    }

    // Called from the UI thread. Never block the message pump for consent or GPS.
    fn advance(&mut self, foreground: bool) -> std::result::Result<Option<usize>, &'static str> {
        #[cfg(test)]
        if let Some(fix) = self.test_fix.take() {
            let (lat, lon) = fix.ok_or(DENIED)?;
            return nearest(lat, lon).map(Some).ok_or(UNAVAILABLE);
        }
        match &self.pending {
            Some(Pending::Access(op)) => {
                if op.Status().map_err(|_| DENIED)? == AsyncStatus::Started {
                    return Ok(None);
                }
                if op.GetResults().map_err(|_| DENIED)? != GeolocationAccessStatus::Allowed {
                    return Err(DENIED);
                }
                self.authorized = true;
            }
            Some(Pending::Position(op)) => {
                if op.Status().map_err(|_| UNAVAILABLE)? == AsyncStatus::Started {
                    return Ok(None);
                }
                let coord = op.GetResults().and_then(|p| p.Coordinate()).map_err(|e| {
                    if e.code() == windows::Win32::Foundation::E_ACCESSDENIED {
                        DENIED
                    } else {
                        UNAVAILABLE
                    }
                })?;
                if !matches!(coord.Accuracy(), Ok(m) if (0.0..=50_000.0).contains(&m)) {
                    return Err(UNAVAILABLE);
                }
                let p = coord
                    .Point()
                    .and_then(|point| point.Position())
                    .map_err(|_| UNAVAILABLE)?;
                return nearest(p.Latitude, p.Longitude)
                    .map(Some)
                    .ok_or(UNAVAILABLE);
            }
            None if !self.authorized => {
                if foreground {
                    self.pending = Some(Pending::Access(
                        Geolocator::RequestAccessAsync().map_err(|_| DENIED)?,
                    ));
                    return Ok(None);
                }
                // At login the manager can start in the tray. Use an existing grant
                // only. Windows requires a foreground window for the permission UI.
                self.authorized = AppCapability::Create(&HSTRING::from("location"))
                    .and_then(|cap| cap.CheckAccess())
                    .is_ok_and(|s| s == AppCapabilityAccessStatus::Allowed);
                if !self.authorized {
                    return Err(FOREGROUND);
                }
            }
            None => {}
        }
        let request = Geolocator::new()
            .and_then(|geo| {
                geo.GetGeopositionAsyncWithAgeAndTimeout(
                    Duration::from_secs(300).into(),
                    Duration::from_secs(15).into(),
                )
            })
            .map_err(|_| UNAVAILABLE)?;
        self.pending = Some(Pending::Position(request));
        Ok(None)
    }
}
