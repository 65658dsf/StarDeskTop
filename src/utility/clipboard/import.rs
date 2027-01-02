//! Read the user's clipboard history through WinRT before pausing it.
use super::{history, system::Content};
use crate::gpu::Pixels;
use anyhow::{ensure, Context, Result};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use windows::{
    ApplicationModel::DataTransfer::{
        Clipboard, ClipboardHistoryItemsResultStatus as Status, DataPackageView,
        StandardDataFormats,
    },
    Win32::Graphics::Imaging::*,
    Win32::System::{Com::*, WinRT::*},
    Win32::UI::WindowsAndMessaging::*,
};
use windows_future::{AsyncStatus, IAsyncOperation};

struct Apartment;
impl Apartment {
    fn new() -> Result<Self> {
        unsafe {
            RoInitialize(RO_INIT_SINGLETHREADED)?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            RoUninitialize();
        }
    }
}

// Clipboard is an STA class. Pump its COM callbacks on the history worker,
// keeping the manager responsive even if a data provider stops responding.
fn wait<T: windows::core::RuntimeType + 'static>(op: IAsyncOperation<T>) -> Result<T> {
    let start = std::time::Instant::now();
    while op.Status()? == AsyncStatus::Started {
        if start.elapsed() > std::time::Duration::from_secs(4) {
            let _ = op.Cancel();
            anyhow::bail!("读取 Windows 剪贴板历史超时");
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            let _ = MsgWaitForMultipleObjectsEx(None, 4, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
    Ok(op.GetResults()?)
}

// ClipboardHistoryItem exposes Id, Timestamp and Content, but no pinned flag.
// Match only directory names. Never read the private files under Pinned.
fn pinned_ids(root: &Path) -> Result<HashSet<String>> {
    let mut ids = HashSet::new();
    if !root.try_exists()? {
        return Ok(ids);
    }
    for profile in fs::read_dir(root)? {
        let profile = profile?;
        if !profile.file_type()?.is_dir() {
            continue;
        }
        for entry in fs::read_dir(profile.path())? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                ids.insert(normalize(&entry.file_name().to_string_lossy()));
            }
        }
    }
    Ok(ids)
}

fn normalize(id: &str) -> String {
    id.trim_matches(['{', '}']).to_ascii_lowercase()
}

fn image(view: &DataPackageView) -> Result<Content> {
    let reference = wait(view.GetBitmapAsync()?)?;
    let stream = wait(reference.OpenReadAsync()?)?;
    unsafe {
        let source: IStream = CreateStreamOverRandomAccessStream(&stream)?;
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder =
            wic.CreateDecoderFromStream(&source, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        ensure!(
            (1..=super::frame::MAX_PIXELS).contains(&(u64::from(w) * u64::from(h))),
            "历史图片尺寸过大"
        );
        let bitmap = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame)?;
        let mut bytes = vec![0; (w * h * 4) as usize];
        bitmap.CopyPixels(std::ptr::null(), w * 4, &mut bytes)?;
        Ok(Content::Image(Pixels { w, h, bytes }))
    }
}

fn content(view: &DataPackageView, pinned: bool) -> Result<Option<Content>> {
    for flag in [
        "ExcludeClipboardContentFromMonitorProcessing",
        "Clipboard Viewer Ignore",
    ] {
        // An explicit Windows pin is already part of the user-selected history.
        // Live clipboard monitoring still honors both exclusions unconditionally.
        if !pinned && view.Contains(&flag.into())? {
            return Ok(None);
        }
    }
    if view.Contains(&StandardDataFormats::Bitmap()?)? {
        return image(view).map(Some);
    }
    if view.Contains(&StandardDataFormats::Text()?)? {
        let text = wait(view.GetTextAsync()?)?;
        if !text.is_empty() && text.len() <= 1024 * 1024 {
            return Ok(Some(Content::Text(text.to_string())));
        }
    }
    Ok(None)
}

// Keep the last successful batch's identifiers so a local unstar or deletion
// is not undone by the next launch. A new Windows pin still promotes the item.
pub(super) type Seen = BTreeMap<String, (i64, bool)>;

pub(super) fn read(
    previous: &Seen,
    mut visit: impl FnMut(Content, u64, bool) -> Result<()>,
) -> Result<Seen> {
    let _apt = Apartment::new()?;
    let result = wait(Clipboard::GetHistoryItemsAsync()?)?;
    match result.Status()? {
        Status::Success => {}
        Status::ClipboardHistoryDisabled => return Ok(previous.clone()),
        _ => anyhow::bail!("Windows 拒绝读取剪贴板历史"),
    }
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("无法获取本地数据目录")?)
        .join("Microsoft/Windows/Clipboard/Pinned");
    let pins = pinned_ids(&root)?;
    let items = result.Items()?;
    let mut seen = Seen::new();
    let now = history::now();
    let mut failed = 0;
    let start = std::time::Instant::now();
    for i in 0..items.Size()? {
        ensure!(start.elapsed().as_secs() < 12, "导入剪贴板历史超时");
        let item = items.GetAt(i)?;
        let id = normalize(&item.Id()?.to_string());
        let ticks = item.Timestamp()?.UniversalTime;
        let favorite = pins.contains(&id);
        if previous.get(&id) != Some(&(ticks, favorite)) {
            match item
                .Content()
                .map_err(anyhow::Error::from)
                .and_then(|v| content(&v, favorite))
            {
                Ok(Some(data)) => {
                    let at = (ticks / 10_000 - 11_644_473_600_000)
                        .try_into()
                        .unwrap_or(now);
                    visit(data, at.min(now), favorite)?;
                }
                Ok(None) => {}
                Err(_) => {
                    failed += 1;
                    continue;
                }
            }
        }
        seen.insert(id, (ticks, favorite));
    }
    ensure!(failed == 0, "有 {failed} 条 Windows 剪贴板记录未能读取");
    Ok(seen)
}

#[cfg(test)]
#[test]
fn winrt_text_and_bitmap_import_without_system_clipboard() -> Result<()> {
    use windows::{
        ApplicationModel::DataTransfer::DataPackage,
        Storage::Streams::{IRandomAccessStream, RandomAccessStreamReference},
        Win32::UI::Shell::SHCreateMemStream,
    };
    let _apt = Apartment::new()?;
    let text = DataPackage::new()?;
    text.SetText(&"固定的文字 🍋".into())?;
    assert!(
        matches!(content(&text.GetView()?, true)?, Some(Content::Text(s)) if s == "固定的文字 🍋")
    );

    let mut png = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&[20, 40, 60, 255, 90, 50, 30, 255])?;
        writer.finish()?;
    }
    let stream = unsafe { SHCreateMemStream(Some(&png)).context("fixture stream")? };
    let random: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOverStream(&stream, BSOS_DEFAULT)? };
    let bitmap = DataPackage::new()?;
    bitmap.SetBitmap(&RandomAccessStreamReference::CreateFromStream(&random)?)?;
    let Some(Content::Image(pixels)) = content(&bitmap.GetView()?, false)? else {
        anyhow::bail!("no imported image")
    };
    assert_eq!((pixels.w, pixels.h), (2, 1));
    assert_eq!(pixels.bytes, [60, 40, 20, 255, 30, 50, 90, 255]);
    Ok(())
}

#[cfg(test)]
#[test]
#[ignore = "Read-only Windows history check in memory. Reports only aggregate counts."]
fn pin_metadata_check() -> Result<()> {
    let (mut count, mut pins) = (0, 0);
    let seen = read(&Seen::new(), |_, _, favorite| {
        count += 1;
        pins += usize::from(favorite);
        Ok(())
    })?;
    println!(
        "Windows history {}, supported {count}, pinned {pins}",
        seen.len()
    );
    read(&seen, |_, _, _| anyhow::bail!("item repeated on re-import"))?;
    Ok(())
}
