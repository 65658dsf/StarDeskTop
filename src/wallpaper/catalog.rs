//! A single worker owns the workshop index. Requests are coalesced. A
//! generation check prevents an older scan from undoing an import or removal.
use super::*;
use std::sync::mpsc;
use std::time::SystemTime;

#[derive(Default)]
pub(super) struct ProjectIndex {
    entries: HashMap<PathBuf, Cached>,
    round: u64,
}
struct Cached {
    stamp: (SystemTime, u64),
    wall: Wall,
    seen: u64,
}
impl ProjectIndex {
    pub(super) fn get(&mut self, path: &Path) -> Option<Wall> {
        let meta = path.metadata().ok()?;
        let stamp = (meta.modified().ok()?, meta.len());
        if let Some(hit) = self.entries.get_mut(path) {
            if hit.stamp == stamp
                && hit.wall.file.is_file()
                && hit.wall.preview.as_ref().is_none_or(|p| p.is_file())
            {
                hit.seen = self.round;
                return Some(hit.wall.clone());
            }
        }
        let wall = project(path, "workshop").ok()?;
        self.entries.insert(
            path.to_path_buf(),
            Cached {
                stamp,
                wall: wall.clone(),
                seen: self.round,
            },
        );
        Some(wall)
    }
}
struct Job {
    generation: u64,
    imports: Vec<PathBuf>,
    extension: bool,
    force: bool,
}
struct ResultSet {
    generation: u64,
    engine: Engine,
    walls: Option<Vec<Wall>>,
}
pub struct Catalog {
    requests: mpsc::Sender<Job>,
    results: mpsc::Receiver<ResultSet>,
    generation: u64,
    pub busy: bool,
}
impl Catalog {
    pub fn new(hwnd: usize, defaults: PathBuf) -> Self {
        let (requests, work) = mpsc::channel::<Job>();
        let (send, results) = mpsc::channel();
        std::thread::spawn(move || {
            let mut index = ProjectIndex::default();
            let mut last = Engine::default();
            while let Ok(mut job) = work.recv() {
                while let Ok(new) = work.try_recv() {
                    job = new;
                }
                let engine = if job.extension {
                    Engine::find()
                } else {
                    Engine::default()
                };
                let changed = engine.current != last.current
                    || engine.running != last.running
                    || engine.installed != last.installed
                    || engine.libraries != last.libraries;
                let walls = if job.force || changed {
                    index.round = index.round.wrapping_add(1);
                    let walls = engine.scan(&defaults, &job.imports, &mut index);
                    index.entries.retain(|_, v| v.seen == index.round);
                    Some(walls)
                } else {
                    None
                };
                last = engine.clone();
                if send
                    .send(ResultSet {
                        generation: job.generation,
                        engine,
                        walls,
                    })
                    .is_err()
                {
                    break;
                }
                crate::wake(hwnd);
            }
        });
        Self {
            requests,
            results,
            generation: 0,
            busy: false,
        }
    }
    pub fn request(&mut self, cfg: &crate::Config, force: bool) {
        if !force && self.busy {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.busy = self
            .requests
            .send(Job {
                generation: self.generation,
                imports: cfg.imports.clone(),
                extension: cfg.extension && !cfg!(test),
                force,
            })
            .is_ok();
    }
    pub fn collect(&mut self) -> Option<(Engine, Vec<Wall>)> {
        loop {
            match self.results.try_recv() {
                Ok(result) if result.generation == self.generation => {
                    self.busy = false;
                    return result.walls.map(|walls| (result.engine, walls));
                }
                Ok(_) => continue,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.busy = false;
                    return None;
                }
            }
        }
    }
}

/// Download completions only affect the six defaults. Never walk Steam folders
/// or reparse the user's projects from the event loop.
pub fn refresh_defaults(walls: &mut Vec<Wall>, root: &Path) {
    walls.retain(|w| w.source != "builtin");
    let at = walls.iter().take_while(|w| w.source == "import").count();
    walls.splice(at..at, defaults(root));
}
pub(super) fn defaults(root: &Path) -> impl Iterator<Item = Wall> + '_ {
    stardesk_core::defaults(root).filter_map(|asset| {
        let mut w = load(&asset.path, "builtin").ok()?;
        w.id = asset.id.into();
        w.title = asset.title.into();
        w.preview = asset.preview;
        Some(w)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Manual comparison with the same project inventory and IO conditions,
    /// so filesystem and antivirus differences do not decide a test assertion.
    #[test]
    #[ignore = "builds a temporary library with a thousand simulated subscriptions"]
    fn benchmark_cached_catalogue() -> Result<()> {
        use std::time::Instant;
        let root = crate::config::data_dir()?.join("bench-library");
        fs::create_dir(&root)?;
        let engine = Engine {
            installed: Some(root.join("engine.exe")),
            ..Default::default()
        };
        let mut previous = 0;
        for n in [100, 500, 1000] {
            for i in previous..n {
                let dir = root.join("projects/myprojects").join(i.to_string());
                fs::create_dir_all(&dir)?;
                fs::write(
                    dir.join("project.json"),
                    r#"{"type":"video","title":"Example","file":"clip.mp4","preview":"cover.jpg"}"#,
                )?;
                fs::write(dir.join("clip.mp4"), [])?;
                fs::write(dir.join("cover.jpg"), [])?;
            }
            previous = n;
            let mut index = ProjectIndex::default();
            let mut reference = Vec::new();
            let mut cached = Vec::new();
            let defaults = root.join("Default");
            let start = Instant::now();
            let warm = engine.scan(&defaults, &[], &mut index);
            let cold = start.elapsed();
            assert_eq!(warm.iter().filter(|w| w.source == "workshop").count(), n);
            for _ in 0..5 {
                let start = Instant::now();
                let a = engine.catalogue(&defaults, &[]);
                reference.push(start.elapsed());
                let start = Instant::now();
                let b = engine.scan(&defaults, &[], &mut index);
                cached.push(start.elapsed());
                assert!(a.iter().map(|w| &w.id).eq(b.iter().map(|w| &w.id)));
            }
            reference.sort();
            cached.sort();
            println!(
                "projects={n} first={cold:?} median uncached={:?} cached={:?}",
                reference[2], cached[2]
            );
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn edited_or_missing_projects_invalidate_cached_items() -> Result<()> {
        let dir = crate::config::data_dir()?.join("catalog-project");
        fs::create_dir_all(&dir)?;
        let path = dir.join("project.json");
        fs::write(dir.join("a.jpg"), [])?;
        fs::write(&path, r#"{"type":"image","title":"old","file":"a.jpg"}"#)?;
        let mut cache = ProjectIndex::default();
        assert_eq!(cache.get(&path).unwrap().title, "old");
        assert_eq!(cache.get(&path).unwrap().title, "old");
        fs::write(
            &path,
            r#"{"type":"image","title":"new title","file":"a.jpg"}"#,
        )?;
        assert_eq!(cache.get(&path).unwrap().title, "new title");
        fs::remove_file(dir.join("a.jpg"))?;
        assert!(cache.get(&path).is_none());
        Ok(())
    }
    #[test]
    fn defaults_merge_without_losing_imports_or_subscriptions() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let mut walls = vec![
            load(&root.join("images/moon.png"), "import")?,
            load(&root.join("images/city.png"), "workshop")?,
        ];
        for _ in 0..3 {
            refresh_defaults(&mut walls, &root);
        }
        assert_eq!(walls.len(), 8);
        assert_eq!(walls[0].source, "import");
        assert_eq!(walls[7].source, "workshop");
        Ok(())
    }
}
