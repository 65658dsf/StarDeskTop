//! The management card and desktop window share a live sample, but can be
//! different sizes and have independent disk pages.
use super::{Painter, Rect, DARK, WHITE};
use crate::monitor::{Disk, Network};

pub(super) const CYAN: u32 = 0x7bdde9;
pub(super) const LILAC: u32 = 0xb4a3ff;
pub(super) const BLUE: u32 = 0x93c5ff;
pub(super) const RIGHT: u8 = 8;

#[derive(Default)]
pub struct Pages {
    index: usize,
    count: usize,
}
impl Pages {
    pub fn step(&mut self, by: i32) {
        self.index = (self.index as i32 + by).rem_euclid(self.count.max(1) as i32) as usize;
    }
    fn update(&mut self, total: usize, rows: usize) {
        self.count = total.div_ceil(rows);
        self.index = self.index.min(self.count.saturating_sub(1));
    }
}

struct Layout {
    bar: f32,
    network_y: f32,
    network_h: f32,
    disk_y: f32,
    heading: f32,
    rows: usize,
    row_h: f32,
    full: bool,
}
impl Layout {
    fn new(h: f32, count: usize) -> Self {
        let full = h >= 184.;
        let (bar, network_y, network_h, disk_y, minimum) = if full {
            (25., 40., 34., 83., 26.)
        } else if h >= 145. {
            (21., 31., 28., 64., 20.)
        } else if h >= 108. {
            (19., 27., 25., 56., 17.)
        } else {
            (16., 23., 22., 48., 16.)
        };
        let available = h - disk_y;
        let heading = if full {
            23.
        } else if h >= 145. || available < minimum * count as f32 {
            21.
        } else {
            0.
        };
        let rows = ((available - heading) / minimum).floor().max(1.) as usize;
        let row_h = ((available - heading) / count.min(rows).max(1) as f32).min(if full {
            46.
        } else {
            28.
        });
        Self {
            bar,
            network_y,
            network_h,
            disk_y,
            heading,
            rows,
            row_h,
            full,
        }
    }
}

pub(super) fn speed(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "B/s";
    for suffix in ["KB/s", "MB/s", "GB/s", "TB/s"] {
        if value < 1024. {
            break;
        }
        value /= 1024.;
        unit = suffix;
    }
    if unit == "B/s" || value >= 100. {
        format!("{value:.0} {unit}")
    } else {
        format!("{value:.1} {unit}")
    }
}

// Match Explorer's binary units. Keep both numbers in the same unit even
// when the used amount is much smaller than the drive's capacity.
pub(super) fn capacity(disk: &Disk) -> String {
    let mut factor = 1.;
    let mut unit = "B";
    for suffix in ["KB", "MB", "GB", "TB", "PB", "EB"] {
        if disk.total as f64 / factor < 1024. {
            break;
        }
        factor *= 1024.;
        unit = suffix;
    }
    let number = |bytes| {
        let n = bytes as f64 / factor;
        if n == 0. || n >= 100. || unit == "B" {
            format!("{n:.0}")
        } else if n < 0.01 {
            "<0.01".to_owned()
        } else if n < 10. {
            format!("{n:.2}")
        } else {
            format!("{n:.1}")
        }
    };
    format!("{} / {} {unit}", number(disk.used), number(disk.total))
}

impl Painter<'_, '_> {
    pub(super) fn gauge(&self, [x, y, w, h]: Rect, fraction: f32, tint: u32) {
        self.g.fill([x, y, w, h], h / 2., self.g.fg, 0.14);
        if fraction > 0. {
            self.g
                .fill([x, y, (w * fraction).max(1.), h], h / 2., tint, 1.);
        }
    }

    pub(super) fn status(&mut self, [x, y, w, h]: Rect, desktop: bool) {
        let stats = self.m.stats;
        let disks = stats.disks.as_deref().unwrap_or_default();
        let l = Layout::new(h, disks.len());
        let text = if l.full { 13 } else { 12 };
        let fg = self.g.fg;
        let gap = if w >= 210. { 20. } else { 12. };
        let col = (w - gap) * 0.5;
        for (left, icon, name, pct, tint) in [
            (x, "cpu", "CPU", stats.cpu, CYAN),
            (x + col + gap, "memory-stick", "内存", stats.ram, LILAC),
        ] {
            let pad = if col >= 94. {
                self.g.icon(
                    icon,
                    left,
                    y + l.bar / 2. - 8.,
                    15.,
                    if fg == WHITE { tint } else { DARK },
                );
                20.
            } else {
                0.
            };
            self.label([left + pad, y, 33., l.bar], name, text, 1);
            self.label(
                [left + col - 44., y, 44., l.bar],
                &pct.map_or_else(|| "—".to_owned(), |v| format!("{v}%")),
                text,
                RIGHT | 1,
            );
            self.gauge(
                [left, y + l.bar + 1., col, if l.full { 5. } else { 3. }],
                pct.unwrap_or(0) as f32 / 100.,
                tint,
            );
        }
        self.throughput([x, y + l.network_y, w, l.network_h]);
        let pages = if desktop {
            &mut self.u.desktop_disks
        } else {
            &mut self.u.preview_disks
        };
        pages.update(disks.len(), l.rows);
        let (page, count) = (pages.index, pages.count);
        let top = y + l.disk_y;
        if disks.is_empty() {
            self.soft(
                [x, top, w, 24.],
                if stats.disks.is_none() {
                    "正在读取磁盘…"
                } else {
                    "暂无可用磁盘"
                },
            );
            return;
        }
        if l.heading > 0. {
            let mut left = x;
            if w >= 212. || count <= 1 {
                self.g
                    .icon("hard-drive", x, top + l.heading / 2. - 7.5, 15., fg);
                left += 20.;
            }
            self.label([left, top, 32., l.heading], "磁盘", 12, 1);
            if count > 1 {
                let right = x + w;
                if right - left >= 202. {
                    self.g.text(
                        [left + 36., top, 76., l.heading],
                        "已用 / 总容量",
                        11,
                        0,
                        fg,
                        0.72,
                    );
                }
                self.button(
                    [right - 88., top, 23., l.heading],
                    "diskPage",
                    "-1",
                    "chevron-left",
                );
                self.label(
                    [right - 65., top, 42., l.heading],
                    &format!("{}/{}", page + 1, count),
                    11,
                    2,
                );
                self.button(
                    [right - 23., top, 23., l.heading],
                    "diskPage",
                    "1",
                    "chevron-right",
                );
            } else {
                self.g.text(
                    [x + w - 92., top, 92., l.heading],
                    "已用 / 总容量",
                    11,
                    RIGHT,
                    fg,
                    0.72,
                );
            }
        }
        for (row, disk) in disks.iter().skip(page * l.rows).take(l.rows).enumerate() {
            let r = [x, top + l.heading + row as f32 * l.row_h, w, l.row_h];
            self.drive(r, disk, l.full);
        }
    }

    fn throughput(&mut self, r: Rect) {
        let [x, y, w, h] = r;
        let fg = self.g.fg;
        self.g.fill(r, (h * 0.32).min(11.), fg, 0.075);
        let (down, up) = match self.m.stats.network {
            Network::Rate { down, up } => (speed(down), speed(up)),
            Network::Waiting => ("—".to_owned(), "—".to_owned()),
            ref state => {
                let label = if *state == Network::Offline {
                    "网络未连接"
                } else {
                    "网速暂不可用"
                };
                self.label(r, label, 11, 2);
                return;
            }
        };
        let mid = x + w * 0.5;
        self.g.fill([mid, y + h * 0.24, 1., h * 0.52], 0., fg, 0.18);
        let names = w >= 238.;
        let pad = if w >= 210. { 8. } else { 4. };
        let size = if w < 196. || h < 28. || (names && w < 254.) {
            11
        } else {
            12
        };
        for (left, icon, name, rate, tint) in [
            (x, "arrow-down", "下载", down, CYAN),
            (mid, "arrow-up", "上传", up, LILAC),
        ] {
            self.g.icon(
                icon,
                left + pad,
                y + h / 2. - 7.5,
                15.,
                if fg == WHITE { tint } else { DARK },
            );
            if names {
                self.g
                    .text([left + pad + 17., y, 26., h], name, 11, 0, fg, 0.86);
            }
            let offset = pad + if names { 44. } else { 16. };
            self.label(
                [left + offset, y, w * 0.5 - offset - pad, h],
                &rate,
                size,
                RIGHT | 1,
            );
        }
    }

    fn drive(&mut self, [x, y, w, h]: Rect, disk: &Disk, full: bool) {
        let used = disk.used as f32 / disk.total as f32;
        let tint = if used >= 0.95 {
            0xff8b93
        } else if used >= 0.85 {
            0xffc776
        } else {
            BLUE
        };
        let wide = w >= 210.;
        let size = if full && wide { 12 } else { 11 };
        let line = if full { h - 8. } else { h };
        let letter = if wide {
            format!("{} 盘", disk.letter)
        } else {
            format!("{}:", disk.letter)
        };
        self.label([x, y, 33., line], &letter, size, 1);
        let pct_w = if wide { 42. } else { 35. };
        self.g.text(
            [x + 20., y, w - 20. - pct_w, line],
            &capacity(disk),
            size,
            RIGHT,
            self.g.fg,
            0.85,
        );
        self.label(
            [x + w - pct_w, y, pct_w, line],
            &format!("{:.0}%", used * 100.),
            size,
            RIGHT | 1,
        );
        if full {
            self.gauge([x, y + line, w, 4.], used, tint);
        } else if wide {
            self.gauge([x + 36., y + h / 2. - 2., w - 178., 4.], used, tint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_rates_use_consistent_units() {
        assert_eq!(speed(0), "0 B/s");
        assert_eq!(speed(888), "888 B/s");
        assert_eq!(speed(1536), "1.5 KB/s");
        assert_eq!(speed(3 << 20), "3.0 MB/s");
        assert_eq!(speed(1 << 30), "1.0 GB/s");
        let disk = Disk {
            letter: 'C',
            used: 213 << 30,
            total: 300 << 30,
        };
        assert_eq!(capacity(&disk), "213 / 300 GB");
        assert_eq!(
            capacity(&Disk {
                used: 1 << 39,
                total: 2 << 40,
                ..disk
            }),
            "0.50 / 2.00 TB"
        );
    }

    #[test]
    fn all_disks_are_reachable_and_fit_even_at_minimum_height() {
        for h in 90..400 {
            for n in 1..=26 {
                let l = Layout::new(h as f32, n);
                assert!(l.row_h >= 16.);
                assert!(l.disk_y + l.heading + l.row_h * l.rows.min(n) as f32 <= h as f32 + 0.01);
                if n > l.rows {
                    assert!(l.heading >= 20.);
                }
            }
        }
        for h in 151..500 {
            assert!(Layout::new(h as f32 - 55., 3).rows >= 3);
        }
        let mut p = Pages::default();
        p.update(7, 3);
        p.step(-1);
        assert_eq!(p.index, 2);
        p.step(1);
        assert_eq!(p.index, 0);
        p.step(1);
        p.update(2, 3);
        assert_eq!(p.index, 0);
        p.update(0, 1);
        p.step(1);
        assert_eq!(p.index, 0);
    }
}
