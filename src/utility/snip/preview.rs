//! Selection chrome is drawn only for the overlay, never by the exporter.
use super::*;

const LILAC: u32 = 0xb0abff;
const SHADE: u32 = 0x060b19;

fn overlaps([x, y, w, h]: Rect, [a, b, c, d]: Rect) -> bool {
    x < a + c && a < x + w && y < b + d && b < y + h
}

// A window snapped to the right half of the screen starts directly under
// the mode switcher. Try both corners before moving the label down.
fn size_label([x, y, w, h]: Rect, [sx, sy, sw, sh]: Rect, avoid: &[Rect]) -> Rect {
    let label = |a: f32, b: f32| {
        [
            a.clamp(sx, (sx + sw - 116.).max(sx)),
            b.clamp(sy, (sy + sh - 25.).max(sy)),
            116.,
            25.,
        ]
    };
    let (left, top) = if y >= sy + 34. {
        (x, y - 33.)
    } else {
        (x + 10., y + 10.)
    };
    let preferred = label(left, top);
    [
        preferred,
        label(x + w - 126., top),
        label(left, y + h + 8.),
        label(left, y + h - 35.),
    ]
    .into_iter()
    .find(|&r| !avoid.iter().any(|&a| overlaps(r, a)))
    .unwrap_or(preferred)
}

pub(super) fn outline(
    g: &mut Gpu,
    [sw, sh]: Point,
    work: Rect,
    r: Rect,
    scale: f32,
    handles: bool,
    avoid: &[Rect],
) {
    let [x, y, w, h] = r;
    for mask in [
        [0., 0., sw, y],
        [0., y + h, sw, (sh - y - h).max(0.)],
        [0., y, x, h],
        [x + w, y, (sw - x - w).max(0.), h],
    ] {
        g.fill(mask, 0., SHADE, 0.58);
    }
    let points = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    for i in 0..4 {
        let (a, b) = (points[i], points[(i + 1) % 4]);
        g.stroke(a, b, 3., ACCENT, 1.);
        g.stroke(a, b, 1., LILAC, 1.);
    }
    if handles {
        for ([cx, cy], _) in grips(r) {
            let grip = [cx - 4., cy - 4., 8., 8.];
            g.fill(grip, 2.5, WHITE, 1.);
            g.border(grip, 2.5, ACCENT, 1.);
        }
    }
    let b = pixels(r, scale);
    let label = format!("{} × {}", b.right - b.left, b.bottom - b.top);
    let chip = size_label(r, work, avoid);
    g.fill(chip, 8., BASE, 0.97);
    g.border(chip, 8., LILAC, 0.5);
    g.private_text(chip, &label, 12, 3, WHITE);
}

const ZOOM: i32 = 8;
const COLS: i32 = 17;
const ROWS: i32 = 13;
const WIDTH: f32 = (COLS * ZOOM) as f32 + 16.;
const HEIGHT: f32 = (ROWS * ZOOM) as f32 + 86.;

fn place([px, py]: Point, [x, y, w, h]: Rect, avoid: Rect) -> Rect {
    let right = px + 18.;
    let left = px - WIDTH - 18.;
    let below = py + 18.;
    let above = py - HEIGHT - 18.;
    for (a, b) in [(right, below), (left, below), (right, above), (left, above)] {
        if a >= x
            && b >= y
            && a + WIDTH <= x + w
            && b + HEIGHT <= y + h
            && !overlaps([a, b, WIDTH, HEIGHT], avoid)
        {
            return [a, b, WIDTH, HEIGHT];
        }
    }
    let a = if right + WIDTH <= x + w { right } else { left };
    let b = if below + HEIGHT <= y + h {
        below
    } else {
        above
    };
    [
        a.clamp(x, (x + w - WIDTH).max(x)),
        b.clamp(y, (y + h - HEIGHT).max(y)),
        WIDTH,
        HEIGHT,
    ]
}

pub(super) struct Lens {
    pub(super) bounds: Rect,
    pixel: (i32, i32),
    position: POINT,
    color: u32,
    size: (i32, i32),
}

impl Snip {
    pub(super) fn sample(&self, p: Point) -> Option<u32> {
        let (x, y) = picker::point(p, self.scale());
        self.source.color(x, y)
    }
    pub(super) fn lens(&self, p: Point, avoid: Rect) -> Option<Lens> {
        Some(Lens {
            bounds: place(self.ui_coords(p), self.work, avoid),
            pixel: picker::point(p, self.scale()),
            position: self.screen_point(p),
            color: self.sample(p)?,
            size: self.source.size(),
        })
    }
}
impl Lens {
    pub(super) fn paint(&self, g: &mut Gpu, image: &Snapshot) {
        let [x, y, w, h] = self.bounds;
        g.fill([x - 2., y + 3., w + 4., h + 2.], 15., SHADE, 0.32);
        g.fill(self.bounds, 14., BASE, 1.);
        g.border(self.bounds, 14., WHITE, 0.26);
        // Sample the frozen source at 96 dpi. Clip the source at screen edges
        // without shifting the cursor away from the center pixel.
        let (px, py) = self.pixel;
        let (left, top) = (px - COLS / 2, py - ROWS / 2);
        let (sx, sy) = (left.max(0), top.max(0));
        let sw = (left + COLS).min(self.size.0) - sx;
        let sh = (top + ROWS).min(self.size.1) - sy;
        let panel = [x + 8., y + 8., (COLS * ZOOM) as f32, (ROWS * ZOOM) as f32];
        g.fill(panel, 0., SHADE, 1.);
        g.draw_capture_region(
            image,
            [
                panel[0] + ((sx - left) * ZOOM) as f32,
                panel[1] + ((sy - top) * ZOOM) as f32,
                (sw * ZOOM) as f32,
                (sh * ZOOM) as f32,
            ],
            Some([sx, sy, sw, sh].map(|v| v as f32)),
        );
        g.border(panel, 0., WHITE, 0.18);
        let cx = x + w / 2.;
        let cy = panel[1] + panel[3] / 2.;
        for (a, b) in [
            ([panel[0], cy], [cx - 5., cy]),
            ([cx + 5., cy], [panel[0] + panel[2], cy]),
            ([cx, panel[1]], [cx, cy - 5.]),
            ([cx, cy + 5.], [cx, panel[1] + panel[3]]),
        ] {
            g.stroke(a, b, 2., SHADE, 0.65);
            g.stroke(a, b, 1., LILAC, 1.);
        }
        g.border([cx - 5., cy - 5., 10., 10.], 0., SHADE, 1.);
        g.border([cx - 4., cy - 4., 8., 8.], 0., WHITE, 1.);
        let row = panel[1] + panel[3] + 5.;
        g.text([x + 11., row, 38., 21.], "坐标", 12, 0, SUB, 1.);
        g.private_text(
            [x + 44., row, w - 55., 21.],
            &format!("{}, {}", self.position.x, self.position.y),
            12,
            8,
            WHITE,
        );
        let swatch = [x + 12., row + 25., 14., 14.];
        g.fill(swatch, 4., self.color, 1.);
        g.border(swatch, 4., WHITE, 0.48);
        g.private_text(
            [x + 30., row + 21., w - 41., 22.],
            &format!("#{:06X}", self.color),
            13,
            9,
            WHITE,
        );
        g.text([x, row + 44., w, 22.], "Ctrl+C 复制色值", 12, 2, SUB, 1.);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lens_and_size_stay_visible_near_edges_and_toolbar() {
        let work = [1280., 10., 1280., 710.];
        let bar = [1727., 34., 386., 90.];
        for point in [[1280., 10.], [2559., 719.], [1710., 50.], [2117., 18.]] {
            let lens = place(point, work, bar);
            assert!(!overlaps(lens, bar));
            assert!(!inside(lens, point));
            assert!(lens[0] >= work[0] && lens[0] + WIDTH <= work[0] + work[2]);
            assert!(lens[1] >= work[1] && lens[1] + HEIGHT <= work[1] + work[3]);
            let label = size_label([1920., 10., 640., 710.], work, &[bar, lens]);
            assert!(!overlaps(label, bar) && !overlaps(label, lens));
        }
        let label = size_label([200., 0., 1670., 540.], work, &[bar]);
        assert!(label[0] >= work[0] && label[1] >= work[1]);
    }
}
