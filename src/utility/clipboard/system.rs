//! Copy out of HGLOBAL while the Windows clipboard is locked. No borrowed
//! handles or Windows allocations escape this module.
use super::*;
use crate::gpu::Pixels;
use windows::{
    core::w,
    Win32::System::{
        DataExchange::*,
        Memory::*,
        Ole::{CF_BITMAP, CF_DIB, CF_UNICODETEXT},
    },
};

pub enum Content {
    Text(String),
    Image(Pixels),
}

struct Open;
impl Open {
    fn acquire(owner: Option<HWND>) -> Result<Self> {
        for _ in 0..8 {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Ok(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(6));
        }
        anyhow::bail!("剪贴板正被其他程序使用，请重试")
    }
    fn read<T>(
        &self,
        format: u32,
        max: usize,
        decode: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Option<T> {
        unsafe {
            let block = HGLOBAL(GetClipboardData(format).ok()?.0);
            let n = GlobalSize(block);
            if n == 0 || n > max {
                return None;
            }
            let p = GlobalLock(block);
            if p.is_null() {
                return None;
            }
            let value = decode(std::slice::from_raw_parts(p.cast(), n));
            let _ = GlobalUnlock(block);
            value
        }
    }
    fn excluded(&self) -> bool {
        unsafe {
            for tag in [
                w!("ExcludeClipboardContentFromMonitorProcessing"),
                w!("Clipboard Viewer Ignore"),
            ] {
                let format = RegisterClipboardFormatW(tag);
                if format == 0 || IsClipboardFormatAvailable(format).is_ok() {
                    return true;
                }
            }
            let include = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
            include == 0
                || (IsClipboardFormatAvailable(include).is_ok()
                    && self.read(include, 256, |v| {
                        Some(u32::from_le_bytes(v.get(..4)?.try_into().ok()?))
                    }) != Some(1))
        }
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}
pub fn read(sequence: u32) -> Result<Option<Content>> {
    let guard = Open::acquire(None)?;
    unsafe {
        if sequence != GetClipboardSequenceNumber() || guard.excluded() {
            return Ok(None);
        }
        if IsClipboardFormatAvailable(u32::from(CF_BITMAP.0)).is_ok() {
            let bitmap = GetClipboardData(u32::from(CF_BITMAP.0))?;
            return Ok(Some(Content::Image(frame::bitmap(HBITMAP(bitmap.0))?)));
        }
        let text = guard.read(u32::from(CF_UNICODETEXT.0), 2 * 1024 * 1024, decode_text);
        Ok(text)
    }
}

fn decode_text(bytes: &[u8]) -> Option<Content> {
    let units: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .take_while(|n| *n != 0)
        .collect();
    let s = String::from_utf16_lossy(&units);
    (!s.is_empty()).then_some(Content::Text(s))
}

struct Block(HGLOBAL);
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}
fn write(format: u32, len: usize, fill: impl FnOnce(&mut [u8])) -> Result<(u32, Block)> {
    unsafe {
        let block = Block(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, len)?);
        let p = GlobalLock(block.0);
        ensure!(!p.is_null(), "无法分配剪贴板内存");
        fill(std::slice::from_raw_parts_mut(p.cast(), len));
        let _ = GlobalUnlock(block.0);
        Ok((format, block))
    }
}
pub fn copy(owner: HWND, item: &Content) -> Result<u32> {
    let (format, block) = prepare(item)?;
    let guard = Open::acquire(Some(owner))?;
    unsafe {
        EmptyClipboard()?;
        let handle = block.0;
        SetClipboardData(format, Some(HANDLE(handle.0)))?;
        std::mem::forget(block); // ownership transferred to the Windows clipboard
    }
    drop(guard);
    Ok(unsafe { GetClipboardSequenceNumber() })
}
fn prepare(item: &Content) -> Result<(u32, Block)> {
    match item {
        Content::Text(s) => {
            let units: Vec<_> = s.encode_utf16().chain([0]).collect();
            write(u32::from(CF_UNICODETEXT.0), units.len() * 2, |out| {
                for (pair, n) in out.as_chunks_mut::<2>().0.iter_mut().zip(units) {
                    *pair = n.to_le_bytes();
                }
            })
        }
        Content::Image(img) => {
            let header = frame::info(img.w, img.h).bmiHeader;
            let offset = size_of::<BITMAPINFOHEADER>();
            write(u32::from(CF_DIB.0), offset + img.bytes.len(), |out| {
                unsafe {
                    std::ptr::write_unaligned(out.as_mut_ptr().cast::<BITMAPINFOHEADER>(), header);
                }
                out[offset..].copy_from_slice(&img.bytes);
            })
        }
    }
}

#[cfg(test)]
#[test]
fn clipboard_blocks_roundtrip() -> Result<()> {
    // Exercise real movable global memory and DIB conversion without taking
    // ownership of the interactive clipboard.
    unsafe {
        let text = "测试文本\r\n第二行 🍋";
        let (format, block) = prepare(&Content::Text(text.into()))?;
        assert_eq!(format, u32::from(CF_UNICODETEXT.0));
        let bytes = std::slice::from_raw_parts(GlobalLock(block.0).cast(), GlobalSize(block.0));
        assert!(matches!(decode_text(bytes),Some(Content::Text(s)) if s==text));
        let _ = GlobalUnlock(block.0);
        let image = Pixels {
            w: 17,
            h: 10,
            bytes: (0..170_u8).flat_map(|i| [i, 255 - i, 60, 255]).collect(),
        };
        let (format, block) = prepare(&Content::Image(image))?;
        assert_eq!(format, u32::from(CF_DIB.0));
        let raw = GlobalLock(block.0);
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(None, raw.cast(), DIB_RGB_COLORS, &mut bits, None, 0)?;
        std::ptr::copy_nonoverlapping(
            raw.cast::<u8>().add(size_of::<BITMAPINFOHEADER>()),
            bits.cast(),
            170 * 4,
        );
        let _ = GlobalUnlock(block.0);
        let p = frame::bitmap(dib)?;
        let _ = DeleteObject(dib.into());
        assert_eq!((p.w, p.h), (17, 10));
        for (i, px) in p.bytes.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(px[..3], [i as u8, 255 - i as u8, 60]);
        }
    }
    Ok(())
}
