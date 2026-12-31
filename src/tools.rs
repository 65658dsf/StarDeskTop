//! Desktop helpers use a shared state for the gallery and desktop. Network
//! and performance counter work never runs on the window message thread.
mod graphics;
mod position;
mod weather;
use crate::{config::Studio, Desk};
use anyhow::{ensure, Result};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Default)]
pub struct Timer {
    deadline: Option<Instant>,
    remaining: Option<Duration>,
    pub finished: bool,
    pub rest: bool,
}
impl Timer {
    pub fn running(&self) -> bool {
        self.deadline.is_some()
    }
    pub fn length(&self, focus: bool, settings: &Studio) -> u16 {
        if !focus {
            settings.countdown.unwrap_or(10)
        } else if self.rest {
            settings.rest.unwrap_or(5)
        } else {
            settings.focus.unwrap_or(25)
        }
    }
    fn left(&self, now: Instant, minutes: u16) -> Duration {
        self.deadline
            .map(|v| v.saturating_duration_since(now))
            .or(self.remaining)
            .unwrap_or_else(|| Duration::from_secs(u64::from(minutes) * 60))
    }
    pub fn text(&self, focus: bool, s: &Studio) -> String {
        let seconds = self
            .left(Instant::now(), self.length(focus, s))
            .as_secs_f64()
            .ceil() as u64;
        if seconds >= 3600 {
            format!(
                "{:02}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            )
        } else {
            format!("{:02}:{:02}", seconds / 60, seconds % 60)
        }
    }
    fn toggle(&mut self, now: Instant, focus: bool, s: &Studio) {
        if self.running() {
            self.remaining = Some(self.left(now, self.length(focus, s)));
            self.deadline = None;
        } else {
            if self.finished {
                self.remaining = None;
            }
            self.deadline = Some(now + self.left(now, self.length(focus, s)));
            self.finished = false;
        }
    }
    fn tick(&mut self, now: Instant, focus: bool) -> Option<&'static str> {
        if self.deadline.is_none_or(|v| now < v) {
            return None;
        }
        self.deadline = None;
        self.finished = true;
        self.remaining = Some(Duration::ZERO);
        if focus {
            self.rest = !self.rest;
            self.remaining = None;
            return Some(if self.rest {
                "专注完成，可以休息一下了"
            } else {
                "休息结束，准备开始下一轮专注"
            });
        }
        Some("倒计时结束")
    }
}
#[derive(Default)]
pub struct Tools {
    pub countdown: Timer,
    pub pomodoro: Timer,
    pub weather: weather::Weather,
    pub position: position::Position,
    pub graphics: graphics::Graphics,
}
impl Tools {
    pub fn reset_timer(&mut self, cmd: &str, _s: &Studio) {
        if cmd == "countdown" {
            self.countdown = Timer::default();
        } else {
            self.pomodoro = Timer::default();
        }
    }
    pub fn timer_action(&mut self, cmd: &str, s: &Studio) {
        let now = Instant::now();
        match cmd {
            "countdown" => self.countdown.toggle(now, false, s),
            "pomodoro" => self.pomodoro.toggle(now, true, s),
            "next" => {
                self.pomodoro = Timer {
                    rest: !self.pomodoro.rest,
                    ..Default::default()
                }
            }
            "reset" => self.countdown = Timer::default(),
            _ => self.pomodoro = Timer::default(),
        }
    }
}
pub fn media_command(command: &str) -> Result<()> {
    let key = match command {
        "prev" => VK_MEDIA_PREV_TRACK,
        "next" => VK_MEDIA_NEXT_TRACK,
        "toggle" => VK_MEDIA_PLAY_PAUSE,
        _ => anyhow::bail!("未知媒体操作"),
    };
    let events = [
        KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
    ]
    .map(|flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
    ensure!(
        cfg!(test) || unsafe { SendInput(&events, size_of::<INPUT>() as i32) } == 2,
        "无法发送系统媒体指令"
    );
    Ok(())
}
impl Desk {
    pub fn update_tools(&mut self) {
        let preview = self.visible
            && (self.panel.page == 1
                || self.panel.studio.tab == 5 && self.panel.page == crate::view::STUDIO);
        let enabled = |key: &str| {
            !self.hidden && self.widgets.contains_key(key) && !self.cfg.collapsed.contains(key)
        };
        let hwnd = self.main.hwnd.0 as usize;
        let tools = &mut self.panel.tools;
        let settings = &self.cfg.studio;
        let active = enabled("weather");
        let dialog = matches!(self.panel.modal, Some(("city", _)));
        let picker = &mut self.panel.studio.city;
        let locate = active && (!settings.manual_weather || (dialog && picker.automatic));
        let changed = tools.position.poll(locate, self.main.hwnd);
        if changed && dialog && picker.automatic && picker.query.is_empty() {
            if let Some(found) = &tools.position.nearby {
                picker.choose(found.index);
            } else if tools.position.error.is_some() {
                *picker =
                    crate::studio::places::CityPicker::open(&settings.city, settings.city_point);
                picker.automatic = true;
            }
            self.panel.group_scroll = 0.;
        }
        let (city, point) = match &tools.position.nearby {
            Some(found) if !settings.manual_weather => (found.name.as_str(), Some(found.point)),
            _ => (settings.city.as_str(), settings.city_point),
        };
        // Wait for the first fix before sending any fallback city to a provider.
        let waiting = active
            && !settings.manual_weather
            && tools.position.nearby.is_none()
            && tools.position.error.is_none();
        if tools.weather.poll(city, point, active && !waiting, hwnd) || changed {
            self.dirty |= preview || dialog;
            if let Some(screen) = self.widgets.get("weather") {
                self.pointer_dirty.insert(screen.hwnd.0 as usize);
            }
        }
        if tools
            .graphics
            .poll(enabled("gpu") || preview, hwnd, &mut self.workers)
        {
            self.dirty |= preview;
            if let Some(screen) = self.widgets.get("gpu") {
                self.pointer_dirty.insert(screen.hwnd.0 as usize);
            }
        }
        let now = Instant::now();
        for text in [
            tools.countdown.tick(now, false),
            tools.pomodoro.tick(now, true),
        ]
        .into_iter()
        .flatten()
        {
            if self.in_tray && !cfg!(test) {
                crate::native::notify(self.main.hwnd, text);
            }
            self.panel.toast = Some((text.to_owned(), now));
            self.widget_dirty = true;
            self.dirty = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pause_and_resume_preserve_fractional_seconds_and_alert_once() {
        let mut t = Timer::default();
        let now = Instant::now();
        let s = Studio {
            countdown: Some(1),
            ..Default::default()
        };
        t.toggle(now, false, &s);
        t.toggle(now + Duration::from_millis(20123), false, &s);
        assert_eq!(t.remaining, Some(Duration::from_millis(39877)));
        t.toggle(now + Duration::from_secs(80), false, &s);
        assert!(t.tick(now + Duration::from_secs(119), false).is_none());
        assert!(t.tick(now + Duration::from_secs(120), false).is_some());
        assert!(t.tick(now + Duration::from_secs(121), false).is_none());
        assert!(t.finished && !t.running());
    }
    #[test]
    fn two_pomodoro_phases_have_independent_lengths() {
        let mut t = Timer::default();
        let now = Instant::now();
        let s = Studio::default();
        t.toggle(now, true, &s);
        assert!(t.tick(now + Duration::from_secs(1500), true).is_some());
        assert!(t.rest && !t.running());
        t.toggle(now, true, &s);
        assert!(t.tick(now + Duration::from_secs(299), true).is_none());
        assert!(t.tick(now + Duration::from_secs(300), true).is_some());
        assert!(!t.rest);
    }
}
