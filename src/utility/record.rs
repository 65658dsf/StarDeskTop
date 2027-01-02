mod encode;
use super::*;
use crate::config::{Quality, Utilities};
use std::{
    fs,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    System::{Com::*, SystemInformation::GetLocalTime},
    UI::Shell::FOLDERID_Videos,
};

pub const LEVELS: [(Quality, &str); 4] = [
    (Quality::Smooth, "流畅"),
    (Quality::Standard, "标清"),
    (Quality::High, "高清"),
    (Quality::Ultra, "超清"),
];
#[derive(Clone, Copy, Debug)]
pub struct Profile {
    w: u32,
    h: u32,
    fps: u32,
    bitrate: u32,
}
impl Profile {
    pub fn new(size: (u32, u32), q: Quality, gif: bool) -> Self {
        use Quality::*;
        let (long, short, fps, bitrate) = match (gif, q) {
            (true, Smooth) => (480, 270, 10, 0),
            (true, Standard) => (720, 406, 12, 0),
            (true, High) => (960, 540, 15, 0),
            (true, Ultra) => (1280, 720, 20, 0),
            (false, Smooth) => (854, 480, 24, 1_800_000),
            (false, Standard) => (1280, 720, 25, 3_500_000),
            (false, High) => (1920, 1080, 30, 7_500_000),
            (false, Ultra) => (3840, 2160, 30, 22_000_000),
        };
        let (w, h) = size;
        let scale = (long as f64 / w.max(h) as f64)
            .min(short as f64 / w.min(h) as f64)
            .min(1.);
        let fit = |n: u32| {
            let scaled = n as f64 * scale;
            if gif {
                scaled.round().max(1.) as u32
            } else {
                ((scaled / 2.).round() as u32 * 2).min(n & !1).max(2)
            }
        };
        Self {
            w: fit(w),
            h: fit(h),
            fps,
            bitrate,
        }
    }
    pub fn label(&self) -> String {
        format!("{} × {}  ·  {} 帧/秒", self.w, self.h, self.fps)
    }
}

pub fn folder() -> Result<PathBuf> {
    let path = crate::apps::known_dir(&FOLDERID_Videos)
        .context("无法找到视频文件夹")?
        .join("StarDesk");
    fs::create_dir_all(&path).context("无法创建录屏文件夹")?;
    Ok(path)
}

pub fn filename(ext: &str) -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "StarDesk-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}.{ext}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

enum Command {
    Pause,
    Resume,
    Stop,
}

fn run(
    area: RECT,
    options: Utilities,
    commands: mpsc::Receiver<Command>,
    ready: mpsc::Sender<Instant>,
) -> Result<PathBuf> {
    let p = Profile::new(
        (
            (area.right - area.left) as u32,
            (area.bottom - area.top) as u32,
        ),
        options.quality,
        options.gif,
    );
    ensure!(
        p.w >= 32 && p.h >= 32,
        "请扩大录屏范围，短边至少需要 32 像素"
    );
    let ext = if options.gif { "gif" } else { "mp4" };
    #[cfg(not(test))]
    let mut grabber = frame::Grabber::new(area, p.w, p.h)?;
    #[cfg(not(test))]
    let dir = folder()?;
    // The interactive tests must never record a real desktop or touch Videos.
    #[cfg(test)]
    let mut grabber = Synthetic(vec![80; (p.w * p.h * 4) as usize]);
    #[cfg(test)]
    let dir = crate::config::data_dir()?;
    let output = dir.join(filename(ext));
    let tmp = output.with_file_name(format!(
        ".{:032x}.part.{ext}",
        windows::core::GUID::new()?.to_u128()
    ));
    let result = (|| -> Result<()> {
        enum Sink {
            Gif(encode::Gif),
            Mp4(encode::Mp4),
        }
        let mut sink = if options.gif {
            Sink::Gif(encode::Gif::new(&tmp, p)?)
        } else {
            Sink::Mp4(
                encode::Mp4::new(&tmp, p)
                    .context("无法启动 Windows H.264 编码器，请尝试较低画质")?,
            )
        };
        let period = Duration::from_secs_f64(1. / p.fps as f64);
        let mut origin = Instant::now();
        let _ = ready.send(origin);
        let mut start = Duration::ZERO;
        loop {
            let pixels = grabber.grab(true)?;
            let wait = (start + period).saturating_sub(origin.elapsed());
            let cmd = match commands.recv_timeout(wait) {
                Ok(cmd) => Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(_) => Some(Command::Stop),
            };
            let end = origin
                .elapsed()
                .max(start + Duration::from_millis(1))
                .max(period);
            match &mut sink {
                Sink::Gif(gif) => gif.write(pixels, start, end)?,
                Sink::Mp4(mp4) => mp4.write(pixels, start, end)?,
            }
            start = end;
            match cmd {
                Some(Command::Stop) => break,
                Some(Command::Pause) => {
                    if !matches!(commands.recv(), Ok(Command::Resume)) {
                        break;
                    }
                    origin = Instant::now() - start;
                }
                _ => {}
            }
        }
        match sink {
            Sink::Gif(gif) => gif.finish()?,
            Sink::Mp4(mp4) => mp4.finish()?,
        }
        ensure!(!output.exists(), "同名视频已经存在");
        fs::rename(&tmp, &output)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|_| output)
}

pub(super) struct Recording {
    pub(super) window: Window,
    commands: mpsc::Sender<Command>,
    ready: mpsc::Receiver<Instant>,
    start: Option<Instant>,
    paused: Option<Instant>,
    stopping: bool,
    last_second: u64,
    format: &'static str,
    worker: Option<thread::JoinHandle<Result<PathBuf>>>,
}
impl Recording {
    pub fn start(g: &Gpu, area: RECT, options: Utilities) -> Result<Self> {
        let anchor = POINT {
            x: (area.left + area.right) / 2,
            y: area.top,
        };
        let (work, dpi) = monitor(anchor);
        let w = (286. * dpi) as i32;
        let h = (52. * dpi) as i32;
        let x =
            ((area.left + area.right - w) / 2).clamp(work.left, (work.right - w).max(work.left));
        let y = if area.top >= work.top + h + 14 {
            area.top - h - 10
        } else {
            work.top + 12
        };
        let window = Window::new(
            g,
            "StarDesk 录屏",
            RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            true,
        )?;
        unsafe {
            SetWindowDisplayAffinity(window.screen.hwnd, WDA_EXCLUDEFROMCAPTURE)
                .context("无法隐藏录屏控制条")?;
            if !cfg!(test) {
                let _ = ShowWindow(window.screen.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        let (commands, rx) = mpsc::channel();
        let (tx, ready) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("screen-recorder".into())
            .spawn(move || unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                let result = run(area, options, rx, tx);
                CoUninitialize();
                result
            })?;
        Ok(Self {
            window,
            commands,
            ready,
            start: None,
            paused: None,
            stopping: false,
            last_second: 0,
            format: if options.gif { "GIF" } else { "MP4" },
            worker: Some(worker),
        })
    }
    pub fn stop(&mut self) {
        if !self.stopping {
            self.stopping = true;
            let _ = self.commands.send(Command::Stop);
            self.window.dirty = true;
        }
    }
    fn pause(&mut self) {
        if self.stopping {
            return;
        }
        if let Some(start) = &mut self.start {
            if let Some(t) = self.paused.take() {
                *start += t.elapsed();
                let _ = self.commands.send(Command::Resume);
            } else {
                self.paused = Some(Instant::now());
                let _ = self.commands.send(Command::Pause);
            }
            self.window.dirty = true;
        }
    }
    pub fn event(&mut self, name: &str, pt: Point) {
        self.window.track(name, pt);
        match name {
            "close" | "display" => self.stop(),
            "down" if inside(STOP, pt) => self.stop(),
            "down" if inside(PAUSE, pt) => self.pause(),
            "down" => unsafe {
                let _ = ReleaseCapture();
                let _ = PostMessageW(
                    Some(self.window.screen.hwnd),
                    WM_NCLBUTTONDOWN,
                    WPARAM(HTCAPTION as usize),
                    LPARAM(GetMessagePos() as isize),
                );
            },
            _ => {}
        }
    }
    pub fn poll(&mut self) -> Option<Result<PathBuf>> {
        if let Ok(start) = self.ready.try_recv() {
            self.start = Some(start);
            self.window.dirty = true;
        }
        if self.worker.as_ref()?.is_finished() {
            return Some(
                self.worker
                    .take()?
                    .join()
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("录屏线程异常退出"))),
            );
        }
        let second = self.start.map_or(0, |t| {
            self.paused
                .unwrap_or_else(Instant::now)
                .saturating_duration_since(t)
                .as_secs()
        });
        if second != self.last_second {
            self.last_second = second;
            self.window.dirty = true;
        }
        None
    }
    pub fn render(&mut self, g: &mut Gpu) -> Result<()> {
        let paused = self.paused.is_some();
        let seconds = self.last_second;
        let status = if self.stopping {
            "保存中…".to_string()
        } else if self.start.is_none() {
            "准备中…".to_string()
        } else {
            format!("{}   {:02}:{:02}", self.format, seconds / 60, seconds % 60)
        };
        self.window.paint(g, |g, s, mouse| {
            g.fill([0., 0., s.width, s.height], 0., BASE, 1.);
            g.fill(
                [17., 21., 10., 10.],
                5.,
                if paused { GOLD } else { RED },
                1.,
            );
            g.text([36., 0., 110., 52.], &status, 14, 1, WHITE, 1.);
            if !self.stopping {
                button(
                    g,
                    PAUSE,
                    mouse,
                    if paused { "play" } else { "pause" },
                    if paused { "继续" } else { "暂停" },
                    false,
                );
                button(g, STOP, mouse, "square", "停止", true);
            }
            Ok(())
        })
    }
}
const PAUSE: Rect = [132., 9., 69., 34.];
const STOP: Rect = [208., 9., 69., 34.];

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
struct Synthetic(Vec<u8>);
#[cfg(test)]
impl Synthetic {
    fn grab(&mut self, _: bool) -> Result<&[u8]> {
        self.0[0] = self.0[0].wrapping_add(55);
        Ok(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    #[ignore = "Hidden recording controls and synthetic frame source in a separate profile"]
    fn recording_controls_roundtrip() -> Result<()> {
        let _runtime = crate::Runtime::new()?;
        native::register()?;
        let mut gpu = Gpu::new()?;
        let folder = crate::config::data_dir()?;
        println!("Synthetic recordings at {}", folder.display());
        for gif in [false, true] {
            let opts = Utilities {
                gif,
                ..Default::default()
            };
            let area = RECT {
                left: 0,
                top: 0,
                right: 641,
                bottom: 361,
            };
            let mut bar = Recording::start(&gpu, area, opts)?;
            let begin = Instant::now();
            while bar.start.is_none() {
                if let Some(result) = bar.poll() {
                    anyhow::bail!("early finish {:?}", result);
                }
                ensure!(begin.elapsed() < Duration::from_secs(10), "encoder timeout");
                thread::sleep(Duration::from_millis(10));
            }
            thread::sleep(Duration::from_millis(250));
            bar.pause();
            bar.render(&mut gpu)?;
            assert!(bar.paused.is_some());
            let tex = bar.window.screen.texture()?;
            crate::desktop_test::save_png(&folder.join("paused.png"), gpu.readback(&tex, 0)?)?;
            thread::sleep(Duration::from_millis(400));
            bar.pause();
            thread::sleep(Duration::from_millis(250));
            bar.stop();
            let path = loop {
                if let Some(result) = bar.poll() {
                    break result?;
                }
                ensure!(
                    begin.elapsed() < Duration::from_secs(15),
                    "finalize timeout"
                );
                thread::sleep(Duration::from_millis(10));
            };
            assert!(path.starts_with(&folder));
            assert_eq!(path.extension().unwrap(), if gif { "gif" } else { "mp4" });
            assert!(fs::metadata(path)?.len() > 128);
        }
        Ok(())
    }

    #[test]
    fn four_distinct_profiles_fit_both_orientations() {
        for gif in [false, true] {
            let mut last = 0;
            for (level, _) in LEVELS {
                let p = Profile::new((3840, 2160), level, gif);
                let portrait = Profile::new((2160, 3840), level, gif);
                assert_eq!((p.w, p.h), (portrait.h, portrait.w));
                assert!(p.w > last && (gif || (p.w % 2 == 0 && p.h % 2 == 0)));
                last = p.w;
                let small = Profile::new((321, 199), level, gif);
                assert_eq!(
                    (small.w, small.h),
                    if gif { (321, 199) } else { (320, 198) }
                );
            }
        }
    }

    #[test]
    #[ignore = "Windows Media Foundation and local test files, synthetic pixels only"]
    fn recording_roundtrip() -> Result<()> {
        let _runtime = crate::Runtime::new()?;
        let dir = crate::config::data_dir()?;
        println!("Encoded fixtures in {}", dir.display());
        let size = (320, 180);
        let p = Profile::new(size, Quality::High, false);
        let path = dir.join("sample.mp4");
        let mp4 = encode::Mp4::new(&path, p)?;
        let mut gif = encode::Gif::new(&dir.join("sample.gif"), p)?;
        let mut pixels = vec![0; (p.w * p.h * 4) as usize];
        for t in 0..10 {
            for (i, v) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = (i % p.w as usize) as u64;
                *v = if x / 16 == t {
                    [0, 255, 0, 255]
                } else if i < (p.w * p.h / 2) as usize {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                };
            }
            let a = Duration::from_millis(t * 100);
            let b = a + Duration::from_millis(100);
            mp4.write(&pixels, a, b)?;
            gif.write(&pixels, a, b)?;
        }
        mp4.finish()?;
        gif.finish()?;
        let bytes = fs::read(path)?;
        assert_eq!(&bytes[4..8], b"ftyp");
        assert!(bytes.windows(4).any(|w| w == b"moov"));
        let mut reader =
            gif::DecodeOptions::new().read_info(File::open(dir.join("sample.gif"))?)?;
        for _ in 0..10 {
            assert_eq!(reader.read_next_frame()?.unwrap().delay, 10);
        }
        assert!(reader.read_next_frame()?.is_none());
        for (index, (level, _)) in LEVELS.into_iter().enumerate() {
            let p = Profile::new((3840, 2160), level, false);
            let path = dir.join(format!("quality-{index}.mp4"));
            println!("Testing H.264 {}", p.label());
            let writer = encode::Mp4::new(&path, p).context("init")?;
            let bytes = vec![90; (p.w * p.h * 4) as usize];
            writer
                .write(&bytes, Duration::ZERO, Duration::from_millis(100))
                .context("write")?;
            writer.finish().context("finalize")?;
            ensure!(fs::metadata(&path)?.len() > 128);
        }
        Ok(())
    }
}
