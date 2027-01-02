//! A record is one DPAPI-protected file under the current user's data directory.
//! Only its random id, copy time and favorite flag are needed for housekeeping.
//! Data never enters settings.json, backups, the log or the wallpaper cache.
use super::{
    system::{self, Content},
    *,
};
use crate::{config, gpu::Pixels};
use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::Win32::Security::Cryptography::*;

const LIMIT: usize = 100;
const SPACE: u64 = 128 * 1024 * 1024;
const MAX_RAW: usize = frame::MAX_PIXELS as usize * 4 + 8;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )?;
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_owned();
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(result)
    }
}

fn encode(item: &Content) -> Result<Vec<u8>> {
    let (w, h, bytes) = match item {
        Content::Image(img) => (img.w, img.h, img.bytes.as_slice()),
        Content::Text(text) => (0, 0, text.as_bytes()),
    };
    ensure!(bytes.len() <= MAX_RAW - 8);
    let mut buffer = Vec::with_capacity(bytes.len() + 8);
    buffer.extend(w.to_le_bytes());
    buffer.extend(h.to_le_bytes());
    buffer.extend(bytes);
    let compressed = lz4_flex::block::compress_prepend_size(&buffer);
    drop(buffer);
    ensure!(compressed.len() as u64 <= SPACE, "图片超出剪贴板历史容量");
    protect(&compressed, true)
}
pub fn load(path: &Path) -> Result<Content> {
    ensure!(fs::metadata(path)?.len() <= SPACE + 1024 * 1024, "记录过大");
    let compressed = protect(&fs::read(path)?, false)?;
    ensure!(
        compressed.len() >= 4
            && (u32::from_le_bytes(compressed[..4].try_into()?) as usize) <= MAX_RAW
    );
    let mut bytes = lz4_flex::block::decompress_size_prepended(&compressed)?;
    ensure!(bytes.len() >= 8, "记录不完整");
    let w = u32::from_le_bytes(bytes[..4].try_into()?);
    let h = u32::from_le_bytes(bytes[4..8].try_into()?);
    bytes.drain(..8);
    if (w, h) == (0, 0) {
        return Ok(Content::Text(String::from_utf8(bytes)?));
    }
    ensure!(
        w > 0
            && h > 0
            && u64::from(w) * u64::from(h) == bytes.len() as u64 / 4
            && bytes.len().is_multiple_of(4)
    );
    Ok(Content::Image(Pixels { w, h, bytes }))
}

pub struct Preview {
    pub label: String,
    pub thumb: Option<Pixels>,
    hash: u64,
}
impl Preview {
    fn new(content: &Content) -> Self {
        let mut hash = DefaultHasher::new();
        let (label, thumb) = match content {
            Content::Text(text) => {
                text.hash(&mut hash);
                (
                    text.chars()
                        .take(160)
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .collect(),
                    None,
                )
            }
            Content::Image(p) => {
                (p.w, p.h).hash(&mut hash);
                // CF_BITMAP and WinRT may differ in the unused alpha byte.
                for pixel in p.bytes.as_chunks::<4>().0 {
                    hash.write(&pixel[..3]);
                }
                let ratio = (144. / p.w as f32).min(92. / p.h as f32).min(1.);
                let w = ((p.w as f32 * ratio) as u32).max(1);
                let h = ((p.h as f32 * ratio) as u32).max(1);
                let mut bytes = Vec::with_capacity((w * h * 4) as usize);
                for y in 0..h {
                    for x in 0..w {
                        let i = (((u64::from(y) * u64::from(p.h) / u64::from(h)) * u64::from(p.w)
                            + u64::from(x) * u64::from(p.w) / u64::from(w))
                            * 4) as usize;
                        bytes.extend_from_slice(&p.bytes[i..i + 4]);
                    }
                }
                (
                    format!("图片  {} × {}", p.w, p.h),
                    Some(Pixels { w, h, bytes }),
                )
            }
        };
        Self {
            label,
            thumb,
            hash: hash.finish(),
        }
    }
}

#[derive(Clone)]
pub struct Entry {
    pub id: u128,
    pub at: u64,
    pub favorite: bool,
    pub preview: Arc<Preview>,
    bytes: u64,
}
impl Entry {
    pub fn path(&self, dir: &Path) -> PathBuf {
        dir.join(format!(
            "{:032x}-{}-{}.clip",
            self.id,
            self.at,
            u8::from(self.favorite)
        ))
    }
    fn parse(path: &Path) -> Option<(u128, u64, bool)> {
        if path.extension()? != "clip" {
            return None;
        }
        let mut parts = path.file_stem()?.to_str()?.split('-');
        let id = u128::from_str_radix(parts.next()?, 16).ok()?;
        let at = parts.next()?.parse().ok()?;
        let favorite = match parts.next()? {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        (parts.next().is_none()).then_some((id, at, favorite))
    }
}
#[derive(Default)]
struct Store {
    dir: PathBuf,
    items: Vec<Entry>,
    minutes: u32,
}
impl Store {
    fn sort(&mut self) {
        self.items
            .sort_by_key(|e| std::cmp::Reverse((e.favorite, e.at)));
    }
    fn expired(&self, at: u64, time: u64) -> bool {
        self.minutes != 0 && time.saturating_sub(at) >= u64::from(self.minutes) * 60_000
    }
    fn open(&mut self, time: u64) -> Result<()> {
        if !self.dir.try_exists()? {
            return Ok(());
        }
        let mut unreadable = 0;
        for file in fs::read_dir(&self.dir)? {
            let file = file?;
            if !file.file_type()?.is_file() {
                continue;
            }
            let path = file.path();
            let Some((id, at, favorite)) = Entry::parse(&path) else {
                continue;
            };
            if !favorite && self.expired(at, time) {
                fs::remove_file(path)?;
                continue;
            }
            match load(&path) {
                Ok(item) => self.items.push(Entry {
                    id,
                    at,
                    favorite,
                    bytes: file.metadata()?.len(),
                    preview: Arc::new(Preview::new(&item)),
                }),
                Err(_) => unreadable += 1,
            }
        }
        self.sort();
        ensure!(
            unreadable == 0,
            "有 {unreadable} 条剪贴板记录无法读取，已保留原文件"
        );
        Ok(())
    }
    fn rename(&mut self, i: usize, at: u64, favorite: bool) -> Result<()> {
        let mut item = self.items[i].clone();
        let from = item.path(&self.dir);
        item.at = at;
        item.favorite = favorite;
        let to = item.path(&self.dir);
        if from != to {
            fs::rename(from, to)?;
        }
        self.items.remove(i);
        self.items.insert(0, item);
        self.sort();
        Ok(())
    }
    fn remember(&mut self, item: Content, time: u64) -> Result<()> {
        self.merge(item, time, false)
    }
    fn merge(&mut self, item: Content, time: u64, favorite: bool) -> Result<()> {
        let preview = Arc::new(Preview::new(&item));
        if let Some(i) = self
            .items
            .iter()
            .position(|e| e.preview.hash == preview.hash)
        {
            let current = &self.items[i];
            return self.rename(i, time.max(current.at), favorite || current.favorite);
        }
        let data = encode(&item)?;
        let record = Entry {
            id: windows::core::GUID::new()?.to_u128(),
            at: time,
            favorite,
            preview,
            bytes: data.len() as u64,
        };
        fs::create_dir_all(&self.dir)?;
        config::atomic(&record.path(&self.dir), &data)?;
        self.items.insert(0, record);
        self.sort();
        Ok(())
    }
    fn import_windows(&mut self) -> Result<()> {
        let path = self.dir.join("windows-history.ids");
        let previous = if path.try_exists()? {
            ensure!(
                fs::metadata(&path)?.len() <= 1024 * 1024,
                "历史导入索引异常"
            );
            serde_json::from_slice(&protect(&fs::read(&path)?, false)?)?
        } else {
            import::Seen::new()
        };
        let seen = import::read(&previous, |content, at, favorite| {
            self.merge(content, at, favorite)
        })?;
        if seen != previous {
            fs::create_dir_all(&self.dir)?;
            config::atomic(&path, &protect(&serde_json::to_vec(&seen)?, true)?)?;
        }
        Ok(())
    }
    fn remove(&mut self, i: usize) -> Result<()> {
        fs::remove_file(self.items[i].path(&self.dir))?;
        self.items.remove(i);
        Ok(())
    }
    fn clean(&mut self, time: u64, all: bool) -> Result<bool> {
        let mut count = 0;
        let mut size = 0;
        let mut discard = vec![];
        for (i, e) in self.items.iter().enumerate() {
            if e.favorite {
                continue;
            }
            count += 1;
            size += e.bytes;
            if all || self.expired(e.at, time) || count > LIMIT || size > SPACE {
                discard.push(i);
            }
        }
        let changed = !discard.is_empty();
        for i in discard.into_iter().rev() {
            self.remove(i)?;
        }
        Ok(changed)
    }
    fn apply(&mut self, cmd: Command) -> Result<bool> {
        let time = now();
        let mut changed = false;
        match cmd {
            Command::Import(ref done) => {
                self.import_windows()
                    .context("未能完整导入，已保留 Windows 剪贴板历史设置")?;
                let _ = done.send(());
                changed = true;
            }
            Command::Read(seq) => {
                if let Some(item) = system::read(seq)? {
                    self.remember(item, time)?;
                    changed = true;
                }
            }
            Command::Star(id) | Command::Remove(id) | Command::Reuse(id) => {
                if let Some(i) = self.items.iter().position(|e| e.id == id) {
                    let item = &self.items[i];
                    if matches!(cmd, Command::Reuse(_)) {
                        self.rename(i, time, item.favorite)?;
                    } else if matches!(cmd, Command::Star(_)) {
                        self.rename(i, item.at, !item.favorite)?;
                    } else if !item.favorite {
                        self.remove(i)?;
                    }
                    changed = true;
                }
            }
            Command::Retention(minutes) => self.minutes = minutes,
            Command::Clean | Command::Tick | Command::Shutdown => {}
        }
        Ok(self.clean(time, matches!(cmd, Command::Clean))? || changed)
    }
}

pub enum Command {
    Import(mpsc::Sender<()>),
    Read(u32),
    Reuse(u128),
    Star(u128),
    Remove(u128),
    Clean,
    Retention(u32),
    Tick,
    Shutdown,
}
pub struct Worker {
    pub dir: PathBuf,
    pub commands: mpsc::Sender<Command>,
    pub replies: mpsc::Receiver<(Vec<Entry>, Option<String>)>,
    join: Option<thread::JoinHandle<()>>,
}
impl Worker {
    pub fn start(main: HWND, dir: PathBuf, minutes: u32) -> Result<Self> {
        let (commands, rx) = mpsc::channel();
        let (tx, replies) = mpsc::channel();
        let mut store = Store {
            dir: dir.clone(),
            minutes,
            items: Vec::new(),
        };
        let owner = main.0 as usize;
        let join = thread::Builder::new()
            .name("clipboard-history".into())
            .spawn(move || {
                let report = |store: &Store, error: Option<anyhow::Error>| {
                    let _ = tx.send((store.items.clone(), error.map(|e| format!("{e:#}"))));
                    crate::wake(owner);
                };
                let result = store.open(now()).and_then(|_| store.clean(now(), false));
                report(&store, result.err());
                loop {
                    let cmd = match rx.recv_timeout(Duration::from_secs(10)) {
                        Ok(Command::Shutdown) => break,
                        Ok(cmd) => cmd,
                        Err(mpsc::RecvTimeoutError::Timeout) => Command::Tick,
                        Err(_) => break,
                    };
                    match store.apply(cmd) {
                        Ok(false) => {}
                        result => report(&store, result.err()),
                    }
                }
            })?;
        Ok(Self {
            dir,
            commands,
            replies,
            join: Some(join),
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(worker) = self.join.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> Content {
        Content::Text(name.to_owned())
    }
    fn empty() -> Result<Store> {
        Ok(Store {
            dir: config::data_dir()?.join(format!(
                "history-{:032x}",
                windows::core::GUID::new()?.to_u128()
            )),
            ..Store::default()
        })
    }

    #[test]
    fn windows_pins_merge_before_expiry_and_never_downgrade_local_stars() -> Result<()> {
        let mut store = empty()?;
        store.minutes = 1;
        store.remember(sample("local"), 450)?;
        store.merge(sample("local"), 100, true)?;
        store.merge(sample("local"), 110, false)?;
        store.merge(sample("old"), 140, false)?;
        store.merge(sample("new"), 70_000, false)?;
        let image = |a| {
            Content::Image(Pixels {
                w: 1,
                h: 1,
                bytes: vec![1, 2, 3, a],
            })
        };
        store.merge(image(255), 260, true)?;
        store.merge(image(0), 370, false)?;
        store.clean(70_001, false)?;
        assert_eq!(store.items.len(), 3);
        assert!(store.items[0].favorite && store.items[1].favorite);
        assert_eq!(store.items[0].at, 450);
        assert_eq!(store.items[1].at, 370);
        assert_eq!(store.items[2].preview.label, "new");
        store.clean(u64::MAX, true)?;
        let mut reopened = Store {
            dir: store.dir,
            minutes: 1,
            ..Default::default()
        };
        reopened.open(u64::MAX)?;
        assert_eq!(reopened.items.len(), 2);
        assert!(reopened.items.iter().all(|e| e.favorite));
        Ok(())
    }
    #[test]
    fn favorites_are_persistent_deduplicated_and_exempt_from_cleanup() -> Result<()> {
        let mut store = empty()?;
        store.remember(sample("测试收藏 📌"), 100)?;
        let id = store.items[0].id;
        store.apply(Command::Star(id))?;
        store.remember(sample("第二条"), 200)?;
        store.remember(sample("测试收藏 📌"), 300)?;
        store.remember(sample("第三条"), 400)?;
        assert_eq!(store.items.len(), 3);
        assert!(store.items[0].favorite);
        assert_eq!(store.items[0].at, 300);
        assert_eq!(store.items[1].preview.label, "第三条");
        let path = store.items[0].path(&store.dir);
        assert!(!fs::read(&path)?.windows(6).any(|w| w == "测试".as_bytes()));
        let mut reopened = Store {
            dir: store.dir.clone(),
            minutes: 1,
            ..Store::default()
        };
        reopened.open(60_199)?;
        assert_eq!(reopened.items.len(), 3);
        assert!(reopened.clean(60_200, false)?);
        assert_eq!(reopened.items.len(), 2);
        assert_eq!(reopened.items[0].id, id);
        reopened.apply(Command::Clean)?;
        reopened.apply(Command::Remove(id))?;
        assert_eq!(reopened.items.len(), 1);
        assert!(path.is_file());
        reopened.apply(Command::Star(id))?;
        assert!(reopened.items.is_empty());
        assert_eq!(fs::read_dir(&store.dir)?.count(), 0);
        Ok(())
    }
    #[test]
    fn no_age_limit_and_capacity_skip_favorites() -> Result<()> {
        let mut store = empty()?;
        store.remember(sample("first"), 1)?;
        let id = store.items[0].id;
        store.apply(Command::Star(id))?;
        store.remember(sample("second"), 2)?;
        store.remember(sample("third"), 3)?;
        assert!(!store.clean(u64::MAX, false)?);
        let second = store.items[2].id;
        store.apply(Command::Reuse(second))?;
        assert_eq!(store.items[1].id, second);
        store.rename(1, 2, false)?;
        store.items[0].bytes = SPACE;
        store.items[1].bytes = SPACE;
        assert!(store.clean(u64::MAX, false)?);
        assert_eq!(store.items.len(), 2);
        assert_eq!(store.items[0].id, id);
        assert_eq!(store.items[1].preview.label, "third");
        store.apply(Command::Retention(1))?;
        assert_eq!(store.items.len(), 1);
        assert!(store.items[0].favorite);
        Ok(())
    }
    #[test]
    fn image_history_preserves_full_bitmap_and_uses_small_preview() -> Result<()> {
        let mut store = empty()?;
        let bytes = [63, 176, 240, 255].repeat(640 * 360);
        store.remember(
            Content::Image(Pixels {
                w: 640,
                h: 360,
                bytes: bytes.clone(),
            }),
            1,
        )?;
        let item = &store.items[0];
        let thumb = item.preview.thumb.as_ref().unwrap();
        assert_eq!((thumb.w, thumb.h), (144, 81));
        let Content::Image(saved) = load(&item.path(&store.dir))? else {
            panic!("missing image")
        };
        assert_eq!(saved.bytes, bytes);
        Ok(())
    }
}

#[cfg(test)]
#[test]
#[ignore = "Hidden Windows manager and clipboard popup, isolated data and synthetic clipboard entries"]
fn clipboard_panel_roundtrip() -> Result<()> {
    use crate::{desktop_test, gpu, Desk, Runtime};
    let _runtime = Runtime::new()?;
    let mut desk = Desk::new()?;
    println!("Clipboard fixtures in {}", desk.data.display());
    desk.open_tab(7)?;
    desk.studio_action("utility|watch")?;
    desk.studio_action("utility|snip")?;
    desk.studio_action("utility|gif")?;
    desk.studio_action("quality|3")?;
    desk.studio_action("retention")?;
    desk.panel.studio.input.text = "0".into();
    desk.submit()?;
    let options = config::Config::read(&desk.data)?.utilities;
    assert!(options.clipboard && options.snip && options.gif);
    assert_eq!(options.quality, config::Quality::Ultra);
    assert_eq!(options.retention_minutes, 0);
    desk.studio_action("retention")?;
    desk.panel.studio.input.text = "invalid".into();
    assert!(desk.submit().is_err());
    desk.panel.studio.input.text = "1440".into();
    desk.submit()?;
    assert_eq!(desk.cfg.utilities.retention_minutes, 1440);
    let dir = desk.data.join("fixtures");
    let mut store = Store {
        dir: dir.clone(),
        ..Store::default()
    };
    let time = now();
    store.remember(
        Content::Text("每周例会 · 周三 14:00".into()),
        time - 259_200_000,
    )?;
    store.apply(Command::Star(store.items[0].id))?;
    for i in 0..5 {
        store.remember(
            Content::Text(format!("待办事项 {}", i + 1)),
            time - 600_000 + i,
        )?;
    }
    let g = &desk.gpu;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/images/wind.png");
    let image = gpu::pixels(&g.wic, &gpu::decoder(&g.wic, &path)?, 0, 1280)?;
    store.remember(Content::Image(image), time - 300_000)?;
    store.remember(
        Content::Text("https://github.com/65658dsf/StarDeskTop".into()),
        time,
    )?;
    let owner = desk.main.hwnd;
    let clip = &mut desk.utilities.clipboard;
    clip.worker = Some(Worker::start(owner, dir, 1440)?);
    let wait = |c: &mut Clipboard| -> Result<()> {
        let (items, e) = c
            .worker
            .as_ref()
            .unwrap()
            .replies
            .recv_timeout(Duration::from_secs(5))?;
        ensure!(e.is_none(), "{e:?}");
        c.items = items;
        Ok(())
    };
    wait(clip)?;
    assert_eq!(clip.items.len(), 8);
    assert!(clip.items[0].favorite);
    clip.toggle(g, true)?;
    let panel = clip.panel.as_mut().unwrap();
    panel.target = owner;
    let h = panel.window.screen.hwnd;
    let hit = |x: i32, y: i32| unsafe {
        let scale = GetDpiForWindow(h) as f32 / 96.;
        let mut pt = POINT {
            x: (x as f32 * scale).round() as i32,
            y: (y as f32 * scale).round() as i32,
        };
        assert!(ClientToScreen(h, &mut pt).as_bool());
        let pos = (pt.x & 0xffff) | (pt.y << 16);
        SendMessageW(h, WM_NCHITTEST, None, Some(LPARAM(pos as isize))).0 as u32
    };
    assert_eq!(hit(55, 29), HTCAPTION);
    assert_eq!(hit(195, 29), HTCAPTION);
    assert_eq!(hit(270, 29), HTCLIENT);
    assert_eq!(hit(351, 29), HTCLIENT);
    assert_eq!(hit(70, 80), HTCLIENT);
    assert_eq!(hit(307, 85), HTCLIENT);
    assert_eq!(hit(341, 85), HTCLIENT);
    panel.render(&mut desk.gpu, &clip.items, true, false)?;
    let tex = panel.window.screen.texture()?;
    desktop_test::save_png(
        &desk.data.join("clipboard.png"),
        desk.gpu.readback(&tex, 0)?,
    )?;
    clip.key(owner, VK_END, false)?;
    assert!(clip.panel.as_ref().unwrap().offset > 0);
    clip.key(owner, VK_HOME, false)?;
    clip.event(owner, "down", [307., TOP + ROW + 25.], 0)?;
    wait(clip)?;
    assert!(clip.items[..2].iter().all(|e| e.favorite));
    for _ in 0..2 {
        clip.event(owner, "down", [250., 30.], 0)?;
    }
    wait(clip)?;
    assert_eq!(clip.items.len(), 2);
    let panel = clip.panel.as_ref().unwrap();
    panel.sync_drag_area(&clip.items)?;
    assert_eq!(hit(270, 29), HTCAPTION);
    assert_eq!(hit(120, 80), HTCLIENT);
    panel.sync_drag_area(&[])?;
    assert_eq!(hit(150, 230), HTCAPTION);
    assert_eq!(hit(351, 29), HTCLIENT);
    clip.key(owner, VK_ESCAPE, false)?;
    assert!(clip.panel.is_none());
    desk.studio_action("utility|watch")?;
    desk.studio_action("utility|snip")?;
    Ok(())
}
