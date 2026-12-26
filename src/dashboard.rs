//! Grid coordinates belong to the contents of the custom card. They never
//! change the position or dimensions of the corresponding standalone windows.
use crate::{
    config::{group_name, Tile},
    gpu::Rect,
    monitor::Stats,
};

pub const COLS: usize = 12;
const MAX_HEIGHT: usize = 16;
const MAX_ROWS: usize = 1024;

fn minimum(key: &str) -> (usize, usize) {
    match key {
        "calendar" => (10, 7),
        "clock" | "note" => (5, 2),
        "down" | "up" => (5, 1),
        _ if group_name(key).is_some() => (6, 3),
        _ => (4, 1),
    }
}
pub fn rows(items: &[Tile]) -> usize {
    items.iter().map(|t| t.y + t.h).max().unwrap_or(0)
}
fn overlap(a: &Tile, b: &Tile) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

pub fn valid(items: &[Tile]) -> bool {
    items.iter().enumerate().all(|(i, tile)| {
        let (w, h) = minimum(&tile.key);
        (w..=COLS).contains(&tile.w)
            && (h..=MAX_HEIGHT).contains(&tile.h)
            && tile.x <= COLS - tile.w
            && tile.y <= MAX_ROWS - tile.h
            && items[..i]
                .iter()
                .all(|other| other.key != tile.key && !overlap(other, tile))
    })
}

#[derive(Default)]
pub struct Viewport {
    pub area: Rect,
    pub first: usize,
    pub limit: usize,
    visible: usize,
    grab: f32,
}
impl Viewport {
    pub fn fit(&mut self, area: Rect, total: usize, visible: usize) {
        self.area = area;
        self.visible = visible;
        self.limit = total.saturating_sub(visible);
        self.first = self.first.min(self.limit);
    }
    pub fn step(&mut self, amount: i32) -> bool {
        let was = self.first;
        self.first = self
            .first
            .saturating_add_signed(amount as isize)
            .min(self.limit);
        self.first != was
    }
    pub fn thumb(&self) -> (f32, f32) {
        let track = self.area[3] - 48.;
        let size =
            (track * self.visible as f32 / (self.visible + self.limit).max(1) as f32).max(9.);
        let y = self.area[1] + 24. + (track - size) * self.first as f32 / self.limit.max(1) as f32;
        (y, size)
    }
    pub fn scrub(&mut self, y: f32, start: bool) {
        let (top, size) = self.thumb();
        if start {
            self.grab = if (top..=top + size).contains(&y) {
                y - top
            } else {
                size / 2.
            };
        }
        let free = self.area[3] - 48. - size;
        if free > 0. {
            let t = (y - self.area[1] - 24. - self.grab) / free;
            self.first = (t.clamp(0., 1.) * self.limit as f32).round() as usize;
        }
    }
}

struct Drag {
    original: Vec<Tile>,
    index: usize,
    resize: bool,
    start: [f32; 2],
    unit: [f32; 2],
    first: usize,
}

#[derive(Default)]
pub struct Editor {
    pub tiles: Vec<Tile>,
    pub selected: Option<usize>,
    pub viewport: Viewport,
    pub unit: [f32; 2],
    pub reveal: bool,
    drag: Option<Drag>,
}

impl Editor {
    pub fn open(layout: &[Tile]) -> Self {
        Self {
            tiles: layout.to_vec(),
            ..Self::default()
        }
    }

    pub fn from_monitor(stats: &Stats) -> Self {
        let mut editor = Self::default();
        for key in ["cpu", "ram", "down", "up"] {
            editor.toggle(key);
        }
        for disk in stats.disks.iter().flatten() {
            editor.toggle(&format!("disk:{}", disk.letter));
        }
        editor.reveal = false;
        editor.selected = None;
        editor
    }

    pub fn toggle(&mut self, key: &str) {
        if let Some(i) = self.tiles.iter().position(|t| t.key == key) {
            self.tiles.remove(i);
            self.selected = None;
            return;
        }
        let (_, h) = minimum(key);
        let w = if key.starts_with("disk:") || key == "calendar" || group_name(key).is_some() {
            COLS
        } else {
            6
        };
        let mut tile = Tile {
            key: key.to_owned(),
            x: 0,
            y: 0,
            w,
            h,
        };
        // Prefer an existing open space over extending the canvas.
        for y in 0..=rows(&self.tiles).min(MAX_ROWS - h) {
            tile.y = y;
            for x in 0..=COLS - w {
                tile.x = x;
                if !self.tiles.iter().any(|a| overlap(a, &tile)) {
                    self.selected = Some(self.tiles.len());
                    self.tiles.push(tile);
                    self.reveal = true;
                    return;
                }
            }
        }
    }

    pub fn start(&mut self, index: usize, point: [f32; 2], resize: bool) {
        if index >= self.tiles.len() {
            return;
        }
        self.selected = Some(index);
        self.drag = Some(Drag {
            original: self.tiles.clone(),
            index,
            resize,
            start: point,
            unit: self.unit,
            first: self.viewport.first,
        });
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn finish(&mut self, cancel: bool) -> bool {
        if let Some(d) = self.drag.take() {
            if cancel {
                self.tiles = d.original;
                self.viewport.first = d.first;
            }
            return true;
        }
        false
    }

    pub fn motion(&mut self, point: [f32; 2]) -> bool {
        let Some(d) = self.drag.as_ref() else {
            return false;
        };
        let index = d.index;
        let old = &d.original[index];
        let mut target = old.clone();
        let dx = ((point[0] - d.start[0]) / d.unit[0].max(1.)).round() as isize;
        let dy = ((point[1] - d.start[1]) / d.unit[1].max(1.)).round() as isize
            + self.viewport.first as isize
            - d.first as isize;
        if d.resize {
            let (w, h) = minimum(&old.key);
            target.w = old.w.saturating_add_signed(dx).clamp(w, COLS - old.x);
            target.h = old.h.saturating_add_signed(dy).clamp(h, MAX_HEIGHT);
        } else {
            target.x = old.x.saturating_add_signed(dx).min(COLS - old.w);
            target.y = old
                .y
                .saturating_add_signed(dy)
                .min(rows(&d.original).max(self.viewport.visible.saturating_sub(old.h)));
        }
        if target == self.tiles[index] {
            return true;
        }
        // Always start from the press snapshot so dragging back also undoes
        // displacement. Equal tiles exchange places, others flow down.
        let mut next = d.original.clone();
        if !d.resize {
            if let Some(other) = next
                .iter_mut()
                .find(|t| t.x == target.x && t.y == target.y && t.w == target.w && t.h == target.h)
            {
                other.x = old.x;
                other.y = old.y;
            }
        }
        next[index] = target;
        let mut order: Vec<_> = (0..next.len()).collect();
        order.sort_by_key(|&i| (i != index, next[i].y, next[i].x));
        for (k, &i) in order.iter().enumerate() {
            let mut y = next[i].y;
            // An earlier tile may itself have moved down. Recheck until this
            // slot is free even if the list is no longer in row order.
            loop {
                next[i].y = y;
                let bottom = order[..k]
                    .iter()
                    .map(|&j| &next[j])
                    .filter(|t| overlap(t, &next[i]))
                    .map(|t| t.y + t.h)
                    .max();
                let Some(edge) = bottom else {
                    break;
                };
                y = edge;
            }
        }
        if rows(&next) <= MAX_ROWS {
            self.tiles = next;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn positions_snap_and_esc_restores_the_whole_grid() {
        let mut e = Editor::from_monitor(&Stats::default());
        let original = e.tiles.clone();
        e.unit = [30., 45.];
        e.start(0, [0., 0.], true);
        e.motion([183., 47.]);
        assert_eq!((e.tiles[0].w, e.tiles[0].h), (12, 2));
        assert!(valid(&e.tiles) && e.tiles[1].y >= 2);
        e.motion([0., 0.]);
        assert_eq!(e.tiles, original);
        e.motion([63., 100.]);
        assert_ne!(e.tiles, original);
        assert!(e.finish(true));
        assert_eq!(e.tiles, original);
        e.start(0, [0., 0.], false);
        e.motion([180., 0.]);
        e.finish(false);
        assert_eq!((e.tiles[0].x, e.tiles[1].x), (6, 0));
        assert!(valid(&e.tiles));
    }

    #[test]
    fn mixed_layout_migrates_and_survives_repeated_drag_and_resize() {
        let mut cfg: Config =
            serde_json::from_str(r#"{"widgets":["system"],"sizes":{"system":[296,171]}}"#).unwrap();
        assert!(cfg.custom_layout.is_empty());
        let mut e = Editor::from_monitor(&Stats::default());
        e.unit = [40., 50.];
        for key in [
            "disk:C",
            "disk:E",
            "note",
            "clock",
            "calendar",
            "apps:办公学习",
        ] {
            e.toggle(key);
        }
        for i in 0..e.tiles.len() {
            for resize in [true, false] {
                e.start(i, [0., 0.], resize);
                for pos in [[234., 156.], [-400., -999.], [870., 350.], [-103., -70.]] {
                    e.motion(pos);
                    assert!(valid(&e.tiles));
                }
                e.finish(false);
            }
        }
        cfg.custom_layout = e.tiles;
        let saved: Config = serde_json::from_slice(&serde_json::to_vec(&cfg).unwrap()).unwrap();
        assert_eq!(cfg.custom_layout, saved.custom_layout);
        assert_eq!(saved.sizes["system"], (296, 171));
        cfg.custom_layout[1].x = usize::MAX;
        assert!(!valid(&cfg.custom_layout));
    }

    #[test]
    fn card_scroll_is_clamped_and_scales_with_the_viewport() {
        let mut v = Viewport::default();
        v.fit([20., 40., 264., 180.], 21, 7);
        let (top, height) = v.thumb();
        v.scrub(top + height / 2., true);
        assert_eq!(v.first, 0);
        v.scrub(500., false);
        assert_eq!(v.first, 14);
        v.scrub(-20., false);
        assert_eq!(v.first, 0);
        v.step(9);
        v.fit(v.area, 5, 7);
        assert_eq!((v.limit, v.first), (0, 0));
    }
}
