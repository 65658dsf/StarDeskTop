//! Media metadata is requested on demand. The UI caches the filtered ordering
//! instead of lowercasing every title on every video frame.
use crate::{
    config::{Config, Order},
    gpu,
    media::Background,
    wallpaper::Wall,
    Desk,
};
use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::Win32::{
    Graphics::Imaging::*,
    Media::MediaFoundation::*,
    System::Com::{StructuredStorage::*, *},
};

#[derive(Default)]
pub struct Progress {
    pub running: bool,
    pub completed: usize,
    pub total: usize,
    pub added: usize,
    pub errors: Vec<String>,
    pub retry: Vec<PathBuf>,
}
impl Progress {
    pub fn starting() -> Self {
        Self {
            running: true,
            ..Default::default()
        }
    }
    pub fn reused(&self) -> usize {
        self.completed
            .saturating_sub(self.added + self.errors.len())
    }
    pub fn status(&self, name: &str) -> String {
        if self.running {
            if self.total == 0 {
                return format!("正在{name}…");
            }
            return format!("{name}  {} / {}", self.completed, self.total);
        }
        if self.errors.is_empty() {
            format!("{name}完成 · {}", self.completed)
        } else {
            format!("{name}失败 · {}", self.errors.len())
        }
    }
}

#[derive(Default, Clone)]
pub struct Details {
    pub bytes: u64,
    pub resolution: Option<(u32, u32)>,
    pub rate: Option<f64>,
    pub seconds: Option<f64>,
    pub codec: String,
}
impl Details {
    pub fn describe(&self) -> String {
        let mut parts = vec![];
        if let Some((w, h)) = self.resolution {
            parts.push(format!("{w} × {h}"));
        }
        if let Some(f) = self.rate {
            parts.push(format!("{f:.2} FPS"));
        }
        if let Some(s) = self.seconds {
            parts.push(format!("{s:.1} 秒"));
        }
        if !self.codec.is_empty() {
            parts.push(self.codec.clone());
        }
        if self.bytes != 0 {
            parts.push(format!("{:.2} MiB", self.bytes as f64 / 1048576.));
        }
        if parts.is_empty() {
            "无法读取媒体信息".into()
        } else {
            parts.join("   ·   ")
        }
    }
    pub(crate) fn read(wall: &Wall) -> Self {
        let mut out = Self {
            bytes: wall.file.metadata().map_or(0, |m| m.len()),
            codec: crate::wallpaper::extension(&wall.file).to_uppercase(),
            ..Default::default()
        };
        let _ = out.inspect(wall);
        out
    }
    fn inspect(&mut self, wall: &Wall) -> Result<()> {
        unsafe {
            if wall.kind == "video" {
                let reader = crate::mpkg::source_reader(&wall.file, None)?;
                let native =
                    reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0)?;
                let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
                self.resolution = Some(((size >> 32) as u32, size as u32));
                if let Ok(f) = native.GetUINT64(&MF_MT_FRAME_RATE) {
                    if f as u32 != 0 {
                        self.rate = Some((f >> 32) as f64 / f as u32 as f64);
                    }
                }
                if let Ok(mut time) = reader.GetPresentationAttribute(
                    MF_SOURCE_READER_MEDIASOURCE.0 as u32,
                    &MF_PD_DURATION,
                ) {
                    self.seconds = PropVariantToUInt64(&time).ok().map(|t| t as f64 / 1e7);
                    let _ = PropVariantClear(&mut time);
                }
                let id = native.GetGUID(&MF_MT_SUBTYPE)?;
                #[allow(
                    non_upper_case_globals,
                    reason = "Win32 Media Foundation format constants"
                )]
                let codec = match id {
                    MFVideoFormat_H264 => "H.264".into(),
                    MFVideoFormat_HEVC => "HEVC".into(),
                    MFVideoFormat_AV1 => "AV1".into(),
                    MFVideoFormat_VP90 => "VP9".into(),
                    _ => {
                        let bytes = id.data1.to_le_bytes();
                        if bytes.iter().all(u8::is_ascii_graphic) {
                            String::from_utf8_lossy(&bytes).into_owned()
                        } else {
                            self.codec.clone()
                        }
                    }
                };
                self.codec = codec;
            } else if matches!(wall.kind, "image" | "gif") {
                let wic: IWICImagingFactory =
                    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                let dec = gpu::decoder(&wic, &wall.file)?;
                let (mut w, mut h) = (0, 0);
                dec.GetFrame(0)?.GetSize(&mut w, &mut h)?;
                self.resolution = Some((w, h));
                if wall.kind == "gif" {
                    let count = dec.GetFrameCount()?;
                    self.codec = format!("GIF · {count} 帧");
                    if let Ok(((width, height), ms)) = crate::gif_canvas::details(&dec) {
                        if width > 0 && height > 0 {
                            self.resolution = Some((width, height));
                        }
                        if count > 1 && ms > 0 {
                            let seconds = ms as f64 / 1000.;
                            self.seconds = Some(seconds);
                            self.rate = Some(f64::from(count) / seconds);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Library {
    pub import: Progress,
    pub download: Progress,
    pub details: HashMap<String, Details>,
    pub hover: Option<String>,
    filtered: Vec<usize>,
    last: Option<(usize, usize, String, Order, usize)>,
    metadata: Option<mpsc::Receiver<(String, Details)>>,
    queued: HashSet<String>,
}
impl Library {
    pub fn invalidate(&mut self) {
        self.last = None;
    }
    fn cancel_inspection(&mut self) {
        self.metadata = None;
        self.queued.clear();
    }
    pub fn refresh(&mut self) {
        self.invalidate();
        self.cancel_inspection();
        self.details.clear();
    }
    pub fn reconcile(&mut self, walls: &[Wall]) {
        self.invalidate();
        if self.details.is_empty() && self.queued.is_empty() {
            return;
        }
        // A replacement can leave the collection length unchanged. Discard
        // in-flight results for removed media as well as cached entries.
        let ids: HashSet<_> = walls.iter().map(|w| w.id.as_str()).collect();
        self.details.retain(|id, _| ids.contains(id.as_str()));
        if self.queued.iter().any(|id| !ids.contains(id.as_str())) {
            self.cancel_inspection();
        }
    }
    fn inspect(
        &mut self,
        walls: &[Wall],
        id: Option<&str>,
        hwnd: usize,
        workers: &mut crate::workers::Workers,
    ) {
        if self.metadata.is_some() {
            return;
        }
        let jobs: Vec<_> = walls
            .iter()
            .filter(|w| {
                id.is_none_or(|id| id == w.id)
                    && !self.details.contains_key(&w.id)
                    && self.queued.insert(w.id.clone())
            })
            .cloned()
            .collect();
        if jobs.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(32);
        self.metadata = Some(rx);
        workers.spawn(move |closing| unsafe {
            if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                return;
            }
            for wall in jobs {
                if closing.requested() {
                    break;
                }
                let info = Details::read(&wall);
                if tx.send((wall.id, info)).is_err() {
                    break;
                }
                crate::wake(hwnd);
            }
            CoUninitialize();
            drop(tx);
            crate::wake(hwnd);
        });
    }
    fn collect(&mut self) -> bool {
        let Some(rx) = &self.metadata else {
            return false;
        };
        let mut changed = false;
        loop {
            match rx.try_recv() {
                Ok((id, v)) => {
                    self.details.insert(id, v);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.metadata = None;
                    self.queued.clear();
                    break;
                }
            }
        }
        if changed {
            self.invalidate();
        }
        changed
    }
    pub fn listing(
        &mut self,
        walls: &[Wall],
        cfg: &Config,
        page: usize,
        filter: usize,
        search: &str,
    ) -> &[usize] {
        let order = cfg.studio.order;
        let key = (
            page,
            filter,
            search.trim().to_lowercase(),
            order,
            walls.len(),
        );
        if self.last.as_ref() != Some(&key) {
            let query = &key.2;
            let favorites: HashSet<_> = cfg.favorites.iter().collect();
            self.filtered = walls
                .iter()
                .enumerate()
                .filter(|(_, v)| {
                    (match page {
                        3 => favorites.contains(&v.id),
                        crate::view::WORKSHOP => matches!(v.source, "workshop" | "engine"),
                        _ => v.source != "system",
                    }) && (match filter {
                        1 => v.kind != "image",
                        2 => v.kind == "image",
                        3 => v.source == "import",
                        _ => true,
                    }) && (query.is_empty()
                        || v.title.to_lowercase().contains(query)
                        || cfg.studio.tags.get(&v.id).is_some_and(|tags| {
                            tags.iter().any(|v| v.to_lowercase().contains(query))
                        }))
                })
                .map(|(i, _)| i)
                .collect();
            match order {
                Order::Library => {}
                Order::Title => self
                    .filtered
                    .sort_by_cached_key(|i| walls[*i].title.to_lowercase()),
                Order::Recent => {
                    let ranks: HashMap<_, _> = cfg
                        .studio
                        .recent
                        .iter()
                        .enumerate()
                        .map(|(i, s)| (s, i))
                        .collect();
                    self.filtered
                        .sort_by_key(|i| ranks.get(&walls[*i].id).copied().unwrap_or(usize::MAX));
                }
                Order::Imported => {
                    let ranks: HashMap<_, _> = cfg
                        .imports
                        .iter()
                        .rev()
                        .enumerate()
                        .map(|(i, p)| (crate::wallpaper::key(p), i))
                        .collect();
                    self.filtered.sort_by_cached_key(|i| {
                        let w = &walls[*i];
                        ranks
                            .get(&crate::wallpaper::key(
                                w.project.as_ref().unwrap_or(&w.file),
                            ))
                            .copied()
                            .unwrap_or(usize::MAX)
                    });
                }
                Order::Resolution => self.filtered.sort_by_cached_key(|i| {
                    std::cmp::Reverse(
                        self.details
                            .get(&walls[*i].id)
                            .and_then(|v| v.resolution)
                            .map_or(0, |(w, h)| w as u64 * h as u64),
                    )
                }),
            }
            self.last = Some(key);
        }
        &self.filtered
    }
}

pub const HOVER_KEY: &str = "stardesk:video-hover";
pub struct Hover {
    id: String,
    start: Instant,
    decoder: Option<Background>,
    next: Instant,
    ended: bool,
}
impl Desk {
    pub fn update_library(&mut self) {
        let files = &mut self.panel.files;
        self.dirty |= files.collect();
        let all =
            self.cfg.studio.order == Order::Resolution && files.details.len() < self.walls.len();
        let detail = self.panel.modal.as_ref().and_then(|(kind, id)| {
            (*kind == "details" && !files.details.contains_key(id)).then_some(id.as_str())
        });
        // A details dialog takes priority over a potentially long resolution scan.
        if files.metadata.is_some()
            && detail.map_or(!all, |id| {
                files.queued.len() != 1 || !files.queued.contains(id)
            })
        {
            files.cancel_inspection();
        }
        if (all || detail.is_some()) && files.metadata.is_none() {
            files.inspect(
                &self.walls,
                detail,
                self.main.hwnd.0 as usize,
                &mut self.workers,
            );
        }
        let hovered = if self.visible
            && self.cfg.studio.hover
            && self
                .cfg
                .studio
                .power
                .automatic(&self.outputs.sensor.current)
                .is_none()
            && !self.panel.animating()
            && self.pressed.is_none()
        {
            self.panel
                .wallpaper_at(self.main.hwnd, self.panel.mouse)
                .map(str::to_owned)
        } else {
            None
        };
        if self
            .hover
            .as_ref()
            .is_some_and(|h| Some(h.id.as_str()) != hovered.as_deref())
        {
            self.hover = None;
            self.panel.files.hover = None;
            self.gpu.images.remove(HOVER_KEY);
            self.dirty = true;
        }
        let Some(id) = hovered.as_deref() else {
            return;
        };
        let now = Instant::now();
        let hover = self.hover.get_or_insert_with(|| Hover {
            id: id.into(),
            start: now,
            decoder: None,
            next: now + Duration::from_millis(450),
            ended: false,
        });
        if hover.ended || now < hover.next {
            return;
        }
        if hover.decoder.is_none() {
            let Some(wall) = self.walls.iter().find(|w| w.id == id && w.kind == "video") else {
                hover.ended = true;
                return;
            };
            hover.decoder = Background::miniature(&self.gpu, wall).ok();
            hover.start = now;
        }
        let Some(bg) = &mut hover.decoder else {
            hover.ended = true;
            return;
        };
        if hover.start.elapsed() >= Duration::from_secs(4) {
            hover.ended = true;
            hover.decoder = None;
            self.panel.files.hover = None;
            self.gpu.images.remove(HOVER_KEY);
            self.dirty = true;
            return;
        }
        hover.next = now + Duration::from_millis(65);
        // Drain overdue samples without slowing playback to the thumbnail rate.
        for _ in 0..10 {
            match bg.update(&self.gpu) {
                Ok(true) => continue,
                Ok(false) => break,
                Err(_) => {
                    hover.ended = true;
                    hover.decoder = None;
                    return;
                }
            }
        }
        if bg.frames > 0 {
            if let Ok(p) = self.gpu.readback(&bg.tex.tex, 0) {
                if self.gpu.add_bitmap(HOVER_KEY.into(), &p).is_ok() {
                    self.panel.files.hover = Some(hover.id.clone());
                    self.dirty = true;
                }
            }
        }
    }
    pub fn hover_delay(&self) -> Option<u32> {
        self.hover.as_ref().filter(|h| !h.ended).map(|h| {
            h.next
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1) as u32
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacing_a_wall_drops_stale_metadata_and_pending_results() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let walls = crate::wallpaper::Engine::default().catalogue(&root, &[]);
        let mut lib = Library::default();
        for w in &walls {
            lib.details.insert(w.id.clone(), Details::default());
        }
        let mut changed = walls.clone();
        let old = std::mem::replace(&mut changed[0].id, "new-id".into());
        let (tx, rx) = mpsc::channel();
        lib.metadata = Some(rx);
        lib.queued.insert(old.clone());
        lib.reconcile(&changed);
        assert!(!lib.details.contains_key(&old));
        assert_eq!(lib.details.len(), changed.len() - 1);
        assert!(lib.queued.is_empty() && lib.metadata.is_none());
        assert!(tx.send((old, Details::default())).is_err());
    }
    #[test]
    fn tags_and_sort_respect_filters() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let walls = crate::wallpaper::Engine::default().catalogue(&root, &[]);
        let mut cfg = Config {
            favorites: vec!["moon".into(), "city".into()],
            ..Default::default()
        };
        cfg.studio.tags.insert("moon".into(), vec!["Night".into()]);
        cfg.studio.remember("city");
        cfg.studio.order = Order::Recent;
        let mut lib = Library::default();
        assert_eq!(walls[lib.listing(&walls, &cfg, 3, 0, "")[0]].id, "city");
        assert_eq!(
            walls[lib.listing(&walls, &cfg, 3, 0, " night ")[0]].id,
            "moon"
        );
        assert!(lib.listing(&walls, &cfg, 3, 1, "night").is_empty());
        Ok(())
    }
}
