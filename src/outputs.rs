//! Separate wallpapers use their own cache and handoff marker. Mirroring and
//! spanning use the primary process with a single decoder and audio track.
use crate::{
    config::DisplayMode,
    display::{self, Output},
    media::Background,
    player::Player,
    wallpaper::Wall,
    Desk,
};
use anyhow::{ensure, Context, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

fn directory(data: &Path, id: &str) -> PathBuf {
    let mut hash = DefaultHasher::new();
    id.hash(&mut hash);
    data.join("displays")
        .join(format!("{:016x}", hash.finish()))
}
pub(super) struct PreparedOutputs {
    active: BTreeSet<String>,
    replacements: BTreeMap<String, Secondary>,
}
pub struct Secondary {
    pub player: Player,
    wall: Wall,
    feed: Option<Background>,
    data: PathBuf,
    output: Output,
}
impl Secondary {
    fn start(
        gpu: &crate::Gpu,
        wall: Wall,
        data: PathBuf,
        output: Output,
        direct: bool,
        paused: bool,
    ) -> Result<Self> {
        let mut player = Player::start(&data, &wall, true, direct, &output)?;
        if player.paused != paused {
            player.command(if paused { b'p' } else { b'r' });
        }
        let feed = if player.preparing() {
            let mut feed = Background::open(gpu, Some(&wall))?;
            feed.prepare_cache()?;
            player.frame(gpu, &feed)?;
            player.preparing().then_some(feed)
        } else {
            None
        };
        Ok(Self {
            player,
            wall,
            feed,
            data,
            output,
        })
    }
    fn update(&mut self, gpu: &crate::Gpu) -> Result<()> {
        self.player.check()?;
        if let Some(bg) = &mut self.feed {
            if bg.update(gpu)? || bg.ended {
                self.player.frame(gpu, bg)?;
            }
            if !self.player.preparing() {
                self.feed = None;
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Outputs {
    pub devices: Vec<display::Display>,
    pub extra: BTreeMap<String, Secondary>,
    pub sensor: display::Sensor,
}
impl Outputs {
    pub fn command(&mut self, cmd: u8) {
        for screen in self.extra.values_mut() {
            if (0x80..=0xbf).contains(&cmd) {
                screen.output.power = crate::config::Power::parse(cmd);
            }
            screen.player.command(cmd);
        }
    }
    pub fn feeds(&self) -> impl Iterator<Item = &Background> {
        self.extra.values().filter_map(|s| s.feed.as_ref())
    }
    pub fn refreshing(&self) -> bool {
        self.feeds().next().is_some()
    }
    pub fn clear(&mut self) {
        for s in self.extra.values_mut() {
            s.player.request_stop();
        }
        self.extra.clear();
    }
    pub fn prepare(&mut self, paused: bool) -> Result<()> {
        for s in self.extra.values_mut() {
            s.player.prepare_keep(paused)?;
        }
        Ok(())
    }
    pub fn ready(&mut self) -> Result<bool> {
        for s in self.extra.values_mut() {
            if !s.player.keep_ready()? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub fn commit(&mut self, primary: &mut Player) -> Result<()> {
        let mut committed = vec![];
        let result = (|| {
            for s in self.extra.values_mut() {
                s.player.commit_keep()?;
                committed.push(s.data.clone());
            }
            primary.commit_keep()
        })();
        if result.is_err() {
            for data in committed {
                let _ = Player::release_orphan(&data);
            }
            self.extra.retain(|_, s| s.player.pending_keep());
        }
        result
    }
    pub fn cancel(&mut self) {
        for s in self.extra.values_mut() {
            s.player.cancel_keep();
        }
    }
}
impl Desk {
    pub fn screen_change(&mut self) -> Result<()> {
        let devices = display::displays();
        let previous = self.outputs.devices.first().map(|d| d.id.clone());
        let primary = devices.first().map(|d| d.id.clone());
        self.outputs.devices = devices;
        if previous != primary
            && self.cfg.studio.screens.mode == DisplayMode::Separate
            && self.player.is_some()
        {
            if let Some(id) = primary
                .and_then(|key| self.cfg.studio.screens.assignments.get(&key))
                .cloned()
            {
                if self.cfg.current.as_ref() != Some(&id) && self.walls.iter().any(|w| w.id == id) {
                    let paused = self.paused;
                    self.apply(&id)?;
                    if paused {
                        self.set_paused(true);
                    }
                }
            }
        }
        self.sync_outputs()
    }
    pub fn sync_outputs(&mut self) -> Result<()> {
        if self.player.as_ref().is_some_and(Player::pending_keep) {
            return Ok(());
        }
        let next = self.prepare_outputs(self.player.is_some())?;
        self.install_outputs(next);
        Ok(())
    }
    pub(super) fn prepare_outputs(&self, has_primary: bool) -> Result<PreparedOutputs> {
        let mut desired = BTreeMap::new();
        if self.cfg.studio.screens.mode == DisplayMode::Separate && has_primary {
            for d in self.outputs.devices.iter().filter(|s| !s.primary) {
                if let Some(id) = self.cfg.studio.screens.assignments.get(&d.id) {
                    if let Some(wall) = self.walls.iter().find(|w| w.id == *id && w.local()) {
                        desired.insert(d.id.clone(), wall.clone());
                    }
                }
            }
        }
        // Prepare every replacement before retiring the old surfaces. A
        // missing or damaged file must not blank a working secondary output.
        let mut replacements = BTreeMap::new();
        for (id, wall) in &desired {
            let output = Output {
                device: Some(id.clone()),
                ..self.output()
            };
            if self
                .outputs
                .extra
                .get(id)
                .is_some_and(|s| s.wall.id == wall.id && s.player.matches(wall, &output))
            {
                continue;
            }
            ensure!(wall.file.is_file(), "副屏壁纸已移动或删除");
            let data = directory(&self.data, id);
            let direct = wall.kind == "video";
            if direct {
                // Validate the new source before a direct player replaces the old one.
                Background::open(&self.gpu, Some(wall))?;
            }
            let screen =
                Secondary::start(&self.gpu, wall.clone(), data, output, direct, self.paused)?;
            replacements.insert(id.clone(), screen);
        }
        Ok(PreparedOutputs {
            active: desired.into_keys().collect(),
            replacements,
        })
    }
    pub(super) fn install_outputs(&mut self, mut next: PreparedOutputs) {
        self.outputs.extra.retain(|id, _| next.active.contains(id));
        self.outputs.extra.append(&mut next.replacements);
        let power = self.cfg.studio.power;
        for old in self.outputs.extra.values_mut() {
            if old.output.power != power {
                old.player.command(power.command());
                old.output.power = power;
            }
        }
    }
    /// If a retained monitor was removed while the manager was closed, close
    /// that engine too. Only markers from our own dedicated slots are read.
    pub fn release_disconnected(&self) {
        let active: BTreeSet<_> = self.outputs.extra.values().map(|s| &s.data).collect();
        for e in std::fs::read_dir(self.data.join("displays"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if e.file_type().is_ok_and(|t| t.is_dir())
                && e.file_name()
                    .to_str()
                    .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                && !active.contains(&e.path())
            {
                let _ = Player::release_orphan(&e.path());
            }
        }
    }
    pub fn update_outputs(&mut self) {
        let mut failed = vec![];
        for (id, extra) in &mut self.outputs.extra {
            if let Err(e) = extra.update(&self.gpu) {
                failed.push((id.clone(), e));
            }
        }
        for (id, mut error) in failed {
            let Some(extra) = self.outputs.extra.remove(&id) else {
                continue;
            };
            if extra.player.direct && !extra.player.pending_keep() {
                drop(extra.player);
                let mut output = extra.output;
                output.power = self.cfg.studio.power;
                match Secondary::start(
                    &self.gpu,
                    extra.wall,
                    extra.data,
                    output,
                    false,
                    self.paused,
                ) {
                    Ok(screen) => {
                        self.outputs.extra.insert(id, screen);
                        continue;
                    }
                    Err(e) => error = e,
                }
            }
            self.toast(&format!("副屏播放失败 · {error}"), true);
        }
        if self.outputs.sensor.poll(self.cfg.studio.power) {
            self.dirty = true;
        }
    }
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        let cmd = if paused { b'p' } else { b'r' };
        if let Some(p) = &mut self.player {
            p.command(cmd);
        }
        self.outputs.command(cmd);
        self.dirty = true;
    }
    pub fn set_display_mode(&mut self, mode: DisplayMode) -> Result<()> {
        if self.cfg.studio.screens.mode == mode {
            return Ok(());
        }
        let previous = self.cfg.studio.screens.clone();
        if let Some(p) = &mut self.player {
            p.set_mode(mode)?;
        }
        self.cfg.studio.screens.mode = mode;
        if mode == DisplayMode::Separate {
            if let Some((screen, wall)) =
                self.outputs.devices.first().zip(self.cfg.current.as_ref())
            {
                self.cfg
                    .studio
                    .screens
                    .assignments
                    .insert(screen.id.clone(), wall.clone());
            }
        }
        if let Err(err) = self.sync_outputs().and_then(|_| self.save()) {
            self.cfg.studio.screens = previous;
            if let Some(p) = &mut self.player {
                let _ = p.set_mode(self.cfg.studio.screens.mode);
            }
            let _ = self.sync_outputs();
            return Err(err);
        }
        self.dirty = true;
        Ok(())
    }
    pub fn assign_screen(&mut self, device: &str, id: &str) -> Result<()> {
        let screen = self
            .outputs
            .devices
            .iter()
            .find(|d| d.id == device)
            .context("显示器已断开")?;
        let primary = screen.primary;
        ensure!(
            id.is_empty()
                || self
                    .walls
                    .iter()
                    .any(|w| w.id == id && w.local() && w.file.is_file()),
            "请选择本地视频、动图或图片"
        );
        if primary {
            ensure!(!id.is_empty(), "请用恢复原桌面停止所有屏幕");
            self.apply(id)?;
        } else {
            ensure!(self.player.is_some(), "请先为主屏应用一张本地壁纸");
            let previous = self.cfg.studio.screens.clone();
            if id.is_empty() {
                self.cfg.studio.screens.assignments.remove(device);
            } else {
                self.cfg
                    .studio
                    .screens
                    .assignments
                    .insert(device.into(), id.into());
            }
            if let Err(err) = self.sync_outputs().and_then(|_| self.save()) {
                self.cfg.studio.screens = previous;
                let _ = self.sync_outputs();
                return Err(err);
            }
        }
        Ok(())
    }
}
