//! Videos play from the source in the standalone process. The manager only
//! prepares a replayable stream for images and compatibility playback.
//! Never queue more than one pending frame or cache more than one wallpaper.
mod session;
use crate::{
    gpu::{Gpu, Pixels},
    media::Background,
    wallpaper::Wall,
};
use anyhow::{ensure, Context, Result};
use session::{Handoff, Session};
use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, SyncSender, TrySendError},
};
use windows::Win32::{
    Graphics::Imaging::*,
    System::{Com::*, Threading::CREATE_NO_WINDOW},
    UI::Shell::SHCreateMemStream,
};
const MAX_CACHE: u64 = 512 * 1024 * 1024;

fn jpeg(wic: &IWICImagingFactory, p: &Pixels) -> Result<Vec<u8>> {
    unsafe {
        let stream = SHCreateMemStream(None).context("无法初始化本地缓存")?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.unwrap();
        frame.Initialize(options.as_ref())?;
        frame.SetSize(p.w, p.h)?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut fmt)?;
        let source =
            wic.CreateBitmapFromMemory(p.w, p.h, &GUID_WICPixelFormat32bppBGR, p.w * 4, &p.bytes)?;
        let rgb = WICConvertBitmapSource(&fmt, &source)?;
        frame.WriteSource(&rgb, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut len = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut len))?;
        ensure!(len > 0 && len <= 8 * 1024 * 1024, "壁纸单帧过大");
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut data = vec![0; len as usize];
        let mut n = 0;
        stream
            .Read(data.as_mut_ptr().cast(), len as u32, Some(&mut n))
            .ok()?;
        ensure!(n as u64 == len);
        Ok(data)
    }
}
enum Packet {
    Frame(u32, Pixels),
    End(u32),
}
fn encode(rx: mpsc::Receiver<Packet>, path: &Path) -> Result<()> {
    let wic: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let temp = path.with_extension("part");
    let mut file = File::create(&temp)?;
    file.write_all(b"STARDW02")?;
    let mut total = 8u64;
    while let Ok(packet) = rx.recv() {
        let (time, data) = match packet {
            Packet::Frame(ms, p) => (ms, jpeg(&wic, &p)?),
            Packet::End(ms) => (ms, vec![]),
        };
        total += 8 + data.len() as u64;
        ensure!(
            total <= MAX_CACHE,
            "播放缓存超过 512 MiB，请使用短一些的视频"
        );
        file.write_all(&time.to_le_bytes())?;
        file.write_all(&(data.len() as u32).to_le_bytes())?;
        file.write_all(&data)?;
        if data.is_empty() {
            file.flush()?;
            drop(file);
            fs::rename(temp, path)?;
            return Ok(());
        }
    }
    Ok(())
}
pub struct Player {
    session: Session,
    fingerprint: u64,
    handoff: Option<Handoff>,
    detached: bool,
    stopping: bool,
    prune: bool,
    pub paused: bool,
    channel: Option<SyncSender<Packet>>,
    status: mpsc::Receiver<Result<()>>,
    path: PathBuf,
    last: Option<u32>,
    worker: Option<std::thread::JoinHandle<()>>,
    pub direct: bool,
}
fn engine_command(path: &Path, wall: &Wall, muted: bool, direct: bool) -> Result<Command> {
    let exe = std::env::current_exe()?;
    let mut binary = exe.with_file_name("StarDeskEngine.exe");
    if cfg!(test) && !binary.is_file() {
        // Cargo test executables may be nested under deps/ or build/.
        if let Some(engine) = exe
            .ancestors()
            .skip(2)
            .take_while(|dir| !dir.ends_with("target"))
            .filter(|dir| dir.ends_with("debug") || dir.ends_with("release"))
            .map(|dir| dir.join("StarDeskEngine.exe"))
            .find(|path| path.is_file())
        {
            binary = engine;
        }
    }
    ensure!(
        binary.is_file(),
        "请把 StarDeskEngine.exe 与 StarDesk.exe 放在一起"
    );
    let mut cmd = Command::new(&binary);
    cmd.arg(if direct { Path::new("--direct") } else { path })
        .arg(if muted { "silent" } else { "sound" });
    if wall.kind == "video" {
        cmd.arg(&wall.file);
    }
    Ok(cmd)
}
fn display_command(mode: crate::config::DisplayMode) -> u8 {
    b'0' + crate::display::MODES
        .iter()
        .position(|m| *m == mode)
        .unwrap() as u8
}
impl Player {
    fn fingerprint(wall: &Wall, output: &crate::display::Output) -> Result<u64> {
        let mut hash = DefaultHasher::new();
        let stat = wall.file.metadata()?;
        (
            // Output geometry is mutable. Keep the same cache across display
            // changes, but never reuse tickets from the single-output engine.
            4u8,
            &output.device,
            &wall.file,
            stat.len(),
            stat.modified().ok(),
        )
            .hash(&mut hash);
        Ok(hash.finish())
    }
    pub fn matches(&self, wall: &Wall, output: &crate::display::Output) -> bool {
        Self::fingerprint(wall, output).is_ok_and(|k| k == self.fingerprint)
    }
    pub fn set_mode(&mut self, mode: crate::config::DisplayMode) -> Result<()> {
        self.session.send(&[display_command(mode)])
    }
    pub fn start(
        data: &Path,
        wall: &Wall,
        muted: bool,
        direct: bool,
        output: &crate::display::Output,
    ) -> Result<Self> {
        let dir = data.join("playback");
        fs::create_dir_all(&dir)?;
        let fingerprint = Self::fingerprint(wall, output)?;
        let path = dir.join(format!("wall-{fingerprint:016x}.sdw"));
        if let Some((mut session, ticket)) = Session::resume(&dir)? {
            if ticket.fingerprint == fingerprint {
                session.send(if muted { b"m" } else { b"s" })?;
                session.send(&[output.power.command(), display_command(output.mode)])?;
                return Ok(Self {
                    session,
                    fingerprint,
                    handoff: None,
                    detached: false,
                    stopping: false,
                    prune: true,
                    direct: ticket.direct,
                    paused: ticket.paused,
                    channel: None,
                    worker: None,
                    path,
                    last: None,
                    status: mpsc::channel().1,
                });
            }
            // The configured source was replaced while the manager was closed.
            Self::end_retained(session)?;
        }
        // A failed prior encoder may have left a truncated stream. Never let
        // a new reader open it before the new worker has created its file.
        if !direct && !path.is_file() {
            let partial = path.with_extension("part");
            if partial.try_exists()? {
                fs::remove_file(partial)?;
            }
        }
        #[cfg(test)]
        let mut cmd = if crate::native::TEST_PARENT.get().is_some() {
            crate::desktop_test::engine_command(&dir, &path, wall, direct)?
        } else {
            engine_command(&path, wall, muted, direct)?
        };
        #[cfg(not(test))]
        let mut cmd = engine_command(&path, wall, muted, direct)?;
        cmd.env("STARDESK_OUTPUT", serde_json::to_string(output)?)
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped());
        let child = cmd.spawn().context("无法启动独立壁纸引擎")?;
        let (tx, status) = mpsc::channel();
        let mut worker = None;
        let channel = if direct || path.is_file() {
            None
        } else {
            let dest = path.clone();
            let (sender, rx) = mpsc::sync_channel(1);
            worker = Some(std::thread::spawn(move || {
                let result = (|| -> Result<()> {
                    unsafe {
                        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                    }
                    let r = encode(rx, &dest);
                    unsafe {
                        CoUninitialize();
                    }
                    r
                })();
                let _ = tx.send(result);
            }));
            Some(sender)
        };
        Ok(Self {
            direct,
            channel,
            session: Session::Child(child),
            fingerprint,
            handoff: None,
            detached: false,
            stopping: false,
            prune: true,
            paused: false,
            status,
            path,
            last: None,
            worker,
        })
    }
    fn end_retained(mut session: Session) -> Result<()> {
        session.send(b"q")?;
        session.wait_for_stop();
        ensure!(!session.running(), "之前的壁纸引擎正在退出");
        Ok(())
    }
    pub fn release_orphan(data: &Path) -> Result<()> {
        if let Some((session, _)) = Session::resume(&data.join("playback"))? {
            Self::end_retained(session)?;
        }
        Ok(())
    }
    pub fn preparing(&self) -> bool {
        self.channel.is_some()
    }
    #[cfg(test)]
    pub fn id(&self) -> u32 {
        self.session.id()
    }
    pub fn command(&mut self, cmd: u8) {
        let _ = self.session.send(&[cmd]);
    }
    pub fn request_stop(&mut self) {
        if !self.detached && !self.stopping {
            self.stopping = true;
            self.command(b'q');
            self.channel = None;
        }
    }
    fn prune_cache(&self) {
        let Some(dir) = self.path.parent() else {
            return;
        };
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let file = entry.path();
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if (self.direct || file.with_extension("sdw") != self.path)
                && name.starts_with("wall-")
                && name
                    .get(5..21)
                    .is_some_and(|k| k.bytes().all(|b| b.is_ascii_hexdigit()))
                && matches!(name.get(21..), Some(".part" | ".sdw"))
                && entry.file_type().is_ok_and(|ty| ty.is_file())
            {
                let _ = fs::remove_file(file);
            }
        }
    }
    pub fn check(&mut self) -> Result<()> {
        if let Ok(result) = self.status.try_recv() {
            result?;
        }
        ensure!(self.session.running(), "壁纸引擎意外退出");
        // A newly spawned candidate may still be rejected by the caller
        // (e.g. WIC cannot decode it). Only the installed player can retire
        // old cache files, otherwise rollback loses the previous stream.
        if std::mem::take(&mut self.prune) {
            self.prune_cache();
        }
        Ok(())
    }
    pub fn prepare_keep(&mut self, paused: bool) -> Result<()> {
        self.check()?;
        self.handoff = Some(
            self.session
                .prepare(self.fingerprint, self.direct, paused)?,
        );
        Ok(())
    }
    pub fn cancel_keep(&mut self) {
        if self.handoff.take().is_some() {
            self.command(b'c');
        }
    }
    pub fn pending_keep(&self) -> bool {
        self.handoff.is_some()
    }
    pub fn keep_ready(&mut self) -> Result<bool> {
        let Some(handoff) = &self.handoff else {
            return Ok(false);
        };
        // A partially written stream cannot loop without the manager. Keep
        // pumping frames until the encoder has flushed and renamed its file.
        if !handoff.ready()?
            || self.preparing()
            || self.worker.as_ref().is_some_and(|w| !w.is_finished())
        {
            return Ok(false);
        }
        self.check()?;
        ensure!(self.direct || self.path.is_file(), "播放缓存不可用");
        Ok(true)
    }
    pub fn commit_keep(&mut self) -> Result<()> {
        let handoff = self.handoff.as_ref().context("壁纸引擎连接已失效")?;
        self.session.commit(handoff, self.path.parent().unwrap())?;
        self.detached = true;
        self.handoff = None;
        Ok(())
    }
    pub fn frame(&mut self, g: &Gpu, bg: &Background) -> Result<()> {
        let Some(tx) = &self.channel else {
            return Ok(());
        };
        if bg.ended || (bg.still() && self.last.is_some()) {
            let end = if bg.still() {
                0
            } else {
                bg.loop_end
                    .unwrap_or_else(|| self.last.unwrap_or(0).saturating_add(33))
            };
            tx.send(Packet::End(end))?;
            self.channel = None;
            return Ok(());
        }
        if bg.frames == 0 && !bg.still() {
            return Ok(());
        }
        let time = bg.position;
        if self
            .last
            .is_some_and(|t| time.saturating_sub(t) < bg.frame_interval_ms())
        {
            return Ok(());
        }
        let img = g.readback(&bg.tex.tex, 0)?;
        match tx.try_send(Packet::Frame(time, img)) {
            Ok(()) => self.last = Some(time),
            Err(TrySendError::Full(_)) => return Ok(()),
            Err(TrySendError::Disconnected(_)) => return self.check(),
        }
        if bg.still() {
            tx.send(Packet::End(0))?;
            self.channel = None;
        }
        Ok(())
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.request_stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if !self.detached {
            self.session.wait_for_stop();
        }
        let _ = fs::remove_file(self.path.with_extension("part"));
    }
}
