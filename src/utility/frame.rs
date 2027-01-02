//! Desktop coordinates and top-down, device-pixel BGRA frames shared by
//! screen capture, the recorder and clipboard bitmap conversion.
use crate::gpu::Pixels;
use anyhow::{ensure, Context, Result};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

pub const MAX_PIXELS: u64 = 40_000_000;

pub fn bounds() -> RECT {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        RECT {
            left,
            top,
            right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

pub fn info(w: u32, h: u32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

pub fn bitmap(handle: HBITMAP) -> Result<Pixels> {
    unsafe {
        let mut bm = BITMAP::default();
        ensure!(
            GetObjectW(
                handle.into(),
                size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast())
            ) != 0,
            "无法读取图片大小"
        );
        let (w, h) = (bm.bmWidth as u32, bm.bmHeight as u32);
        ensure!(
            (1..=MAX_PIXELS).contains(&(w as u64 * h as u64)),
            "图片尺寸无效"
        );
        let mut bytes = vec![0; (w * h * 4) as usize];
        let dc = GetDC(None);
        ensure!(!dc.is_invalid(), "无法读取显示设备");
        let lines = GetDIBits(
            dc,
            handle,
            0,
            h,
            Some(bytes.as_mut_ptr().cast()),
            &mut info(w, h),
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        ensure!(lines == h as i32, "无法读取剪贴板图片");
        Ok(Pixels { w, h, bytes })
    }
}

pub struct Grabber {
    source: RECT,
    w: i32,
    h: i32,
    screen: HDC,
    memory: HDC,
    dib: HBITMAP,
    previous: HGDIOBJ,
    data: *mut u8,
    rop: ROP_CODE,
}

/// Own the captured DIB while picking colors. The DCs can be released as
/// soon as the desktop has been frozen, without copying another entire frame.
pub struct Still {
    dib: HBITMAP,
    data: *const u8,
    w: i32,
    h: i32,
}
impl Still {
    pub fn size(&self) -> (i32, i32) {
        (self.w, self.h)
    }
    pub fn bytes(&self) -> &[u8] {
        // The same top-down 32-bit DIB created and bounds-checked by Grabber.
        unsafe { std::slice::from_raw_parts(self.data, (self.w * self.h * 4) as usize) }
    }
    pub fn color(&self, x: i32, y: i32) -> Option<u32> {
        if !(0..self.w).contains(&x) || !(0..self.h).contains(&y) {
            return None;
        }
        let i = ((y * self.w + x) * 4) as usize;
        let [b, g, r, _] = self.bytes()[i..i + 4].try_into().ok()?;
        Some(u32::from_be_bytes([0, r, g, b]))
    }
    #[cfg(test)]
    pub fn fixture(pixels: &Pixels) -> Result<Self> {
        let source = RECT {
            right: pixels.w as i32,
            bottom: pixels.h as i32,
            ..Default::default()
        };
        let grab = Grabber::new(source, pixels.w, pixels.h)?;
        assert_eq!(pixels.bytes.len(), (pixels.w * pixels.h * 4) as usize);
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.bytes.as_ptr(), grab.data, pixels.bytes.len());
        }
        Ok(grab.detach())
    }
}
impl Drop for Still {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.dib.into());
        }
    }
}

// Some display drivers reject CAPTUREBLT. Keep the working mode across
// recording frames instead of retrying the failing operation each time.
fn copy_mode(rop: ROP_CODE, copy: impl Fn(ROP_CODE) -> Result<()>) -> Result<ROP_CODE> {
    match copy(rop) {
        Ok(()) => Ok(rop),
        Err(err) if rop == SRCCOPY => Err(err),
        Err(err) => {
            copy(SRCCOPY).with_context(|| format!("兼容模式取图失败（首次尝试 {err:#}）"))?;
            Ok(SRCCOPY)
        }
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        unsafe {
            if !self.memory.is_invalid() {
                if !self.previous.is_invalid() {
                    SelectObject(self.memory, self.previous);
                }
                let _ = DeleteDC(self.memory);
            }
            if !self.dib.is_invalid() {
                let _ = DeleteObject(self.dib.into());
            }
            if !self.screen.is_invalid() {
                ReleaseDC(None, self.screen);
            }
        }
    }
}
impl Grabber {
    pub fn freeze(mut self) -> Result<Still> {
        self.grab(false)?;
        Ok(self.detach())
    }
    fn detach(mut self) -> Still {
        // Drop unselects the bitmap and releases both DCs before returning.
        Still {
            dib: std::mem::take(&mut self.dib),
            data: self.data,
            w: self.w,
            h: self.h,
        }
    }
    pub fn new(source: RECT, w: u32, h: u32) -> Result<Self> {
        ensure!(
            (1..=MAX_PIXELS).contains(&(w as u64 * h as u64))
                && source.right > source.left
                && source.bottom > source.top,
            "截取范围无效或过大"
        );
        unsafe {
            let mut g = Self {
                source,
                w: w as i32,
                h: h as i32,
                screen: GetDC(None),
                memory: HDC::default(),
                dib: HBITMAP::default(),
                previous: HGDIOBJ::default(),
                data: std::ptr::null_mut(),
                rop: SRCCOPY | CAPTUREBLT,
            };
            ensure!(!g.screen.is_invalid(), "无法访问桌面");
            g.memory = CreateCompatibleDC(Some(g.screen));
            ensure!(!g.memory.is_invalid(), "无法创建截图设备");
            let mut bits = std::ptr::null_mut();
            g.dib = CreateDIBSection(
                Some(g.screen),
                &info(w, h),
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )?;
            g.data = bits.cast();
            g.previous = SelectObject(g.memory, g.dib.into());
            ensure!(
                !g.data.is_null() && !g.previous.is_invalid(),
                "无法创建截图缓冲区"
            );
            if (g.w, g.h) != (source.right - source.left, source.bottom - source.top) {
                SetStretchBltMode(g.memory, HALFTONE);
                let _ = SetBrushOrgEx(g.memory, 0, 0, None);
            }
            Ok(g)
        }
    }
    fn copy(&self, rop: ROP_CODE) -> Result<()> {
        let r = self.source;
        let (width, height) = (r.right - r.left, r.bottom - r.top);
        unsafe {
            if (width, height) == (self.w, self.h) {
                BitBlt(
                    self.memory,
                    0,
                    0,
                    self.w,
                    self.h,
                    Some(self.screen),
                    r.left,
                    r.top,
                    rop,
                )
                .context("BitBlt")
            } else {
                StretchBlt(
                    self.memory,
                    0,
                    0,
                    self.w,
                    self.h,
                    Some(self.screen),
                    r.left,
                    r.top,
                    width,
                    height,
                    rop,
                )
                .ok()
                .context("StretchBlt")
            }
        }
    }
    pub fn grab(&mut self, mouse: bool) -> Result<&[u8]> {
        self.rop = copy_mode(self.rop, |rop| self.copy(rop))?;
        unsafe {
            if mouse {
                self.cursor();
            }
            GdiFlush().ok().context("GdiFlush")?;
            Ok(std::slice::from_raw_parts(
                self.data,
                (self.w * self.h * 4) as usize,
            ))
        }
    }
    unsafe fn cursor(&self) {
        let mut c = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        let mut icon = ICONINFO::default();
        if GetCursorInfo(&mut c).is_err()
            || c.flags != CURSOR_SHOWING
            || GetIconInfo(HICON(c.hCursor.0), &mut icon).is_err()
        {
            return;
        }
        let r = self.source;
        let scale = |n: i32| (n as f32 * self.w as f32 / (r.right - r.left) as f32).round() as i32;
        let _ = DrawIconEx(
            self.memory,
            scale(c.ptScreenPos.x - r.left - icon.xHotspot as i32),
            scale(c.ptScreenPos.y - r.top - icon.yHotspot as i32),
            HICON(c.hCursor.0),
            scale(GetSystemMetrics(SM_CXCURSOR)),
            scale(GetSystemMetrics(SM_CYCURSOR)),
            0,
            None,
            DI_NORMAL,
        );
        for bitmap in [icon.hbmMask, icon.hbmColor] {
            if !bitmap.is_invalid() {
                let _ = DeleteObject(bitmap.into());
            }
        }
    }
}

#[cfg(test)]
#[test]
fn invalid_capture_flag_falls_back_once_per_recording() -> Result<()> {
    let calls = std::cell::Cell::new(0);
    let copy = |rop| {
        calls.set(calls.get() + 1);
        ensure!(rop == SRCCOPY, "BitBlt 0x80070057");
        Ok(())
    };
    let mode = copy_mode(SRCCOPY | CAPTUREBLT, copy)?;
    assert_eq!(mode, SRCCOPY);
    assert_eq!(copy_mode(mode, copy)?, SRCCOPY);
    assert_eq!(calls.get(), 3);
    assert!(copy_mode(SRCCOPY | CAPTUREBLT, |_| anyhow::bail!("no desktop")).is_err());
    Ok(())
}

#[cfg(test)]
#[test]
fn synthetic_grab_matches_device_pixels_and_scales() -> Result<()> {
    // A memory DC supplies a fake desktop, never the user's screen.
    let source = RECT {
        left: 0,
        top: 0,
        right: 320,
        bottom: 160,
    };
    let desktop = Grabber::new(source, 320, 160)?;
    unsafe {
        let pixels = std::slice::from_raw_parts_mut(desktop.data, 320 * 160 * 4);
        for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *pixel = if i < 320 * 80 {
                [55, 66, 77, 0]
            } else {
                [105, 116, 127, 0]
            };
        }
    }
    for (w, h) in [(320, 160), (160, 80)] {
        let mut grabber = Grabber::new(source, w, h)?;
        let dc = std::mem::replace(&mut grabber.screen, desktop.memory);
        let bytes = grabber.grab(false).map(<[u8]>::to_vec);
        grabber.screen = dc;
        let bytes = bytes?;
        assert_eq!(&bytes[..3], &[55, 66, 77]);
        assert_eq!(&bytes[bytes.len() - 4..bytes.len() - 1], &[105, 116, 127]);
    }
    Ok(())
}
