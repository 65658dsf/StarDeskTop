//! Automatic downloads are a one-time decision per wallpaper library.
//! The manual "fill missing defaults" action bypasses this gate.
use std::{fs, path::Path};

const MARKER: &str = ".defaults-initialized";
const FORMATS: &[&str] = &[
    "mp4", "mov", "webm", "m4v", "ogv", "mpkg", "mkv", "avi", "jpg", "jpeg", "png", "webp", "bmp",
    "avif", "gif", "heic", "tiff", "tif", "html", "htm", "pkg",
];

/// Claim the decision before any requests. A skipped or failed download must
/// not turn into an automatic retry when the next process opens the library.
pub fn claim(folder: &Path, skip: bool) -> bool {
    if folder.join(MARKER).exists()
        || fs::create_dir_all(folder).is_err()
        || fs::File::create_new(folder.join(MARKER)).is_err()
    {
        return false;
    }
    !skip && matches!(has_wallpapers(folder), Ok(false))
}

fn has_wallpapers(folder: &Path) -> std::io::Result<bool> {
    // Only inspect the library, never walk a user's entire installation tree.
    // A subdirectory can be an imported project or deliberately emptied defaults.
    for item in fs::read_dir(folder)? {
        let item = item?;
        let kind = item.file_type()?;
        if !kind.is_file() {
            return Ok(true);
        }
        let path = item.path();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if FORMATS.contains(&ext.as_str()) || item.file_name().eq_ignore_ascii_case("project.json")
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_fresh_empty_library_can_download_once() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!(
            "stardesk-defaults-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root)?;
        let clean = root.join("empty");
        fs::create_dir(&clean)?;
        fs::write(clean.join(".DS_Store"), b"")?;
        assert!(claim(&clean, false));
        assert!(!claim(&clean, false));

        let update = root.join("deleted-entire-library");
        assert!(!claim(&update, true));
        assert!(!claim(&update, false));
        assert!(!update.join("Default").exists());
        for (i, name) in [
            "Default",
            "Imports",
            "my project",
            "旅行.MP4",
            "city.PNG",
            "project.json",
        ]
        .iter()
        .enumerate()
        {
            let folder = root.join(i.to_string());
            fs::create_dir(&folder)?;
            let item = folder.join(name);
            if item.extension().is_some() {
                fs::write(&item, b"original")?;
            } else {
                fs::create_dir(&item)?;
            }
            assert!(!claim(&folder, false), "{name}");
            if item.is_file() {
                assert_eq!(fs::read(&item)?, b"original");
                fs::remove_file(&item)?;
            } else {
                fs::remove_dir(&item)?;
            }
            assert!(!claim(&folder, false));
        }
        fs::remove_dir_all(root)
    }
}
