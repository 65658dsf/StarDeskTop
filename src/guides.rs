//! Temporary desktop alignment guides. All coordinates here are physical
//! screen pixels. Only the two thin guide windows move during a gesture.
use super::*;
use windows::Win32::Graphics::Gdi::*;

struct Overlay(HWND);
impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
impl Overlay {
    fn new(w: i32, h: i32, draw: impl FnOnce(&mut [u32])) -> Result<Self> {
        ensure!(w > 0 && h > 0, "工作区尺寸无效");
        unsafe {
            let win = Self(CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                w,
                h,
                None,
                None,
                None,
                None,
            )?);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut ptr = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut ptr, None, 0)?;
            let pixels = std::slice::from_raw_parts_mut(ptr.cast::<u32>(), w as usize * h as usize);
            pixels.fill(0);
            draw(pixels);
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, bitmap.into());
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let res = UpdateLayeredWindow(
                win.0,
                None,
                None,
                Some(&SIZE { cx: w, cy: h }),
                Some(dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = SelectObject(dc, old);
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bitmap.into());
            res?;
            Ok(win)
        }
    }
    fn position(&self, at: Option<(i32, i32)>) {
        if cfg!(test) {
            return;
        }
        unsafe {
            if let Some((x, y)) = at {
                let _ = SetWindowPos(
                    self.0,
                    Some(HWND_TOPMOST),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            } else {
                let _ = ShowWindow(self.0, SW_HIDE);
            }
        }
    }
}

struct Layer {
    _grid: Overlay,
    vertical: Overlay,
    horizontal: Overlay,
}
impl Layer {
    fn new(r: RECT, step: i32) -> Result<Self> {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let grid = Overlay::new(w, h, |data| {
            for (y, row) in data.chunks_exact_mut(w as usize).enumerate() {
                let step = step as usize;
                if y % step == 0 {
                    row.fill(if y % (4 * step) == 0 {
                        0x50404a50
                    } else {
                        0x29232929
                    });
                }
                for x in (0..row.len()).step_by(step) {
                    row[x] = if y % step == 0 {
                        0x80727f80
                    } else if x % (4 * step) == 0 {
                        0x50404a50
                    } else {
                        0x29232929
                    };
                }
            }
        })?;
        let vertical = Overlay::new(3, h, |px| {
            for line in px.as_chunks_mut::<3>().0 {
                line.copy_from_slice(&[0x66370b43, 0xffff65db, 0x66370b43]);
            }
        })?;
        let horizontal = Overlay::new(w, 3, |px| {
            for (i, line) in px.chunks_exact_mut(w as usize).enumerate() {
                line.fill(if i == 1 { 0xffff65db } else { 0x66370b43 });
            }
        })?;
        grid.position(Some((r.left, r.top)));
        Ok(Self {
            _grid: grid,
            vertical,
            horizontal,
        })
    }
}

#[derive(Clone, Copy)]
struct Axis {
    start: i32,
    end: i32,
    step: i32,
    tolerance: i32,
}
impl Axis {
    fn snap(
        self,
        bounds: (i32, i32),
        edge: i32,
        delta: i32,
        peers: impl Iterator<Item = (i32, i32)>,
    ) -> (i32, Option<i32>) {
        let (lo, hi) = bounds;
        let moving = edge == 0;
        let mut best: Option<(i32, i32)> = None;
        let mut consider = |anchor: i32, line: i32| {
            let adjustment = line - (anchor + delta);
            if adjustment.abs() > self.tolerance || (delta == 0 && adjustment != 0) {
                return;
            }
            if (edge <= 0 && lo + delta + adjustment < self.start)
                || (edge >= 0 && hi + delta + adjustment > self.end)
            {
                return;
            }
            if best.is_none_or(|(distance, _)| adjustment.abs() < distance.abs()) {
                best = Some((adjustment, line));
            }
        };
        for (a, b) in std::iter::once((self.start, self.end)).chain(peers) {
            if edge <= 0 {
                consider(lo, a);
                consider(lo, b);
            }
            if edge >= 0 {
                consider(hi, b);
                consider(hi, a);
            }
            let center_anchor = match edge {
                -1 => lo,
                1 => hi,
                _ => (lo + hi) / 2,
            };
            consider(center_anchor, (a + b) / 2);
        }
        if let Some((diff, line)) = best {
            return (delta + diff, Some(line));
        }
        let anchor = if edge > 0 { hi } else { lo };
        let pos = anchor + delta;
        let line =
            self.start + ((pos - self.start + self.step / 2).div_euclid(self.step)) * self.step;
        if delta != 0
            && (line - pos).abs() <= self.tolerance / 2
            && line >= self.start
            && line <= self.end
            && (!moving || line + hi - lo <= self.end)
        {
            return (line - anchor, Some(line));
        }
        (delta, None)
    }
}

pub struct Guides {
    area: RECT,
    peers: Vec<RECT>,
    step: i32,
    tolerance: i32,
    layer: Option<Layer>,
    lines: (Option<i32>, Option<i32>),
}
impl Guides {
    pub fn new(peers: Vec<RECT>) -> Self {
        let area = native::workarea();
        let scale = native::scale();
        let step = (24. * scale).round() as i32;
        let layer = Layer::new(area, step).ok();
        Self {
            area,
            peers,
            step,
            tolerance: (6. * scale).round() as i32,
            layer,
            lines: (None, None),
        }
    }
    #[cfg(test)]
    pub fn has_overlay(&self) -> bool {
        self.layer.is_some()
    }
    pub fn align(
        &mut self,
        r: RECT,
        edges: native::Edges,
        delta: (i32, i32),
        key: &str,
        free: bool,
    ) -> (i32, i32) {
        let a = self.area;
        let mut result = delta;
        let mut lines = (None, None);
        if !free {
            let x = Axis {
                start: a.left,
                end: a.right,
                step: self.step,
                tolerance: self.tolerance,
            };
            let y = Axis {
                start: a.top,
                end: a.bottom,
                ..x
            };
            let moving = edges == native::Edges::default();
            if moving || edges.0 != 0 {
                (result.0, lines.0) = x.snap(
                    (r.left, r.right),
                    edges.0,
                    delta.0,
                    self.peers.iter().map(|p| (p.left, p.right)),
                );
            }
            if moving || edges.1 != 0 {
                (result.1, lines.1) = y.snap(
                    (r.top, r.bottom),
                    edges.1,
                    delta.1,
                    self.peers.iter().map(|p| (p.top, p.bottom)),
                );
            }
            if !moving {
                let final_rect = edges.resize(r, result, key);
                if lines
                    .0
                    .is_some_and(|p| p != final_rect.left && p != final_rect.right)
                {
                    lines.0 = None;
                }
                if lines
                    .1
                    .is_some_and(|p| p != final_rect.top && p != final_rect.bottom)
                {
                    lines.1 = None;
                }
            }
        }
        if self.lines != lines {
            if let Some(layer) = &self.layer {
                layer
                    .vertical
                    .position(lines.0.map(|x| (x.min(a.right - 1) - 1, a.top)));
                layer
                    .horizontal
                    .position(lines.1.map(|y| (a.left, y.min(a.bottom - 1) - 1)));
            }
            self.lines = lines;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AXIS: Axis = Axis {
        start: 0,
        end: 1200,
        step: 24,
        tolerance: 6,
    };

    #[test]
    fn move_uses_screen_and_peer_edges_centers_and_grid() {
        let snap = |d| AXIS.snap((100, 300), 0, d, [(420, 740)].into_iter());
        assert_eq!(snap(-98), (-100, Some(0)));
        assert_eq!(snap(897), (900, Some(1200)));
        assert_eq!(snap(118), (120, Some(420)));
        assert_eq!(snap(379), (380, Some(580)));
        assert_eq!(snap(405), (400, Some(600)));
        assert_eq!(snap(19), (20, Some(120)));
        assert_eq!(snap(9), (9, None));
        assert_eq!(snap(0), (0, None));
    }

    #[test]
    fn resize_only_aligns_grabbed_edge_and_favors_a_peer_over_grid() {
        let snap = |e, d| AXIS.snap((100, 300), e, d, [(435, 740)].into_iter());
        assert_eq!(snap(1, 132), (135, Some(435)));
        assert_eq!(snap(-1, 132), (132, None));
        assert_eq!(snap(-1, -98), (-100, Some(0)));
        assert_eq!(snap(1, 58), (60, Some(360)));
        assert_eq!(snap(1, 286), (287, Some(587)));
        assert_eq!(snap(1, 301), (300, Some(600)));
    }
}
