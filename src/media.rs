//! Manager previews and wallpaper tints. Video decoding is shared with the
//! standalone engine, but the preview can sleep while the desktop plays.
use crate::video::{Decoder, Update};
use crate::{
    gpu::{self, Gpu, Pixels, Texture},
    mpkg, scene,
    wallpaper::Wall,
};
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Imaging::*;
struct VideoSource {
    path: PathBuf,
    scene: Option<mpkg::Member>,
    compatible: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScenePreview {
    Video,
    Image,
    Cover,
}
struct Video {
    decoder: Decoder,
    start: Option<Instant>,
    target: (u32, u32),
    next_color: Instant,
    pending_color: Option<gpu::Readback>,
    next_sample: Option<Instant>,
    paused: Option<Instant>,
    position: u32,
    looped: bool,
}
impl Video {
    fn target((w, h): (u32, u32), source: &VideoSource) -> (u32, u32) {
        let (mw, mh) = if source.compatible {
            (1600., 1000.)
        } else if source.scene.is_some() {
            (2560., 1440.)
        } else {
            (2560., 1600.)
        };
        let k = (mw / w as f32).min(mh / h as f32).min(1.);
        (
            (w as f32 * k).round().max(1.) as u32,
            (h as f32 * k).round().max(1.) as u32,
        )
    }
    fn open(g: &Gpu, source: &VideoSource) -> Result<Self> {
        let mut decoder = Decoder::open(&g.device, &source.path, source.scene)?;
        decoder.interactive = !source.compatible;
        let target = Self::target(decoder.size, source);

        Ok(Self {
            decoder,
            start: None,
            target,
            next_color: Instant::now(),
            pending_color: None,
            next_sample: None,
            paused: None,
            position: 0,
            looped: false,
        })
    }
    fn tick(
        &mut self,
        g: &Gpu,
        texture: &mut Texture,
        gate: &mut crate::display::Limiter,
        rate: u8,
    ) -> Result<bool> {
        let now = Instant::now();
        if self.next_sample.is_some_and(|due| now < due) {
            return Ok(false);
        }
        self.next_sample = None;
        let time = match self.decoder.advance(
            &g.ctx,
            self.start.map(|t| now.saturating_duration_since(t)),
            |t| gate.accept(t, rate),
        )? {
            Update::Frame(time) => time,
            Update::End => {
                self.looped = true;
                *gate = Default::default();
                self.start = None;
                return Ok(false);
            }
            Update::Skipped => return Ok(false),
            Update::Wait(delay) => {
                self.next_sample = now.checked_add(delay);
                return Ok(false);
            }
        };
        self.start.get_or_insert_with(|| Instant::now() - time);
        self.position = time.as_millis().min(u128::from(u32::MAX)) as u32;
        let target = self.target;
        if (texture.w, texture.h) != target {
            *texture = Texture::new(g, target.0, target.1)?;
        }
        self.decoder.planes.convert(g, texture)?;
        // Mapping a copy issued this frame would flush the GPU. Sample a
        // tiny mip asynchronously and keep the current tint while it's busy.
        if let Some(copy) = self.pending_color.take() {
            match copy.pixels(g, false) {
                Ok(Some(p)) => texture.tone = p.tone(),
                Ok(None) => self.pending_color = Some(copy),
                Err(_) => {}
            }
        }
        if Instant::now() >= self.next_color {
            self.next_color = Instant::now() + Duration::from_secs(3);
            let level = texture.w.max(texture.h).ilog2().saturating_sub(4);
            self.pending_color = g.copy_for_readback(&texture.tex, level).ok();
        }

        Ok(true)
    }
}
struct Animation {
    decoder: IWICBitmapDecoder,
    canvas: Option<crate::gif_canvas::Canvas>,
    next: Instant,
    paused: Option<Instant>,
    index: u32,
    count: u32,
    delay: u32,
}
impl Animation {
    fn display(&mut self, g: &Gpu, tex: &mut Texture) -> Result<()> {
        let raw;
        let p = if let Some(canvas) = &mut self.canvas {
            self.delay = canvas.draw(&g.wic, &self.decoder, self.index)?;
            &canvas.image
        } else {
            raw = gpu::pixels(&g.wic, &self.decoder, self.index, 2560)?;
            &raw
        };
        if tex.w != p.w || tex.h != p.h {
            *tex = Texture::new(g, p.w, p.h)?;
        }
        tex.upload(g, p);
        self.next = Instant::now() + Duration::from_millis(self.delay.into());
        Ok(())
    }
}
pub struct Background {
    pub id: String,
    pub tex: Texture,
    video: Option<Video>,
    source: Option<VideoSource>,
    pub scene_preview: Option<ScenePreview>,
    gif: Option<Animation>,
    paused: bool,
    pub frames: u64,
    pub position: u32,
    pub ended: bool,
    pub loop_end: Option<u32>,
    pub fps: u8,
    gate: crate::display::Limiter,
}
impl Background {
    pub fn open(g: &Gpu, wall: Option<&Wall>) -> Result<Self> {
        let mut out = Self {
            id: wall.map(|w| w.id.clone()).unwrap_or_default(),
            tex: Texture::new(g, 1, 1)?,
            video: None,
            source: None,
            scene_preview: None,
            gif: None,
            paused: false,
            frames: 0,
            position: 0,
            ended: false,
            loop_end: None,
            fps: 0,
            gate: Default::default(),
        };
        out.tex.upload(
            g,
            &Pixels {
                w: 1,
                h: 1,
                bytes: vec![109, 69, 56, 255],
            },
        );
        let Some(wall) = wall else { return Ok(out) };
        let path = match wall.kind {
            "video" => {
                let source = VideoSource {
                    path: wall.file.clone(),
                    scene: None,
                    compatible: false,
                };
                out.video = Some(Video::open(g, &source)?);
                out.source = Some(source);
                None
            }
            "image" | "gif" => Some(wall.file.as_path()),
            "scene" => {
                if out.open_scene(g, &wall.file).is_ok() {
                    return Ok(out);
                }
                out.scene_preview = Some(ScenePreview::Cover);
                wall.preview.as_deref()
            }
            _ => wall.preview.as_deref(),
        };
        if let Some(p) = path {
            if let Ok(dec) = gpu::decoder(&g.wic, p) {
                let count = unsafe { dec.GetFrameCount()? };
                if count > 1 {
                    let mut animation = Animation {
                        canvas: crate::gif_canvas::Canvas::new(&dec),
                        decoder: dec,
                        index: 0,
                        count,
                        next: Instant::now(),
                        paused: None,
                        delay: 80,
                    };
                    animation.display(g, &mut out.tex)?;
                    out.frames = 1;
                    out.gif = Some(animation);
                } else {
                    let image = gpu::pixels(&g.wic, &dec, 0, 2560)?;
                    out.tex = Texture::new(g, image.w, image.h)?;
                    out.tex.upload(g, &image);
                }
            } else if out.video.is_none() {
                anyhow::bail!("无法解码这张图片，请安装对应的 Windows 图像扩展")
            }
        }
        Ok(out)
    }
    pub fn miniature(g: &Gpu, wall: &Wall) -> Result<Self> {
        let mut bg = Self::open(g, Some(wall))?;
        if let Some(v) = &mut bg.video {
            let (w, h) = v.decoder.size;
            let k = gpu::pixel_scale(w, h, 396)?;
            bg.fps = 15;
            v.decoder.interactive = false;
            v.target = (
                ((w as f32 * k).round() as u32).max(1),
                ((h as f32 * k).round() as u32).max(1),
            );
        }
        Ok(bg)
    }
    fn open_scene(&mut self, g: &Gpu, path: &Path) -> Result<()> {
        match scene::open(path)? {
            scene::Preview::Video(member) => {
                let source = VideoSource {
                    path: path.to_owned(),
                    scene: Some(member),
                    compatible: false,
                };
                let mut video = Video::open(g, &source)?;
                if video.tick(g, &mut self.tex, &mut self.gate, self.fps)? {
                    self.frames = 1;
                }
                self.video = Some(video);
                self.source = Some(source);
                self.scene_preview = Some(ScenePreview::Video);
            }
            scene::Preview::Image(blocks) => {
                self.tex = Texture::from_scene(g, &blocks)?;
                self.scene_preview = Some(ScenePreview::Image);
            }
        }
        Ok(())
    }
    pub fn pause(&mut self, on: bool) {
        if self.paused == on {
            return;
        }
        self.paused = on;
        if let Some(f) = &mut self.gif {
            if on {
                f.paused = Some(Instant::now());
            } else if let Some(at) = f.paused.take() {
                f.next += at.elapsed();
            }
        }
        if let Some(v) = &mut self.video {
            if on {
                v.paused = Some(Instant::now());
            } else if let (Some(at), Some(start)) = (v.paused.take(), v.start.as_mut()) {
                *start += at.elapsed();
                v.next_sample = None;
            }
        }
    }
    pub fn prepare_cache(&mut self) -> Result<()> {
        if let Some(source) = &mut self.source {
            source.compatible = true;
            if let Some(v) = &mut self.video {
                v.target = Video::target(v.decoder.size, source);
                v.decoder.interactive = false;
            }
        }
        if let Some(v) = &mut self.video {
            if v.start.is_some() {
                v.decoder.seek(Duration::ZERO)?;
            }
            v.start = None;
            v.next_sample = None;
            v.looped = false;
        }
        if let Some(f) = &mut self.gif {
            f.index = 0;
            f.next = Instant::now();
            f.paused = self.paused.then_some(f.next);
        }
        self.gate = Default::default();
        self.ended = false;
        self.loop_end = None;
        self.frames = 0;
        self.position = 0;
        Ok(())
    }
    // Retain the last texture for widgets, without keeping a decoder surface pool.
    pub fn release_decoder(&mut self) {
        self.video = None;
    }
    pub fn still(&self) -> bool {
        self.source.is_none() && self.gif.is_none()
    }
    pub fn frame_interval_ms(&self) -> u32 {
        // Only the video compatibility encoder is capped at 30 FPS. A GIF
        // can legitimately have a 20 ms frame followed by a long one.
        if self.gif.is_some() {
            1
        } else {
            32
        }
    }
    pub fn animated(&self) -> bool {
        (self.gif.is_some() || self.source.is_some()) && !self.paused
    }
    /// Time until the next sample is due. Window messages wake the manager
    /// immediately, so a long frame never blocks input or a policy change.
    pub fn frame_delay(&self, now: Instant) -> Option<Duration> {
        if !self.animated() {
            return None;
        }
        let due = self
            .gif
            .as_ref()
            .map(|f| f.next)
            .or_else(|| self.video.as_ref().and_then(|v| v.next_sample));
        // No pending sample means we have just consumed the previous one.
        // Read ahead immediately. The decoder then supplies its exact PTS.
        Some(due.unwrap_or(now).saturating_duration_since(now))
    }
    pub fn update(&mut self, g: &Gpu) -> Result<bool> {
        if self.paused {
            return Ok(false);
        }
        if self.video.is_none() {
            if let Some(path) = &self.source {
                let mut video = Video::open(g, path)?;
                if self.position > 0 {
                    let _ = video
                        .decoder
                        .seek(Duration::from_millis(self.position.into()));
                }
                self.video = Some(video);
            }
        }
        if let Some(v) = &mut self.video {
            let changed = v.tick(g, &mut self.tex, &mut self.gate, self.fps)?;
            self.ended = v.looped;
            self.position = v.position;
            if changed {
                self.frames += 1;
                return Ok(true);
            }
        }
        if let Some(f) = &mut self.gif {
            if Instant::now() >= f.next {
                if self.frames > 0 {
                    f.index = (f.index + 1) % f.count;
                    if f.index == 0 {
                        self.loop_end = Some(self.position.saturating_add(f.delay));
                        self.ended = true;
                    }
                }
                self.position = if f.index == 0 {
                    0
                } else {
                    self.position.saturating_add(f.delay)
                };
                f.display(g, &mut self.tex)?;
                self.frames += 1;
                return Ok(self
                    .gate
                    .accept(Duration::from_millis(self.position.into()), self.fps));
            }
        }
        Ok(false)
    }
}

pub fn video_cover(path: &Path, gpu: &mut Option<Gpu>) -> Result<Pixels> {
    if gpu.is_none() {
        *gpu = Some(Gpu::new()?);
    }
    let g = gpu.as_ref().unwrap();
    let wall = crate::wallpaper::load(path, "import")?;
    let mut bg = Background::miniature(g, &wall)?;
    for _ in 0..40 {
        if bg.update(g)? {
            return g.readback(&bg.tex.tex, 0);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    anyhow::bail!("没有可解码的视频帧")
}

pub fn thumbnail(path: &Path) -> Result<Pixels> {
    use windows::Win32::System::Com::*;
    let wic: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
    let dec = if crate::mpkg::is_package(path) {
        let preview = crate::mpkg::read(path)?.preview.context("包内没有预览图")?;
        let stream = preview.stream(&wic, path)?;
        unsafe {
            wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
        }
    } else {
        gpu::decoder(&wic, path).context("缩略图读取失败")?
    };
    gpu::pixels(&wic, &dec, 0, 396)
}
