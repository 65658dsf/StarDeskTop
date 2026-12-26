//! Managed imports. Copy into a private staging directory on the destination
//! volume and publish only a complete, validated file or project.
use crate::{
    mpkg,
    wallpaper::{self, Wall},
    Config,
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Seek, SeekFrom},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::mpsc,
};
use windows::{
    core::HSTRING,
    Win32::{Graphics::Direct3D11::ID3D11Device, Storage::FileSystem::*, System::Com::*},
};

pub fn folder(data: &Path) -> Result<PathBuf> {
    if cfg!(test) {
        return Ok(data.join("Wallpapers"));
    }
    Ok(std::env::current_exe()?
        .parent()
        .context("找不到程序目录")?
        .join("Wallpapers"))
}

pub struct Copy {
    source: PathBuf,
    original_id: String,
    pub path: PathBuf,
    pub wall: Wall,
}
impl Copy {
    pub fn register(&self, cfg: &mut Config) -> bool {
        let source = wallpaper::key(&self.source);
        let path = wallpaper::key(&self.path);
        let existing = cfg.imports.iter().any(|p| wallpaper::key(p) == path);
        if source != path {
            if cfg.imports.iter().any(|p| wallpaper::key(p) == source) {
                for id in &mut cfg.favorites {
                    if *id == self.original_id {
                        *id = self.wall.id.clone();
                    }
                }
                if cfg.current.as_ref() == Some(&self.original_id) {
                    cfg.current = Some(self.wall.id.clone());
                }
            }
            cfg.imports.retain(|p| wallpaper::key(p) != source);
        }
        if !existing {
            cfg.imports.push(self.path.clone());
        }
        !existing
    }
}

pub type Batch = Vec<Result<Copy>>;
pub fn start(
    root: PathBuf,
    files: Vec<PathBuf>,
    hwnd: usize,
    device: ID3D11Device,
) -> Result<mpsc::Receiver<Batch>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("Wallpaper import".into())
        .spawn(move || {
            let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
            let mut seen = BTreeSet::new();
            let results = files
                .into_iter()
                .filter(|p| seen.insert(wallpaper::key(p)))
                .map(|p| {
                    store(&root, &p, initialized.then_some(&device)).with_context(|| {
                        format!(
                            "无法保存 {}",
                            p.file_name().unwrap_or_default().to_string_lossy()
                        )
                    })
                })
                .collect();
            if initialized {
                unsafe {
                    CoUninitialize();
                }
            }
            if tx.send(results).is_ok() {
                crate::wake(hwnd);
            }
        })?;
    Ok(rx)
}

fn direct(path: &Path) -> Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0,
        "无法复制链接或重定向目录"
    );
    Ok(m)
}

fn collect_files(dir: &Path, files: &mut BTreeSet<PathBuf>, depth: u8) -> Result<()> {
    ensure!(depth < 64, "项目目录嵌套过深");
    for child in fs::read_dir(dir)? {
        let path = child?.path();
        let meta = direct(&path)?;
        if meta.is_dir() {
            collect_files(&path, files, depth + 1)?;
        } else if meta.is_file() {
            files.insert(path);
        }
    }
    Ok(())
}
fn same_content(left: &Path, right: &Path) -> Result<bool> {
    if !right.is_file() || fs::metadata(left)?.len() != direct(right)?.len() {
        return Ok(false);
    }
    let mut a = fs::File::open(left)?;
    let mut b = fs::File::open(right)?;
    let (mut buf, mut check) = (vec![0; 65536], vec![0; 65536]);
    loop {
        let n = a.read(&mut buf)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut check[..n])?;
        if buf[..n] != check[..n] {
            return Ok(false);
        }
    }
}

struct Staging(PathBuf);
impl Staging {
    fn create(root: &Path) -> Result<Self> {
        let temp = root.join(format!(
            ".import-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&temp).context("无法写入 Wallpapers 文件夹")?;
        Ok(Self(temp))
    }
}
impl Drop for Staging {
    fn drop(&mut self) {
        // Only the fresh directory created by store(), never the user's source.
        let _ = fs::remove_dir_all(&self.0);
    }
}
// Publish a regular video project. Use only the parser's whitelisted extensions
// and fixed file names, never archive paths. Stream the original video bytes
// (including audio), without creating either a raw-frame dump or a transcode.
fn unpack(wall: &Wall, dir: &Path) -> Result<()> {
    let package = mpkg::read(&wall.file)?;
    let mut input = fs::File::open(&wall.file)?;
    let mut extract = |member: mpkg::Member, name: &str| -> Result<()> {
        input.seek(SeekFrom::Start(member.offset))?;
        let mut source = (&mut input).take(member.len);
        let mut out = fs::File::create_new(dir.join(name))?;
        let count = std::io::copy(&mut source, &mut out)?;
        ensure!(count == member.len, "壁纸包不完整");
        out.sync_all()?;
        Ok(())
    };
    let file = format!("wallpaper.{}", package.video_ext);
    extract(package.video, &file)?;
    let mut meta = serde_json::json!({"type":"video","title":wall.title,"file":file});
    if let Some(cover) = wall.preview.as_ref().filter(|p| *p != &wall.file) {
        let name = format!("preview.{}", wallpaper::extension(cover));
        ensure!(direct(cover)?.is_file(), "项目封面不可用");
        fs::copy(cover, dir.join(&name))?;
        meta["preview"] = name.into();
    } else if let (Some(member), Some(ext)) = (package.preview, package.preview_ext) {
        let name = format!("preview.{ext}");
        extract(member, &name)?;
        meta["preview"] = name.into();
    }
    fs::write(dir.join("project.json"), serde_json::to_vec_pretty(&meta)?)?;
    Ok(())
}

fn check_video(device: &ID3D11Device, file: &Path) -> Result<()> {
    // Test the unpacked file itself, before making the directory visible.
    let mut decoder = crate::video::Decoder::open(device, file, None)?;
    let context = unsafe { device.GetImmediateContext()? };
    for _ in 0..32 {
        match decoder.advance(&context, None)? {
            crate::video::Update::Frame(_) => return Ok(()),
            crate::video::Update::End => break,
            crate::video::Update::Wait(_) => {}
        }
    }
    bail!("视频没有可解码的画面")
}
fn store(root: &Path, selected: &Path, device: Option<&ID3D11Device>) -> Result<Copy> {
    let original = wallpaper::load(selected, "import")?;
    let source = original.project.as_deref().unwrap_or(selected);
    fs::create_dir_all(root).context("无法创建 Wallpapers，请将程序放在可写目录")?;
    let dest = root.canonicalize()?;
    let package = mpkg::is_package(&original.file);
    if !package && source.canonicalize()?.starts_with(&dest) {
        return Ok(Copy {
            source: selected.into(),
            original_id: original.id.clone(),
            path: source.into(),
            wall: original,
        });
    }
    let original_parent = source.parent().context("找不到原目录")?;
    let project = package || original.project.is_some();
    let extracted = if package {
        ensure!(direct(&original.file)?.is_file(), "找不到壁纸包");
        let stage = Staging::create(root)?;
        unpack(&original, &stage.0).context("无法解包 MPKG，请检查文件及可用空间")?;
        let video = wallpaper::load(&stage.0.join("project.json"), "import")?;
        check_video(device.context("无法初始化解码器")?, &video.file)
            .context("无法解码包内视频")?;
        Some(stage)
    } else {
        None
    };
    let parent = extracted
        .as_ref()
        .map_or(original_parent, |stage| stage.0.as_path());
    let mut files = BTreeSet::new();
    if package {
        collect_files(parent, &mut files, 0)?;
    } else {
        files.insert(source.to_owned());
    }
    if project && !package {
        // Packed scenes and media projects need only their referenced files.
        // Loose scenes/web projects can have arbitrary relative dependencies.
        if original.kind == "web"
            || (original.kind == "scene" && wallpaper::extension(&original.file) == "json")
        {
            let base = parent.canonicalize()?;
            ensure!(
                base.parent().is_some() && !dest.starts_with(&base),
                "请将项目放在独立目录，避免循环复制"
            );
            collect_files(parent, &mut files, 0)?;
        } else {
            files.insert(original.file.clone());
            files.extend(original.preview.iter().cloned());
        }
    }
    let name = if original.project.is_some() {
        original_parent.file_name()
    } else {
        source.file_stem()
    }
    .context("缺少壁纸名称")?
    .to_string_lossy();
    let ext = if project {
        String::new()
    } else {
        format!(
            ".{}",
            source.extension().unwrap_or_default().to_string_lossy()
        )
    };
    let mut manifest = Vec::with_capacity(files.len());
    for file in &files {
        ensure!(direct(file)?.is_file(), "缺少项目文件");
        manifest.push((file, file.strip_prefix(parent)?));
    }
    let entry = if package {
        std::ffi::OsStr::new("project.json")
    } else {
        source.file_name().context("无效文件名")?
    };
    for i in 1..=10000 {
        let suffix = if i == 1 {
            String::new()
        } else {
            format!(" ({i})")
        };
        let target = root.join(format!("{name}{suffix}{ext}"));
        let path = if project {
            target.join(entry)
        } else {
            target.clone()
        };
        if target.try_exists()? {
            if project != target.is_dir() || !target.canonicalize()?.starts_with(&dest) {
                continue;
            }
            let mut same = true;
            for (file, relative) in &manifest {
                let other = if project {
                    target.join(relative)
                } else {
                    target.clone()
                };
                if !same_content(file, &other)? {
                    same = false;
                    break;
                }
            }
            if !same {
                continue;
            }
        } else {
            let copied;
            let stage = if let Some(stage) = &extracted {
                stage
            } else {
                copied = Staging::create(root)?;
                for (file, relative) in &manifest {
                    let to = copied.0.join(relative);
                    if let Some(dir) = to.parent() {
                        fs::create_dir_all(dir)?;
                    }
                    fs::copy(file, &to).context("复制失败，请检查可用磁盘空间和目录权限")?;
                }
                &copied
            };
            let staged = stage.0.join(entry);
            wallpaper::load(&staged, "import")?;
            let from = if project { &stage.0 } else { &staged };
            // No REPLACE_EXISTING: another import must never clobber this name.
            unsafe {
                MoveFileExW(
                    &HSTRING::from(from.as_os_str()),
                    &HSTRING::from(target.as_os_str()),
                    MOVEFILE_WRITE_THROUGH,
                )?;
            }
        }
        let wall = wallpaper::load(&path, "import")?;
        return Ok(Copy {
            source: selected.into(),
            original_id: original.id,
            path,
            wall,
        });
    }
    bail!("同名壁纸过多，请重命名后导入")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copy_reuse_collision_and_project_assets() -> Result<()> {
        let path = std::env::temp_dir().join(format!(
            "StarDesk-Imports-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&path)?;
        let base = Staging(path);
        let root = base.0.join("Wallpapers");
        let origin = base.0.join("示例.mp4");
        fs::write(&origin, b"old")?;
        let a = store(&root, &origin, None)?;
        let mut cfg = Config {
            imports: vec![origin.clone()],
            favorites: vec![wallpaper::key(&origin)],
            current: Some(wallpaper::key(&origin)),
            ..Config::default()
        };
        ensure!(a.register(&mut cfg) && cfg.imports == [a.path.clone()]);
        ensure!(cfg.current == Some(a.wall.id.clone()) && cfg.favorites == [a.wall.id.clone()]);
        ensure!(!store(&root, &origin, None)?.register(&mut cfg));
        ensure!(store(&root, &a.path, None)?.path == a.path);
        fs::write(&origin, b"new")?;
        let b = store(&root, &origin, None)?;
        ensure!(b.path != a.path && fs::read(&a.path)? == b"old");
        ensure!(fs::read(&origin)? == b"new" && fs::read(&b.path)? == b"new");
        let source = base.0.join("资源");
        fs::create_dir_all(source.join("clip"))?;
        fs::write(source.join("cover.jpg"), b"cover")?;
        fs::write(source.join("clip/main.mp4"), b"video")?;
        fs::write(source.join("other.txt"), b"unrelated")?;
        let meta = source.join("project.json");
        fs::write(
            &meta,
            r#"{"type":"video","file":"clip/main.mp4","preview":"cover.jpg"}"#,
        )?;
        let project = store(&root, &meta, None)?;
        fs::rename(&source, base.0.join("已移动"))?;
        let wall = wallpaper::load(&project.path, "import")?;
        ensure!(fs::read(&wall.file)? == b"video" && fs::read(wall.preview.unwrap())? == b"cover");
        ensure!(!project.path.with_file_name("other.txt").exists());
        Ok(())
    }
}
