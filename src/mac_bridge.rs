//! The Swift frontend owns the input C strings for the duration of each
//! call. Every returned allocation is released with sd_release.
use anyhow::{ensure, Result};
use std::{
    ffi::{c_char, CStr, CString},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

fn string(value: impl Into<Vec<u8>>) -> *mut c_char {
    CString::new(value).map_or(std::ptr::null_mut(), CString::into_raw)
}

#[no_mangle]
unsafe extern "C" fn sd_release(value: *mut c_char) {
    if !value.is_null() {
        drop(CString::from_raw(value));
    }
}

#[no_mangle]
unsafe extern "C" fn sd_defaults(folder: *const c_char) -> *mut c_char {
    let path = CStr::from_ptr(folder).to_string_lossy();
    let items = crate::defaults(Path::new(path.as_ref())).collect::<Vec<_>>();
    string(serde_json::to_vec(&items).unwrap_or_default())
}

#[no_mangle]
unsafe extern "C" fn sd_category(filename: *const c_char) -> *mut c_char {
    let file = CStr::from_ptr(filename).to_string_lossy();
    let path = Path::new(file.as_ref());
    if path.is_dir()
        && !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
    {
        return string("文件夹");
    }
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    string(crate::classification::infer(&name, path).group())
}

fn extract(input: &Path, dir: &Path) -> Result<String> {
    let pkg = crate::mpkg::read(input)?;
    ensure!(
        matches!(pkg.video_ext.as_str(), "mp4" | "mov" | "m4v"),
        "不支持该视频格式"
    );
    let name = format!("video.{}", pkg.video_ext);
    let mut source = File::open(input)?;
    source.seek(SeekFrom::Start(pkg.video.offset))?;
    let mut output = File::create_new(dir.join(&name))?;
    let written = std::io::copy(&mut source.take(pkg.video.len), &mut output)?;
    ensure!(written == pkg.video.len, "视频不完整");
    Ok(name)
}

#[no_mangle]
unsafe extern "C" fn sd_extract(input: *const c_char, dir: *const c_char) -> *mut c_char {
    let input = CStr::from_ptr(input).to_string_lossy();
    let dir = CStr::from_ptr(dir).to_string_lossy();
    extract(Path::new(input.as_ref()), Path::new(dir.as_ref())).map_or(std::ptr::null_mut(), string)
}

#[no_mangle]
unsafe extern "C" fn sd_verify_update(
    version: *const c_char,
    filename: *const c_char,
    size: u64,
    digest: *const c_char,
    signature: *const c_char,
) -> i32 {
    i32::from(crate::signature::verify(
        &CStr::from_ptr(version).to_string_lossy(),
        &CStr::from_ptr(filename).to_string_lossy(),
        size,
        &CStr::from_ptr(digest).to_string_lossy(),
        &CStr::from_ptr(signature).to_string_lossy(),
    ))
}

#[no_mangle]
extern "C" fn sd_default_media() -> *mut c_char {
    string(crate::MEDIA)
}

#[no_mangle]
unsafe extern "C" fn sd_latest_directory(listing: *const c_char) -> *mut c_char {
    let body = CStr::from_ptr(listing).to_string_lossy();
    match crate::releases::latest_directory(&body) {
        Ok([a, b, c]) => string(format!("{a}.{b}.{c}")),
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
unsafe extern "C" fn sd_claim_defaults(folder: *const c_char, updating: i32) -> i32 {
    let path = CStr::from_ptr(folder).to_string_lossy();
    crate::default_media::claim(Path::new(path.as_ref()), updating != 0) as i32
}
