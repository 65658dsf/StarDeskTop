//! Window geometry is frozen in desktop-relative device pixels, just like
//! the bitmap. No foreign windows are queried while moving the pointer.
use super::*;
use windows::{core::BOOL, Win32::Graphics::Dwm::*};

fn visible_frame(hwnd: HWND) -> Option<RECT> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || hwnd == GetShellWindow()
        {
            return None;
        }
        let style = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        if style.contains(WS_EX_TRANSPARENT) || style.contains(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)
        {
            return None;
        }
        if style.contains(WS_EX_LAYERED) {
            let mut alpha = 255;
            let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS::default();
            if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
                && flags.contains(LWA_ALPHA)
                && alpha == 0
            {
                return None;
            }
        }
        let mut class = [0u16; 96];
        let n = GetClassNameW(hwnd, &mut class);
        if matches!(
            String::from_utf16_lossy(&class[..n as usize]).as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "tooltips_class32"
                | "SysShadow"
        ) {
            return None;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            std::ptr::addr_of_mut!(cloaked).cast(),
            4,
        )
        .is_ok()
            && cloaked != 0
        {
            return None;
        }
        // GetWindowRect can include invisible sizing borders and shadows.
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::addr_of_mut!(r).cast(),
            size_of::<RECT>() as u32,
        )
        .is_err()
            || r.right <= r.left
            || r.bottom <= r.top
        {
            GetWindowRect(hwnd, &mut r).ok()?;
        }
        Some(r)
    }
}

fn clipped(frame: RECT, desktop: RECT) -> Option<RECT> {
    let left = desktop.left.max(frame.left);
    let top = desktop.top.max(frame.top);
    let right = desktop.right.min(frame.right);
    let bottom = desktop.bottom.min(frame.bottom);
    if right - left < 4 || bottom - top < 4 {
        return None;
    }
    Some(RECT {
        left: left - desktop.left,
        top: top - desktop.top,
        right: right - desktop.left,
        bottom: bottom - desktop.top,
    })
}

pub(super) fn windows_at_capture(desktop: RECT) -> Vec<RECT> {
    unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> BOOL {
        let frames = &mut *(param.0 as *mut Vec<RECT>);
        if let Some(r) = visible_frame(hwnd) {
            frames.push(r);
        }
        true.into()
    }
    let mut frames = Vec::<RECT>::new();
    // EnumWindows walks the top-level windows front to back. A failure here
    // must still leave manual selection available.
    unsafe {
        let _ = EnumWindows(
            Some(collect),
            LPARAM(std::ptr::addr_of_mut!(frames) as isize),
        );
    }
    frames
        .into_iter()
        .filter_map(|r| clipped(r, desktop))
        .collect()
}

pub(super) fn point([x, y]: Point, scale: f32) -> (i32, i32) {
    ((x * scale).round() as i32, (y * scale).round() as i32)
}

pub(super) fn window_at(frames: &[RECT], p: Point, scale: f32) -> Option<Rect> {
    let (x, y) = point(p, scale);
    let r = frames
        .iter()
        .find(|r| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y))?;
    Some([r.left, r.top, r.right - r.left, r.bottom - r.top].map(|v| v as f32 / scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Requires a partly exposed StarDesk manager. Hidden capture, no files or clipboard writes."]
    fn live_manager_bounds() -> Result<()> {
        let _runtime = crate::Runtime::new()?;
        native::register()?;
        let mut g = Gpu::new()?;
        let manager = unsafe { FindWindowW(w!("NingMeng123.StarDesk"), w!("StarDesk")) }?;
        let mut snip = Snip::open(&g, Utilities::default(), false)?;
        let target = visible_frame(manager)
            .and_then(|r| clipped(r, snip.desktop))
            .context("StarDesk manager must be visible")?;
        let k = snip.scale();
        let bar = snip.toolbar().bounds;
        let p = (target.top..target.bottom)
            .step_by(16)
            .find_map(|y| {
                (target.left..target.right).step_by(16).find_map(|x| {
                    let p = [x as f32 / k, y as f32 / k];
                    (!inside(bar, snip.ui_coords(p))
                        && snip.candidate(p).map(|r| pixels(r, k)) == Some(target))
                    .then_some(p)
                })
            })
            .context("StarDesk manager not found or fully covered")?;
        let owner = snip.window.screen.hwnd;
        for event in ["pointer", "down", "up"] {
            snip.event(&mut g, owner, event, p)?;
        }
        assert_eq!(snip.crop()?, target);
        let image = snip.export(&mut g)?;
        assert_eq!(image.w as i32, target.right - target.left);
        assert_eq!(image.h as i32, target.bottom - target.top);
        println!(
            "StarDesk {} × {} px at {:.0}% scale",
            image.w,
            image.h,
            k * 100.
        );
        Ok(())
    }

    #[test]
    fn front_visible_frame_wins_and_roundtrips_at_fractional_dpi() {
        let desktop = RECT {
            left: -1920,
            top: -37,
            right: 2560,
            bottom: 1600,
        };
        let front = clipped(
            RECT {
                left: -222,
                top: 104,
                right: 1639,
                bottom: 1307,
            },
            desktop,
        )
        .unwrap();
        let back = clipped(
            RECT {
                left: -2000,
                top: -49,
                right: 2600,
                bottom: 1620,
            },
            desktop,
        )
        .unwrap();
        assert_eq!(
            back,
            RECT {
                left: 0,
                top: 0,
                right: 4480,
                bottom: 1637
            }
        );
        for k in [1., 1.25, 1.5, 1.75, 2.] {
            let hit = |x: i32, y: i32| {
                window_at(&[front, back], [x as f32 / k, y as f32 / k], k).map(|r| pixels(r, k))
            };
            assert_eq!(hit(front.left, front.top), Some(front));
            assert_eq!(hit(front.right - 1, front.bottom - 1), Some(front));
            assert_eq!(hit(front.right, front.bottom - 1), Some(back));
            assert_eq!(hit(front.left - 1, front.top), Some(back));
            assert_eq!(hit(-1, 0), None);
        }
    }
}
