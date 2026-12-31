//! Offline weather locations. List indices are transient, only the selected
//! name and coordinates are persisted so a data update cannot move a user.
use std::sync::LazyLock;

pub struct Place {
    pub name: &'static str,
    aliases: &'static str,
    parent: Option<usize>,
    pub point: Option<[i32; 2]>,
}

pub static PLACES: LazyLock<Vec<Place>> = LazyLock::new(|| {
    let mut path = Vec::new();
    let mut rows = Vec::new();
    for line in include_str!("../../ui/weather-places.tsv").lines() {
        let content = line.trim_start_matches('\t');
        path.truncate(line.len() - content.len());
        let mut fields = content.split('\t');
        rows.push(Place {
            name: fields.next().unwrap(),
            aliases: fields.next().unwrap_or_default(),
            parent: path.last().copied(),
            point: fields.next().map(|lat| {
                [
                    lat.parse().unwrap(),
                    fields.next().unwrap().parse().unwrap(),
                ]
            }),
        });
        path.push(rows.len() - 1);
    }
    rows
});

fn path_to(index: usize) -> Vec<usize> {
    let mut path: Vec<_> = std::iter::successors(Some(index), |&i| PLACES[i].parent).collect();
    path.reverse();
    path
}

pub fn has_children(index: usize) -> bool {
    PLACES
        .get(index + 1)
        .is_some_and(|p| p.parent == Some(index))
}

pub fn description(index: usize) -> String {
    path_to(index)
        .iter()
        .map(|&i| PLACES[i].name)
        .collect::<Vec<_>>()
        .join("  /  ")
}

pub fn display_name(index: usize) -> String {
    let place = &PLACES[index];
    match place.parent.map(|i| &PLACES[i]) {
        Some(city) if city.point.is_some() => format!("{} · {}", city.name, place.name),
        _ => place.name.into(),
    }
}

/// Older clients may keep the display name but drop city_point when saving.
/// Never guess between homonyms, particularly cities abroad.
pub fn resolve(city: &str, point: Option<[i32; 2]>) -> Option<usize> {
    let city = city.trim();
    if city.is_empty() {
        return None;
    }
    let (parent, name) = city
        .split_once('·')
        .map_or((None, city), |(a, b)| (Some(a.trim()), b.trim()));
    let mut matches = PLACES.iter().enumerate().filter(|(_, p)| {
        p.point.is_some()
            && point.is_none_or(|coords| p.point == Some(coords))
            && (p.name.eq_ignore_ascii_case(name)
                || (point.is_none() && parent.is_none() && p.name.strip_suffix('市') == Some(name)))
            && parent.is_none_or(|city| p.parent.is_some_and(|i| PLACES[i].name == city))
    });
    let found = matches.next()?.0;
    matches.next().is_none().then_some(found)
}

/// Find a nearby catalog point locally. Never return the device coordinates.
pub fn nearest(lat: f64, lon: f64) -> Option<usize> {
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    let scale = lat.to_radians().cos();
    let mut best = None;
    let mut limit = (100.0_f64 / 111.2).powi(2);
    for (i, place) in PLACES.iter().enumerate() {
        let Some([y, x]) = place.point else { continue };
        let dy = f64::from(y) / 10_000. - lat;
        if dy.abs() > 1. {
            continue;
        }
        let dx = (f64::from(x) / 10_000. - lon).abs();
        let distance = dy * dy + (dx.min(360. - dx) * scale).powi(2);
        if distance < limit {
            best = Some(i);
            limit = distance;
        }
    }
    best
}

impl Place {
    fn matches(&self, word: &str) -> bool {
        self.name.contains(word) || self.aliases.contains(word)
    }

    fn score(&self, query: &str) -> Option<u8> {
        if !self.matches(query) {
            None
        } else if self.name == query || self.aliases.split_whitespace().any(|s| s == query) {
            Some(0)
        } else if self.name.starts_with(query) || self.aliases.starts_with(query) {
            Some(1)
        } else {
            Some(2)
        }
    }
}

#[derive(Default)]
pub struct CityPicker {
    pub path: Vec<usize>,
    pub level: usize,
    pub items: Vec<usize>,
    pub reveal: Option<usize>,
    pub query: String,
    pub clearing: bool,
    pub automatic: bool,
}

impl CityPicker {
    pub fn open(city: &str, point: Option<[i32; 2]>) -> Self {
        let mut picker = Self::default();
        if let Some(i) = resolve(city, point) {
            picker.choose(i);
        } else {
            picker.browse(0);
        }
        picker
    }

    pub fn browse(&mut self, level: usize) {
        self.query.clear();
        self.level = level.min(self.path.len());
        let parent = self.path[..self.level].last().copied();
        self.items = PLACES
            .iter()
            .enumerate()
            .filter_map(|(i, row)| (row.parent == parent).then_some(i))
            .collect();
        // A district list always lets the user switch back to city-wide weather.
        if let Some(city) = parent.filter(|&i| PLACES[i].point.is_some()) {
            self.items.insert(0, city);
        }
        self.reveal = self
            .path
            .get(self.level)
            .and_then(|id| self.items.iter().position(|v| v == id));
    }

    pub fn choose(&mut self, index: usize) {
        self.clearing = false;
        self.path = path_to(index);
        self.browse(if has_children(index) {
            self.path.len()
        } else {
            self.path.len() - 1
        });
    }

    pub fn search(&mut self, text: String) {
        self.query = text;
        self.clearing = false;
        let lower = self.query.to_lowercase();
        let words: Vec<_> = lower.split_whitespace().collect();
        if words.is_empty() {
            self.browse(self.level);
            return;
        }
        let compact = words.concat();
        self.reveal = None;
        let mut hits = Vec::new();
        for (i, place) in PLACES.iter().enumerate() {
            let score = place.score(&compact).or_else(|| {
                // A qualifier can disambiguate e.g. “北京 朝阳” or “Paris France”.
                (words.len() > 1
                    && words.iter().any(|w| place.matches(w))
                    && words.iter().all(|w| {
                        std::iter::successors(Some(i), |&p| PLACES[p].parent)
                            .any(|p| PLACES[p].matches(w))
                    }))
                .then_some(3)
            });
            if let Some(rank) = score {
                hits.push((rank, place.point.is_none(), i));
            }
        }
        hits.sort_unstable();
        self.items = hits.into_iter().map(|(_, _, i)| i).collect();
    }

    pub fn selected(&self) -> Option<usize> {
        self.path
            .last()
            .copied()
            .filter(|&i| PLACES[i].point.is_some())
    }

    pub fn can_save(&self, settings: &crate::config::Studio) -> bool {
        self.query.is_empty()
            && (self.automatic
                || self.clearing
                || self.selected().is_some()
                || (!settings.manual_weather && self.path.is_empty()))
    }

    pub fn selection(&self) -> Option<(String, Option<[i32; 2]>)> {
        if self.clearing {
            return Some((String::new(), None));
        }
        let i = self.selected().filter(|_| self.query.is_empty())?;
        Some((display_name(i), PLACES[i].point))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_pingba_with_or_without_saved_coordinates() {
        let i = resolve("安顺市 · 平坝区", None).unwrap();
        assert_eq!(PLACES[i].point, Some([264060, 1062558]));
        assert_eq!(nearest(26.4059, 106.2561), Some(i));
        assert_eq!(resolve("安顺市·平坝区", None), Some(i));
        assert_eq!(nearest(f64::NAN, 106.), None);
        assert_eq!(nearest(0., 0.), None);
        assert_eq!(resolve("London", None), None);
        let old = CityPicker::open("安顺市 · 平坝区", None);
        assert_eq!(old.selected(), Some(i));
    }

    fn choose(picker: &mut CityPicker, name: &str) {
        picker.choose(
            *picker
                .items
                .iter()
                .find(|&&i| PLACES[i].name == name)
                .unwrap(),
        );
    }

    #[test]
    fn every_leaf_has_valid_coordinates() {
        for (i, row) in PLACES.iter().enumerate() {
            assert!(!row.name.is_empty());
            if let Some([lat, lon]) = row.point {
                assert!((-900_000..=900_000).contains(&lat));
                assert!((-1_800_000..=1_800_000).contains(&lon));
                assert!(display_name(i).chars().count() <= 80);
            } else {
                assert!(has_children(i), "{}", row.name);
            }
        }
    }

    #[test]
    fn city_is_enough_and_switching_provinces_drops_district() {
        let mut picker = CityPicker::open("unlisted-city-for-migration-test", None);
        assert!(picker.path.is_empty());
        choose(&mut picker, "中国");
        choose(&mut picker, "广东省");
        assert!(picker.selection().is_none());
        choose(&mut picker, "深圳市");
        assert_eq!(picker.selection().unwrap().0, "深圳市");
        choose(&mut picker, "南山区");
        let (name, point) = picker.selection().unwrap();
        assert_eq!(name, "深圳市 · 南山区");
        assert_eq!(CityPicker::open(&name, point).path, picker.path);
        picker.choose(picker.items[0]);
        assert_eq!(picker.selection().unwrap().0, "深圳市");
        picker.browse(1);
        choose(&mut picker, "浙江省");
        assert!(picker.selection().is_none());
        choose(&mut picker, "杭州市");
        choose(&mut picker, "西湖区");
        assert_ne!(picker.selection().unwrap().1, point);
    }

    #[test]
    fn searches_are_global_and_require_a_result_click() {
        let mut picker = CityPicker::open("", None);
        picker.search("朝阳区".into());
        let results: Vec<_> = picker.items.iter().map(|&i| description(i)).collect();
        assert!(results.iter().any(|s| s.contains("北京市")));
        assert!(results.iter().any(|s| s.contains("长春市")));
        picker.search("深圳南山".into());
        choose(&mut picker, "南山区");
        assert_eq!(picker.selection().unwrap().0, "深圳市 · 南山区");
        picker.search("BEI JING".into());
        assert!(picker.selection().is_none());
        choose(&mut picker, "北京市");
        choose(&mut picker, "海淀区");
        assert_eq!(picker.path.len(), 3);
        picker.search("London Canada".into());
        choose(&mut picker, "London");
        assert_eq!(PLACES[picker.path[0]].name, "加拿大");
        picker.search("no-such-city-1234".into());
        assert!(picker.items.is_empty() && picker.selection().is_none());
    }
}
