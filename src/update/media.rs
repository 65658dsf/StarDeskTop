//! Default media is optional. Only fetch fixed, hash-pinned paths and never
//! replace an existing file (including a user's edits to a default wallpaper).
use super::*;
use windows::{
    core::HSTRING,
    Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH},
};

#[derive(Deserialize)]
struct Catalog {
    folder: String,
    revision: String,
    files: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    path: String,
    size: u64,
    sha256: String,
}

impl Catalog {
    fn open(&self, asset: &Asset, route: Route) -> Result<net::Response> {
        match route {
            Route::Mainland => {
                let path = format!("{}/{}/{}", FOLDERS[0], self.folder, asset.path);
                let name = asset.path.rsplit('/').next().unwrap();
                open_mirror(&path, name, 15000)?.context("默认壁纸尚未同步")
            }
            Route::GitHub => {
                let path = format!("/{REPO}/{}/ui/{}", self.revision, asset.path);
                net::request("raw.githubusercontent.com", &path, None, 15000)
            }
        }
    }
}

fn save(input: impl Read, target: &Path, asset: &Asset) -> Result<()> {
    let dir = target.parent().context("目标文件夹无效")?;
    fs::create_dir_all(dir)?;
    let path = dir.join(format!(
        ".{:032x}.part",
        windows::core::GUID::new()?.to_u128()
    ));
    let mut file = File::create_new(&path)?;
    let partial = Partial(path);
    let result = (|| -> Result<()> {
        let mut src = input.take(asset.size + 1);
        let hash = net::sha256()?;
        let mut buf = vec![0; 65536];
        let mut size = 0;
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            file.write_all(&buf[..n])?;
            hash.update(&buf[..n])?;
        }
        ensure!(
            size == asset.size && hash.finish()?.eq_ignore_ascii_case(&asset.sha256),
            "默认壁纸校验失败"
        );
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    result?;
    // No MOVEFILE_REPLACE_EXISTING, even if another instance finished first.
    unsafe {
        MoveFileExW(
            &HSTRING::from(partial.0.as_os_str()),
            &HSTRING::from(target.as_os_str()),
            MOVEFILE_WRITE_THROUGH,
        )?;
    }
    Ok(())
}

/// The marker lives outside Default so deleting that whole folder is respected.
pub fn first_use(root: &Path) -> bool {
    let Some(folder) = root.parent() else {
        return false;
    };
    let marker = folder.join(".defaults-initialized");
    if marker.exists() || fs::create_dir_all(folder).is_err() {
        return false;
    }
    File::create_new(marker).is_ok() && !root.exists()
}

pub fn download(root: &Path, source: UpdateSource, mut on_file: impl FnMut()) -> Result<usize> {
    let catalog: Catalog = serde_json::from_str(stardesk_core::MEDIA)?;
    let mut routes = match source {
        UpdateSource::Auto => vec![Route::Mainland, Route::GitHub],
        UpdateSource::Mainland => vec![Route::Mainland],
        UpdateSource::GitHub => vec![Route::GitHub],
    };
    let mut added = 0;
    for item in &catalog.files {
        let target = root.join(&item.path);
        if target.is_file() {
            continue;
        }
        // Stop after the first fully failed file so an offline installation
        // doesn't have to wait for seven rounds of timeouts.
        let mut last = None;
        for (index, route) in routes.iter().enumerate() {
            match catalog
                .open(item, *route)
                .and_then(|input| save(input, &target, item))
            {
                Ok(()) => {
                    routes.swap(0, index);
                    added += 1;
                    on_file();
                    last = None;
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        if let Some(e) = last {
            return Err(e);
        }
    }
    Ok(added)
}

pub fn installer() -> Result<()> {
    let root = std::env::current_exe()?
        .with_file_name("Wallpapers")
        .join("Default");
    if first_use(&root) {
        download(&root, UpdateSource::Auto, || {})?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "downloads and verifies all default assets from the public mirror"]
    fn live_default_media() -> Result<()> {
        let dir = crate::config::data_dir()?.join("live-media");
        let root = dir.join("Default");
        assert!(first_use(&root));
        assert_eq!(download(&root, UpdateSource::Mainland, || {})?, 7);
        assert_eq!(stardesk_core::defaults(&root).count(), 6);
        assert_eq!(download(&root, UpdateSource::Mainland, || {})?, 0);
        assert!(!first_use(&root));
        Ok(())
    }

    #[test]
    fn deleted_defaults_stay_deleted_and_user_changes_survive() -> Result<()> {
        let dir = crate::config::data_dir()?.join("media-user");
        let root = dir.join("Default");
        assert!(first_use(&root));
        let catalog: Catalog = serde_json::from_str(stardesk_core::MEDIA)?;
        for item in &catalog.files {
            let target = root.join(&item.path);
            let file = File::open(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("ui")
                    .join(&item.path),
            )?;
            save(file, &target, item)?;
            assert_eq!(fs::metadata(&target)?.len(), item.size);
        }
        assert_eq!(stardesk_core::defaults(&root).count(), 6);
        let asset = &catalog.files[0];
        let target = root.join(&asset.path);
        fs::write(&target, b"personal")?;
        assert!(save(
            File::open(Path::new("ui").join(&asset.path))?,
            &target,
            asset
        )
        .is_err());
        assert_eq!(fs::read(&target)?, b"personal");
        fs::remove_file(&target)?;
        assert!(save(&b"partial"[..], &target, asset).is_err());
        assert!(!target.exists());
        fs::remove_dir_all(&root)?;
        assert!(!first_use(&root));
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
