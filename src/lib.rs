//! Logic shared by the Win32 application and the macOS frontend.
use std::path::{Path, PathBuf};

pub mod classification;
pub mod default_media;

/// Only the media inventory and hashes ship in the clients.
pub const MEDIA: &str = include_str!("../scripts/media.json");
#[cfg(target_os = "macos")]
mod mac_bridge;
#[cfg(target_os = "macos")]
#[allow(dead_code)]
mod mpkg;
pub mod releases;
pub mod signature;

#[derive(serde::Serialize)]
pub struct DefaultWall {
    pub id: &'static str,
    pub title: &'static str,
    pub path: PathBuf,
    pub preview: Option<PathBuf>,
}

/// IDs remain stable across upgrades and moves. Missing files are intentional.
pub fn defaults(root: &Path) -> impl Iterator<Item = DefaultWall> + '_ {
    [
        (
            "ningning-bridal",
            "柠柠 · 星光花嫁 4K",
            "videos/ningning-bridal.mp4",
        ),
        ("moon", "星月之境", "images/moon.png"),
        ("wind", "风起青丘", "images/wind.png"),
        ("city", "霓虹夜雨", "images/city.png"),
        ("sand", "暮色流沙", "images/sand.png"),
        ("aurora", "极光之夜", "images/aurora.png"),
    ]
    .into_iter()
    .filter_map(move |(id, title, name)| {
        let path = root.join(name);
        if !path.is_file() {
            return None;
        }
        let preview = name
            .ends_with(".mp4")
            .then(|| path.with_extension("jpg"))
            .filter(|p| p.is_file());
        Some(DefaultWall {
            id,
            title,
            path,
            preview,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_media_is_optional() {
        let root = std::env::temp_dir().join(format!("StarDeskDefaults-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let videos = root.join("videos");
        std::fs::create_dir(&videos).unwrap();
        let video = videos.join("ningning-bridal.mp4");
        std::fs::File::create_new(&video).unwrap();
        assert!(defaults(&root).next().unwrap().preview.is_none());
        std::fs::remove_file(&video).unwrap();
        assert!(defaults(&root).next().is_none());
        assert!(!video.exists());
        std::fs::remove_dir(videos).unwrap();
        std::fs::remove_dir(&root).unwrap();
        assert!(defaults(&root).next().is_none());
        assert!(!root.exists());
    }

    #[test]
    fn mac_categories() {
        for (name, expected) in [
            ("Xcode.app", "开发工具"),
            ("Gemini.app", "开发工具"),
            ("Minecraft.app", "游戏"),
            ("Keynote.app", "办公学习"),
            ("notes.pages", "办公学习"),
            ("Gemini.txt", "文档"),
            ("录屏.mov", "视频"),
        ] {
            assert_eq!(
                classification::infer(name, Path::new(name)).group(),
                expected
            );
        }
    }
}
