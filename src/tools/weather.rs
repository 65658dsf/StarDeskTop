use super::*;
mod met;
use crate::studio::places::{resolve, PLACES};
use crate::update::net;
use anyhow::Context;
use serde_json::Value;
use std::sync::mpsc;

fn url_component(s: &str) -> String {
    let mut out = String::new();
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
fn weather_code(n: u64) -> &'static str {
    match n {
        0 => "晴",
        1 => "晴间多云",
        2 => "多云",
        3 => "阴",
        45 | 48 => "雾",
        51..=57 => "毛毛雨",
        61..=65 => "雨",
        66 | 67 => "冻雨",
        71..=77 => "雪",
        80..=82 => "阵雨",
        85 | 86 => "阵雪",
        95..=99 => "雷雨",
        _ => "天气",
    }
}
pub struct Reading {
    pub source: &'static str,
    pub place: String,
    pub temp: String,
    pub summary: String,
}
fn forecast(place: String, body: &Value) -> Result<Reading> {
    let now = &body["current"];
    let c = now["temperature_2m"].as_f64().context("温度暂不可用")?;
    let code = now["weather_code"].as_u64().context("天气暂不可用")?;
    let mut summary = weather_code(code).to_owned();
    if let Some(v) = now["relative_humidity_2m"].as_u64() {
        summary.push_str(&format!("   湿度 {v}%"));
    }
    Ok(Reading {
        source: "Open-Meteo · GeoNames",
        place,
        temp: format!("{c:.0}°C"),
        summary,
    })
}
#[derive(Clone)]
struct Location {
    name: String,
    latitude: f64,
    longitude: f64,
}
fn geocode(city: &str) -> Result<Location> {
    let query = format!(
        "/v1/search?name={}&count=1&language=zh&format=json",
        url_component(city)
    );
    let geo: Value = serde_json::from_str(&net::text(net::request(
        "geocoding-api.open-meteo.com",
        &query,
        None,
        7000,
    )?)?)?;
    let item = &geo["results"][0];
    let lat = item["latitude"]
        .as_f64()
        .context("未找到城市，请重新选择地点")?;
    let lon = item["longitude"].as_f64().context("未找到城市")?;
    Ok(Location {
        name: item["name"].as_str().unwrap_or(city).into(),
        latitude: lat,
        longitude: lon,
    })
}
type Forecast = Result<(Location, Reading)>;
fn open_meteo(place: &Location) -> Result<Reading> {
    let query = format!(
        "/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,relative_humidity_2m,weather_code&forecast_days=1",
        place.latitude, place.longitude
    );
    let body: Value = serde_json::from_str(&net::text(net::request(
        "api.open-meteo.com",
        &query,
        None,
        7000,
    )?)?)?;
    forecast(place.name.clone(), &body)
}
fn fetch(city: &str, cached: Option<Location>) -> Forecast {
    let place = match cached {
        Some(place) => place,
        None => geocode(city).context("地名查询失败，请检查网络或重新选城市")?,
    };
    let reading = with_backup(&place, open_meteo(&place))?;
    Ok((place, reading))
}
fn with_backup(place: &Location, primary: Result<Reading>) -> Result<Reading> {
    primary
        .or_else(|_| met::fetch(place))
        .context("天气服务暂不可用，稍后会自动重试")
}
#[derive(Default)]
pub struct Weather {
    pub city: String,
    point: Option<[i32; 2]>,
    pub reading: Option<Reading>,
    pub error: Option<String>,
    next: Option<Instant>,
    location: Option<Location>,
    rx: Option<mpsc::Receiver<Forecast>>,
}
impl Weather {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn refresh(&mut self) {
        // Preserve the last observation during a retry and do not launch an
        // additional request if the user clicks the button repeatedly.
        self.next = None;
    }
    pub fn poll(
        &mut self,
        city: &str,
        point: Option<[i32; 2]>,
        enabled: bool,
        hwnd: usize,
    ) -> bool {
        if self.city != city || self.point != point {
            self.reset();
            self.city = city.into();
            self.point = point;
            let resolved = point.or_else(|| resolve(city, None).and_then(|i| PLACES[i].point));
            self.location = resolved.map(|[lat, lon]| Location {
                name: city.into(),
                latitude: f64::from(lat) / 10_000.,
                longitude: f64::from(lon) / 10_000.,
            });
        }
        if !enabled || city.is_empty() || cfg!(test) {
            return false;
        }
        if let Some(rx) = &self.rx {
            let result = match rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => Err(anyhow::anyhow!("更新中断")),
            };
            self.rx = None;
            match result {
                Ok((location, data)) => {
                    self.location = Some(location);
                    self.reading = Some(data);
                    self.error = None;
                    self.next = Some(Instant::now() + Duration::from_secs(1800));
                }
                Err(e) => {
                    self.error = Some(e.to_string());
                    self.next = Some(Instant::now() + Duration::from_secs(300));
                }
            }
            return true;
        }
        if self.next.is_some_and(|v| Instant::now() < v) {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let city = city.to_owned();
        let location = self.location.clone();
        std::thread::spawn(move || {
            if tx.send(fetch(&city, location)).is_ok() {
                crate::wake(hwnd);
            }
        });
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "opt-in public API compatibility check with a fixed example city"]
    fn weather_live() -> Result<()> {
        let (_, data) = fetch("上海", None)?;
        assert!(
            !data.place.is_empty() && data.temp.ends_with("°C") && data.summary.contains("湿度")
        );
        println!(
            "Received temperature, humidity and condition for {}",
            data.place
        );
        Ok(())
    }
    #[test]
    fn refreshing_keeps_the_last_observation_until_the_city_changes() {
        let mut state = Weather {
            city: "Beijing".into(),
            next: Some(Instant::now() + Duration::from_secs(60)),
            location: Some(Location {
                name: "北京".into(),
                latitude: 39.9,
                longitude: 116.4,
            }),
            reading: Some(Reading {
                source: "Open-Meteo",
                place: "北京".into(),
                temp: "10°C".into(),
                summary: "晴".into(),
            }),
            ..Default::default()
        };
        state.refresh();
        assert!(state.next.is_none() && state.location.is_some() && state.reading.is_some());
        assert!(!state.poll("上海", None, false, 0));
        assert_eq!(state.location.unwrap().name, "上海");
        assert!(state.reading.is_none() && state.rx.is_none());
    }
    #[test]
    fn missing_district_point_is_resolved_before_geocoding() {
        let mut state = Weather::default();
        state.poll("安顺市 · 平坝区", None, true, 0);
        let place = state.location.unwrap();
        assert_eq!((place.latitude, place.longitude), (26.406, 106.2558));
    }
    #[test]
    fn coordinates_disambiguate_identical_names() {
        let mut state = Weather::default();
        state.poll("London", Some([515085, -1257]), false, 0);
        assert_eq!(state.location.as_ref().unwrap().longitude, -0.1257);
        state.error = Some("old".into());
        state.poll("London", Some([429834, -812330]), false, 0);
        assert!(state.error.is_none());
        assert_eq!(state.location.as_ref().unwrap().longitude, -81.233);
    }
    #[test]
    fn query_and_missing_values() {
        assert_eq!(url_component("北京&x=1"), "%E5%8C%97%E4%BA%AC%26x%3D1");
        let v = serde_json::json!({"current":{"temperature_2m":-3.1,"weather_code":73,"relative_humidity_2m":82}});
        let reading = forecast("北京".into(), &v).unwrap();
        assert_eq!(reading.temp, "-3°C");
        assert!(reading.summary.contains("雪"));
        assert!(forecast("x".into(), &Value::Null).is_err());
    }
}
