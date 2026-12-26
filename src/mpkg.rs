//! Wallpaper Engine mobile packages have a little-endian table followed by
//! media blobs. Offsets are relative to the end of the entire table. Only
//! the metadata is read into memory. Entry names never become filesystem paths.
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};
#[cfg(windows)]
use windows::{
    core::{Interface, HSTRING},
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::Imaging::*,
        Media::MediaFoundation::*,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    },
};

pub fn is_package(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("mpkg"))
}

#[derive(Copy, Clone, Debug)]
pub struct Member {
    pub(crate) offset: u64,
    pub(crate) len: u64,
}
#[derive(Debug)]
pub struct Package {
    pub title: Option<String>,
    pub preview: Option<Member>,
    pub video: Member,
    pub video_ext: String,
    pub preview_ext: Option<String>,
    content_type: &'static str,
}

#[derive(Default, Deserialize)]
struct Project {
    title: Option<String>,
    file: Option<String>,
    preview: Option<String>,
}

fn number(reader: &mut impl Read) -> Result<u32> {
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

pub(crate) fn normalize(name: &str) -> Result<String> {
    let name = name.replace('\\', "/");
    let name = name.trim_start_matches("./");
    ensure!(
        !name.contains(':')
            && !name.chars().any(char::is_control)
            && !name.split('/').any(|p| matches!(p, "" | ".." | ".")),
        "MPKG 包内路径无效"
    );
    Ok(name.to_ascii_lowercase())
}

fn mime(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1 {
        "mp4" | "m4v" => Some("video/mp4"),
        "mov" => Some("video/quicktime"),
        "webm" => Some("video/webm"),
        "ogv" => Some("video/ogg"),
        _ => None,
    }
}

pub fn read(path: &Path) -> Result<Package> {
    let mut input = BufReader::new(File::open(path)?);
    let size = input.get_ref().metadata()?.len();
    parse(&mut input, size).map_err(|e| anyhow::anyhow!("无法打开 MPKG 壁纸包 · {e}"))
}

// Both PKGM mobile packages and PKGV desktop scenes use this table layout.
pub(crate) fn directory(
    reader: &mut (impl Read + Seek),
    size: u64,
    signature: &[u8; 4],
) -> Result<BTreeMap<String, Member>> {
    let mut version = [0; 8];
    ensure!(number(reader)? == 8, "文件头无效");
    reader.read_exact(&mut version)?;
    ensure!(
        version.starts_with(signature) && version[4..].iter().all(u8::is_ascii_digit),
        "不支持这种封装格式"
    );
    let count = number(reader)?;
    ensure!((1..=8192).contains(&count), "包内条目数无效");
    let mut files = BTreeMap::new();
    let mut directory_bytes = 0;
    for _ in 0..count {
        let len = number(reader)? as usize;
        ensure!((1..=4096).contains(&len), "文件名长度无效");
        directory_bytes += len;
        ensure!(directory_bytes <= 4 * 1024 * 1024, "目录过大");
        let mut name = vec![0; len];
        reader.read_exact(&mut name)?;
        let name = normalize(std::str::from_utf8(&name)?)?;
        let member = Member {
            offset: number(reader)?.into(),
            len: number(reader)?.into(),
        };
        ensure!(files.insert(name, member).is_none(), "存在重复文件名");
    }
    let start = reader.stream_position()?;
    for part in files.values_mut() {
        part.offset += start;
        ensure!(part.offset + part.len <= size, "包内资源不完整");
    }
    Ok(files)
}
fn parse(reader: &mut (impl Read + Seek), size: u64) -> Result<Package> {
    let files = directory(reader, size, b"PKGM")?;
    let meta: Project = if let Some(part) = files.get("project.json") {
        ensure!(part.len <= 2 * 1024 * 1024, "项目描述过大");
        reader.seek(SeekFrom::Start(part.offset))?;
        let mut json = vec![0; part.len as usize];
        reader.read_exact(&mut json)?;
        serde_json::from_slice(json.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&json))
            .context("无法读取 project.json")?
    } else {
        Project::default()
    };
    let lookup = |s: &str| files.get_key_value(s).filter(|(_, e)| e.len > 0);
    let find_video = |s: &str| Some((*lookup(s)?.1, mime(s)?, s.rsplit_once('.')?.1.to_owned()));
    // Some mobile exports declare type "scene" but set file to wallpaper.mp4.
    let entry = meta
        .file
        .filter(|s| !s.is_empty())
        .as_deref()
        .map(normalize)
        .transpose()?;
    let (video, content_type, video_ext) = if let Some(name) = entry.filter(|s| mime(s).is_some()) {
        find_video(&name).context("找不到项目指定的视频")?
    } else if let Some(found) = find_video("wallpaper.mp4") {
        found
    } else {
        let mut candidates = files
            .keys()
            .filter(|name| !name.starts_with("preview."))
            .filter_map(|n| find_video(n));
        let first = candidates
            .next()
            .context("包中没有可播放的视频，仅支持内含视频的 MPKG")?;
        if candidates.next().is_some() {
            bail!("包含多个视频，缺少明确的主视频入口");
        }
        first
    };
    let preview = meta
        .preview
        .as_deref()
        .and_then(|s| normalize(s).ok())
        .filter(|s| {
            matches!(
                s.rsplit_once('.').map(|(_, ext)| ext),
                Some("gif" | "jpg" | "jpeg" | "png" | "webp" | "bmp" | "avif")
            )
        })
        .and_then(|s| lookup(&s))
        .or_else(|| {
            ["preview.gif", "preview.jpg", "preview.png", "preview.webp"]
                .into_iter()
                .find_map(lookup)
        });
    let title = meta
        .title
        .map(|s| {
            s.trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect::<String>()
        })
        .filter(|s| !s.is_empty());
    Ok(Package {
        title,
        preview: preview.map(|(_, member)| *member),
        preview_ext: preview
            .and_then(|(name, _)| name.rsplit_once('.').map(|(_, ext)| ext.to_owned())),
        video_ext,
        video,
        content_type,
    })
}

#[cfg(windows)]
impl Member {
    pub fn stream(self, wic: &IWICImagingFactory, path: &Path) -> Result<IWICStream> {
        unsafe {
            let file = wic.CreateStream()?;
            file.InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_READ.0)?;
            let region = wic.CreateStream()?;
            region.InitializeFromIStreamRegion(&file, self.offset, self.len)?;
            Ok(region)
        }
    }
}

// Shared by the manager video decoder and optional audio in StarDeskEngine.
// The MP4 sample offsets and seeks are relative to the video, not the archive.
#[cfg(windows)]
pub fn source_reader(path: &Path, attributes: Option<&IMFAttributes>) -> Result<IMFSourceReader> {
    unsafe {
        if !is_package(path) {
            return Ok(MFCreateSourceReaderFromURL(
                &HSTRING::from(path.as_os_str()),
                attributes,
            )?);
        }
        let pkg = read(path)?;
        video_reader(path, pkg.video, pkg.content_type, attributes)
            .context("Windows 无法解码 MPKG 包内视频")
    }
}
#[cfg(windows)]
pub(crate) fn video_reader(
    path: &Path,
    entry: Member,
    mime: &str,
    attributes: Option<&IMFAttributes>,
) -> Result<IMFSourceReader> {
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let video = entry.stream(&wic, path)?;
        let stream = MFCreateMFByteStreamOnStream(&video)?;
        if let Ok(tags) = stream.cast::<IMFAttributes>() {
            tags.SetString(&MF_BYTESTREAM_CONTENT_TYPE, &HSTRING::from(mime))?;
        }
        Ok(MFCreateSourceReaderFromByteStream(&stream, attributes)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut data = b"\x08\0\0\0PKGM0014".to_vec();
        data.extend((files.len() as u32).to_le_bytes());
        let mut offset = 0u32;
        for (name, bytes) in files {
            data.extend((name.len() as u32).to_le_bytes());
            data.extend(name.as_bytes());
            data.extend(offset.to_le_bytes());
            data.extend((bytes.len() as u32).to_le_bytes());
            offset += bytes.len() as u32;
        }
        for (_, bytes) in files {
            data.extend_from_slice(bytes);
        }
        data
    }
    fn inspect(data: &[u8]) -> Result<Package> {
        parse(&mut Cursor::new(data), data.len() as u64)
    }

    #[test]
    fn uses_scene_video_entry_and_relative_offsets() {
        let project =
            r#"{"type":"scene","title":" 测试 ","file":"./clips/movie.MP4","preview":"cover.gif"}"#;
        let data = archive(&[
            ("test.webm", b"other"),
            ("cover.gif", b"GIF89a"),
            ("project.json", project.as_bytes()),
            (r"clips\movie.mp4", b"movie"),
            ("scene.json", b"{}"),
        ]);
        let pkg = inspect(&data).unwrap();
        let bytes = |m: Member| &data[m.offset as usize..(m.offset + m.len) as usize];
        assert_eq!(pkg.title.as_deref(), Some("测试"));
        assert_eq!(bytes(pkg.video), b"movie");
        assert_eq!(bytes(pkg.preview.unwrap()), b"GIF89a");
        assert_eq!(pkg.content_type, "video/mp4");
    }
    #[test]
    fn no_guessing_between_unrelated_tracks_or_preview_only_packages() {
        assert!(inspect(&archive(&[
            ("wallpaper.mp4", b"one"),
            ("extra.mp4", b"two")
        ]))
        .is_ok());
        assert!(inspect(&archive(&[("movie.webm", b"one")])).is_ok());
        assert!(inspect(&archive(&[
            ("scene.json", b"{}"),
            ("preview.mp4", b"preview")
        ]))
        .is_err());
        assert!(inspect(&archive(&[("a.mp4", b"one"), ("b.mp4", b"two")])).is_err());
        assert!(inspect(&archive(&[
            ("project.json", br#"{"file":"missing.mp4"}"#),
            ("other.mp4", b"two")
        ]))
        .is_err());
    }
    #[test]
    fn rejects_invalid_header_and_out_of_bounds_entries() {
        let mut data = archive(&[("a.mp4", b"test")]);
        for n in 0..data.len() {
            assert!(inspect(&data[..n]).is_err());
        }
        data[25..29].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(inspect(&data).is_err());
        data[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(inspect(&data).is_err());
        assert!(inspect(b"\x08\0\0\0PKGV0014\0\0\0\0").is_err());
        assert!(inspect(&archive(&[("../file.mp4", b"test")])).is_err());
        assert!(inspect(&archive(&[("a.mp4", b"x"), ("A.mp4", b"y")])).is_err());
    }
}
