//! Scheduling only runs with the manager. Never start a third-party engine
//! or launch an application from an automatic rule.
use super::*;
use crate::wallpaper::Wall;
use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant},
};
use windows::Win32::System::{Diagnostics::ToolHelp::*, SystemInformation::GetLocalTime};

#[derive(Default)]
pub struct Scheduler {
    pub last: Option<Instant>,
    pub day_target: Option<String>,
    last_rule: Option<String>,
    previous: Option<(Option<String>, crate::config::Desktop, bool)>,
    processes: BTreeSet<String>,
    scanned: Option<Instant>,
}
impl Scheduler {
    pub fn reset(&mut self) {
        self.last = Some(Instant::now());
        self.day_target = None;
    }
    pub fn rules_changed(&mut self) {
        self.scanned = None;
        self.last_rule = None;
        self.previous = None;
    }
}

fn running_apps() -> BTreeSet<String> {
    let mut running = BTreeSet::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return running;
        };
        let mut item = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut rc = Process32FirstW(snapshot, &mut item);
        while rc.is_ok() {
            let n = item
                .szExeFile
                .iter()
                .position(|b| *b == 0)
                .unwrap_or(item.szExeFile.len());
            running.insert(String::from_utf16_lossy(&item.szExeFile[..n]).to_lowercase());
            rc = Process32NextW(snapshot, &mut item);
        }
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
    }
    running
}
fn sequence<'a>(cfg: &Config, walls: &'a [Wall]) -> Vec<&'a Wall> {
    let available: HashMap<_, _> = walls
        .iter()
        .filter(|w| w.local())
        .map(|w| (&w.id, w))
        .collect();
    let filter = |ids: &[String]| {
        ids.iter()
            .filter_map(|id| available.get(id).copied())
            .collect::<Vec<_>>()
    };
    if !cfg.studio.playlist.items.is_empty() {
        return filter(&cfg.studio.playlist.items);
    }
    let fav = filter(&cfg.favorites);
    if fav.is_empty() {
        walls.iter().filter(|w| w.local()).collect()
    } else {
        fav
    }
}
fn next_index(n: usize, current: Option<usize>, action: &str, seed: usize) -> usize {
    match action {
        "prev" => current.unwrap_or(0).checked_sub(1).unwrap_or(n - 1),
        "random" if n > 1 => match current {
            Some(i) => (i + 1 + seed % (n - 1)) % n,
            None => seed % n,
        },
        _ => current.map_or(0, |i| (i + 1) % n),
    }
}
impl Desk {
    pub fn can_switch(&self) -> bool {
        self.editor.is_none()
            && self.group_editor.is_none()
            && self.pressed.is_none()
            && self.importing.is_none()
            && self.shell_menu.is_none()
            && self.cursor.is_none()
            && self.panel.icon_press.is_none()
            && self.panel.drag.is_none()
            && self.panel.modal.is_none()
            && self.starting.is_none()
            && !self.player.as_ref().is_some_and(|p| p.pending_keep())
            && !self.updates.installing()
    }
    pub fn step_wall(&mut self, action: &str) -> Result<()> {
        let list = sequence(&self.cfg, &self.walls);
        ensure!(!list.is_empty(), "请先添加可用的本地壁纸");
        let current = list
            .iter()
            .position(|w| Some(&w.id) == self.cfg.current.as_ref());
        let seed = if action == "random" {
            windows::core::GUID::new()?.to_u128() as usize
        } else {
            0
        };
        let target = list[next_index(list.len(), current, action, seed)]
            .id
            .clone();
        if self.cfg.current.as_ref() != Some(&target) || self.player.is_none() {
            self.apply(&target)?;
        }
        self.scheduler.last = Some(Instant::now());
        Ok(())
    }
    pub fn run_schedule(&mut self) -> Result<()> {
        if !self.can_switch() || self.catalog.busy || self.panel.studio.editing {
            return Ok(());
        }
        let clock = unsafe { GetLocalTime() };
        let minute = clock.wHour * 60 + clock.wMinute;
        if self.cfg.studio.automation {
            let s = &mut self.scheduler;
            if self
                .cfg
                .studio
                .profiles
                .iter()
                .any(|p| !p.rule.process.is_empty())
                && s.scanned
                    .is_none_or(|at| at.elapsed() >= Duration::from_secs(4))
            {
                s.processes = running_apps();
                s.scanned = Some(Instant::now());
            }
            let pick = self.cfg.studio.automatic_profile(minute, &s.processes);
            let rule = pick.map(|i| self.cfg.studio.profiles[i].name.clone());
            if s.last_rule != rule {
                if let Some(index) = pick {
                    if s.last_rule.is_none() {
                        s.previous = Some((
                            self.cfg.studio.active.clone(),
                            self.cfg.snapshot(),
                            self.paused,
                        ));
                    }
                    s.last_rule = rule;
                    if self.cfg.studio.active.as_ref()
                        != Some(&self.cfg.studio.profiles[index].name)
                    {
                        self.switch_profile(index)?;
                    }
                } else {
                    let selected_by_rule = self.cfg.studio.active == s.last_rule.take();
                    if let Some((name, desktop, paused)) =
                        s.previous.take().filter(|_| selected_by_rule)
                    {
                        // Restore the exact desktop that was open when the
                        // program started, even if it had no named profile.
                        let mut next = self.cfg.clone();
                        next.restore_snapshot(desktop, name);
                        self.apply_desktop(next)?;
                        if self.player.is_some() {
                            self.set_paused(paused);
                        }
                        self.toast("已恢复程序启动前的桌面", false);
                    }
                }
            }
        }
        if self.paused
            || self
                .cfg
                .studio
                .power
                .automatic(&self.outputs.sensor.current)
                .is_some()
        {
            return Ok(());
        }
        let list = &self.cfg.studio.playlist;
        match list.mode {
            Rotation::Off => {}
            Rotation::DayNight => {
                let id = list.scheduled(minute).map(str::to_owned);
                if self.scheduler.day_target != id {
                    self.scheduler.day_target = id.clone();
                    if let Some(id) = id {
                        if self.cfg.current.as_ref() != Some(&id) || self.player.is_none() {
                            ensure!(
                                self.walls.iter().any(|w| w.id == id && w.local()),
                                "昼夜壁纸不可用，请重新选择"
                            );
                            self.apply(&id)?;
                        }
                    }
                }
            }
            Rotation::Sequence | Rotation::Random => {
                if self
                    .scheduler
                    .last
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    >= Duration::from_secs(u64::from(list.minutes) * 60)
                {
                    self.scheduler.last = Some(Instant::now());
                    self.step_wall(if list.mode == Rotation::Random {
                        "random"
                    } else {
                        "next"
                    })?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn random_does_not_repeat_and_prev_wraps() {
        for n in 2..40 {
            for i in 0..n {
                for r in 0..100 {
                    let j = next_index(n, Some(i), "random", r);
                    assert!(j < n && i != j);
                }
            }
        }
        assert_eq!(next_index(4, Some(0), "prev", 0), 3);
        assert_eq!(next_index(4, Some(3), "next", 0), 0);
        assert_eq!(next_index(1, Some(0), "random", 0), 0);
    }
    #[test]
    fn ordered_list_never_opens_external_content() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let mut walls = crate::wallpaper::Engine::default().catalogue(&root, &[]);
        walls[0].kind = "web";
        let mut c = Config::default();
        c.studio.playlist.items = vec![
            "city".into(),
            "ningning-bridal".into(),
            "moon".into(),
            "missing".into(),
        ];
        assert_eq!(
            sequence(&c, &walls)
                .iter()
                .map(|w| w.id.as_str())
                .collect::<Vec<_>>(),
            ["city", "moon"]
        );
    }
}
