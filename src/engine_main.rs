//! Common playback loop used by the standalone binary and the isolated native tests.
use crate::{audio, config, desktop_video, display, engine_control, memory, native, video};
use anyhow::{ensure, Context, Result};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    Graphics::{Gdi::*, Imaging::*},
    Media::MediaFoundation::*,
    System::Com::*,
    UI::{HiDpi::*, Shell::SHCreateMemStream, WindowsAndMessaging::*},
};

struct Image {
    codec: IWICImagingFactory,
    compressed: Vec<u8>,
    bits: Vec<u8>,
    size: (u32, u32),
}
impl Image {
    fn new() -> Result<Self> {
        let codec =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        Ok(Self {
            codec,
            compressed: vec![],
            bits: vec![],
            size: (0, 0),
        })
    }
    fn decode(&mut self) -> Result<()> {
        unsafe {
            let stream = SHCreateMemStream(Some(&self.compressed)).context("frame stream")?;
            let decoder = self.codec.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            let frame = decoder.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            ensure!(
                w > 0 && h > 0 && w <= 2560 && h <= 2560 && w * h <= 4_200_000,
                "Invalid frame dimensions"
            );
            let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGR, &frame)?;
            self.bits.resize((w * h * 4) as usize, 0);
            source.CopyPixels(std::ptr::null(), 4 * w, &mut self.bits)?;
            self.size = (w, h);
        }
        Ok(())
    }
    fn draw(&self, window: HWND) -> Result<()> {
        let (w, h) = self.size;
        if w == 0 {
            return Ok(());
        }
        unsafe {
            let mut rect = RECT::default();
            GetClientRect(window, &mut rect)?;
            if rect.right < 1 || rect.bottom < 1 {
                return Ok(());
            }
            let scale = (rect.right as f32 / w as f32).max(rect.bottom as f32 / h as f32);
            let (sw, sh) = (
                (rect.right as f32 / scale).round() as i32,
                (rect.bottom as f32 / scale).round() as i32,
            );
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dc = GetDC(Some(window));
            if (sw, sh) != (rect.right, rect.bottom) {
                SetStretchBltMode(dc, HALFTONE);
                let _ = SetBrushOrgEx(dc, 0, 0, None);
            }
            let lines = StretchDIBits(
                dc,
                0,
                0,
                rect.right,
                rect.bottom,
                (w as i32 - sw) / 2,
                (h as i32 - sh) / 2,
                sw,
                sh,
                Some(self.bits.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            ReleaseDC(Some(window), dc);
            ensure!(lines > 0, "Cannot present wallpaper");
        }
        Ok(())
    }
}
fn open_file(path: &Path, commands: &std::thread::JoinHandle<()>) -> Result<Option<File>> {
    let start = Instant::now();
    loop {
        if let Ok(mut file) = File::open(path).or_else(|_| File::open(path.with_extension("part")))
        {
            let mut header = [0; 8];
            if file.read_exact(&mut header).is_ok() && &header == b"STARDW02" {
                return Ok(Some(file));
            }
        }
        if commands.is_finished() {
            return Ok(None);
        }
        ensure!(
            start.elapsed() < Duration::from_secs(8),
            "No wallpaper stream"
        );
        std::thread::sleep(Duration::from_millis(12));
    }
}
struct Layer(HWND);
impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
struct Layers {
    bounds: Vec<RECT>,
    items: Vec<Layer>,
    check: Instant,
}
impl Layers {
    fn new() -> Self {
        Self {
            bounds: vec![],
            items: vec![],
            check: Instant::now(),
        }
    }
    fn update(
        &mut self,
        output: &display::Output,
        video: &mut Option<desktop_video::Video>,
    ) -> Result<bool> {
        let detached = self
            .items
            .iter()
            .any(|layer| !unsafe { IsWindow(Some(layer.0)) }.as_bool());
        if !detached && Instant::now() < self.check {
            return Ok(false);
        }
        self.check = Instant::now() + Duration::from_secs(2);
        #[cfg(not(test))]
        let bounds = output.rects(&display::displays());
        #[cfg(test)]
        let bounds = output.rects(&crate::engine_test::virtual_screens());
        if !detached && self.bounds == bounds {
            return Ok(false);
        }
        if let Some(v) = video {
            v.discard_targets();
        }
        self.items.clear();
        self.bounds.clear();
        for rect in &bounds {
            self.items.push(Layer(native::layer(
                "player",
                &config::Config::default(),
                Some(*rect),
            )?));
        }
        self.bounds = bounds;
        Ok(true)
    }
    fn show(&self) {
        for layer in &self.items {
            unsafe {
                let _ = ShowWindow(layer.0, SW_SHOWNOACTIVATE);
            }
        }
    }
    fn draw(&self, video: &mut Option<desktop_video::Video>, image: &Image) -> Result<()> {
        for layer in &self.items {
            if let Some(v) = video {
                v.draw(layer.0)?;
            } else {
                image.draw(layer.0)?;
            }
        }
        Ok(())
    }
}
fn play(path: &Path, sound: Option<PathBuf>, mut muted: bool, direct: bool) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let clock = crate::frame_clock::FrameClock::new();
    let thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    let commands = std::thread::spawn(move || {
        engine_control::listen(Box::new(io::stdin().lock()), |code| {
            if tx.send(code).is_err() {
                return false;
            }
            // Signal the same message queue as the playback timer. Commands
            // still travel exclusively through the private channel.
            unsafe {
                let _ = PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0));
            }
            true
        })
    });
    let mut file = if direct {
        None
    } else {
        open_file(path, &commands)?
    };
    if !direct && file.is_none() {
        return Ok(());
    }
    let mut video = if direct {
        Some(desktop_video::Video::open(
            sound.as_deref().context("Missing video")?,
        )?)
    } else {
        None
    };
    if commands.is_finished() {
        return Ok(());
    }
    native::register()?;
    let mut image = Image::new()?;
    let mut audio: Option<audio::Audio> = None;
    // Drop the Explorer child before decoder teardown, including error exits.
    let mut output = std::env::var("STARDESK_OUTPUT")
        .ok()
        .and_then(|v| serde_json::from_str::<display::Output>(&v).ok())
        .unwrap_or_default();
    let mut layers = Layers::new();
    let mut sensor = display::Sensor::default();
    let mut manual = false;
    let mut limiter = display::Limiter::default();
    let mut shown = false;
    let mut start = Instant::now();
    let mut paused = None;
    let mut still = false;
    let mut next = None;
    let mut tried = false;
    let mut sound_ready = false;
    let mut msg = MSG::default();
    'run: loop {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if layers.update(&output, &mut video)? && shown {
            layers.show();
            layers.draw(&mut video, &image)?;
        }
        while let Some((_, v)) = native::next() {
            if v["cmd"] == "paint" && shown {
                layers.draw(&mut video, &image)?;
            }
            if v["cmd"] == "close" {
                break 'run;
            }
        }
        #[cfg(not(test))]
        sensor.poll(output.power);
        #[cfg(test)]
        crate::engine_test::simulate_power(&mut sensor);
        let should_pause =
            manual || output.power.automatic(&sensor.current).is_some() || layers.items.is_empty();
        if should_pause != paused.is_some() {
            if should_pause {
                paused = Some(Instant::now());
            } else if let Some(at) = paused.take() {
                start += at.elapsed();
            }
            if let Some(a) = &audio {
                a.pause(should_pause);
            }
        }
        let rate = output.power.rate(&sensor.current, false);
        let mut sleep = Duration::from_millis(if paused.is_some() || still || muted {
            100
        } else {
            9
        });
        if paused.is_none() || !shown {
            if !muted && !tried && shown {
                tried = true;
                if !direct && !sound_ready {
                    sound_ready = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.is_ok();
                }
                if let Some(src) = sound.as_ref().filter(|_| direct || sound_ready) {
                    audio = audio::Audio::open(src, start.elapsed()).ok();
                }
            }
            if let Some(a) = &mut audio {
                if a.pump().is_err() {
                    audio = None;
                }
            }
            if let Some(v) = &mut video {
                let decoding = Instant::now();
                match v
                    .decoder
                    .advance(&v.ctx, shown.then(|| start.elapsed()), |time| {
                        limiter.accept(time, rate)
                    })? {
                    video::Update::Frame(time) => {
                        #[cfg(test)]
                        crate::engine_test::note_frame(time)?;
                        if !shown {
                            layers.show();
                            shown = true;
                            start = Instant::now()
                                .checked_sub(time)
                                .unwrap_or_else(Instant::now);
                            if paused.is_some() {
                                paused = Some(Instant::now());
                            }
                        }
                        for layer in &layers.items {
                            v.draw(layer.0)?;
                        }
                        sleep = Duration::ZERO;
                    }
                    video::Update::Skipped => sleep = Duration::ZERO,
                    video::Update::Wait(delay) => {
                        sleep = sleep.min(delay.saturating_sub(decoding.elapsed()))
                    }
                    video::Update::End => {
                        ensure!(shown, "No decodable video frames");
                        limiter = display::Limiter::default();
                        start = Instant::now();
                        audio = None;
                        tried = false;
                        sleep = Duration::ZERO;
                    }
                }
            } else if let Some(file) = file.as_mut().filter(|_| !still) {
                if next.is_none() {
                    let pos = file.stream_position()?;
                    let mut head = [0; 8];
                    if file.read_exact(&mut head).is_ok() {
                        let ms = u32::from_le_bytes(head[..4].try_into().unwrap());
                        let len = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
                        ensure!(len <= 8 * 1024 * 1024, "Invalid frame size");
                        image.compressed.resize(len, 0);
                        if file.read_exact(&mut image.compressed).is_ok() {
                            next = Some((ms, len));
                        }
                    }
                    if next.is_none() {
                        // A compatibility stream may still be growing. Retry
                        // quickly until the next timestamp is available.
                        sleep = sleep.min(Duration::from_millis(8));
                        file.seek(SeekFrom::Start(pos))?;
                    }
                }
                if let Some((ms, len)) = next {
                    let due = Duration::from_millis(u64::from(ms));
                    if due <= start.elapsed() || !shown {
                        if len == 0 {
                            if ms == 0 {
                                still = true;
                            } else {
                                file.seek(SeekFrom::Start(8))?;
                                limiter = display::Limiter::default();
                                start = Instant::now();
                                audio = None;
                                tried = false;
                            }
                        } else if limiter.accept(due, rate) {
                            image.decode()?;
                            if !shown {
                                layers.show();
                                shown = true;
                                start = Instant::now();
                                if paused.is_some() {
                                    paused = Some(start);
                                }
                            }
                            layers.draw(&mut video, &image)?;
                        }
                        next = None;
                        sleep = Duration::ZERO;
                    } else {
                        sleep = sleep.min(due.saturating_sub(start.elapsed()));
                    }
                }
            }
        }
        #[cfg(test)]
        if shown {
            crate::engine_test::engine_report(&layers.bounds, paused.is_some(), rate)?;
        }
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {
                clock.wait(sleep);
            }
            Ok(b'q') | Err(mpsc::TryRecvError::Disconnected) => break,
            Ok(b'p') => manual = true,
            Ok(b'r') => manual = false,
            Ok(code @ b'0'..=b'3') => {
                output.mode = display::MODES[(code - b'0') as usize];
                layers.check = Instant::now();
            }
            Ok(code @ 0x80..=0xbf) => output.power = config::Power::parse(code),
            Ok(b'm') => {
                muted = true;
                audio = None;
            }
            Ok(b's') => {
                muted = false;
                tried = false;
            }
            _ => {}
        }
    }
    drop(layers);
    drop(audio);
    drop(video);
    unsafe {
        if sound_ready {
            let _ = MFShutdown();
        }
    }
    Ok(())
}
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn start() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().context("Missing stream")?);
    let muted = args.next().is_none_or(|v| v != "sound");
    let sound = args.next().map(PathBuf::from);
    run(path, muted, sound)
}
pub(crate) fn run(path: PathBuf, muted: bool, sound: Option<PathBuf>) -> Result<()> {
    memory::limit(44_000_000)?;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let direct = path.as_os_str() == "--direct";
    let result = if direct {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        }
        let result = play(&path, sound, muted, true);
        unsafe {
            let _ = MFShutdown();
        }
        result
    } else {
        play(&path, sound, muted, false)
    };
    unsafe {
        CoUninitialize();
    }
    result
}
