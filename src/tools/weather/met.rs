//! MET Norway Locationforecast provides hourly estimates, not observations.
//! Reuse the hourly series for three hours, including on manual refresh.
use super::*;
use std::sync::Mutex;
use windows::Win32::System::SystemInformation::GetSystemTime;

struct Series {
    path: String,
    fetched: Instant,
    body: Value,
}
static CACHE: Mutex<Option<Series>> = Mutex::new(None);

fn condition(code: &str) -> Option<&'static str> {
    Some(match code.split('_').next()? {
        "clearsky" => "晴",
        "fair" => "晴间多云",
        "partlycloudy" => "多云",
        "cloudy" => "阴",
        "fog" => "雾",
        s if s.contains("thunder") => "雷雨",
        s if s.contains("sleet") => "雨夹雪",
        s if s.contains("snow") => "雪",
        s if s.contains("rainshowers") => "阵雨",
        s if s.contains("rain") => "雨",
        _ => return None,
    })
}

fn parse(name: &str, body: &Value, hour: &str) -> Result<Reading> {
    let data = &body["properties"]["timeseries"]
        .as_array()
        .context("没有逐小时预报")?
        .iter()
        .find(|v| v["time"].as_str() == Some(hour))
        .context("未找到当前时段预报")?["data"];
    let details = &data["instant"]["details"];
    let temp = details["air_temperature"].as_f64().context("缺少气温")?;
    let symbol = data["next_1_hours"]["summary"]["symbol_code"]
        .as_str()
        .and_then(condition)
        .context("缺少天气状况")?;
    let mut summary = symbol.to_owned();
    if let Some(h) = details["relative_humidity"].as_f64() {
        summary.push_str(&format!("   湿度 {h:.0}%"));
    }
    Ok(Reading {
        place: name.into(),
        temp: format!("{temp:.0}°C"),
        summary,
        source: "MET Norway · 预报",
    })
}

pub(super) fn fetch(place: &Location) -> Result<Reading> {
    let path = format!(
        "/weatherapi/locationforecast/2.0/compact?lat={:.4}&lon={:.4}",
        place.latitude, place.longitude
    );
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if !cache
        .as_ref()
        .is_some_and(|c| c.path == path && c.fetched.elapsed() < Duration::from_secs(10800))
    {
        let body =
            serde_json::from_str(&net::text(net::request("api.met.no", &path, None, 7000)?)?)?;
        *cache = Some(Series {
            path,
            fetched: Instant::now(),
            body,
        });
    }
    let t = unsafe { GetSystemTime() };
    let hour = format!(
        "{:04}-{:02}-{:02}T{:02}:00:00Z",
        t.wYear, t.wMonth, t.wDay, t.wHour
    );
    parse(&place.name, &cache.as_ref().unwrap().body, &hour)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_current_hour_from_cached_forecasts() {
        let body = serde_json::json!({"properties":{"timeseries":[
            {"time":"2026-01-01T23:00:00Z"},
            {"time":"2026-01-02T00:00:00Z","data":{
                "instant":{"details":{"air_temperature":-2.2,"relative_humidity":70.6}},
                "next_1_hours":{"summary":{"symbol_code":"lightsnowshowers_night"}}
            }}
        ]}});
        let data = parse("贵阳", &body, "2026-01-02T00:00:00Z").unwrap();
        assert_eq!(data.temp, "-2°C");
        assert_eq!(data.summary, "雪   湿度 71%");
        assert!(parse("贵阳", &body, "2026-01-02T01:00:00Z").is_err());
    }

    #[test]
    #[ignore = "MET Norway API check at a fixed catalog point"]
    fn met_live() -> Result<()> {
        let place = Location {
            name: "安顺市 · 平坝区".into(),
            latitude: 26.406,
            longitude: 106.2558,
        };
        let data = with_backup(&place, Err(anyhow::anyhow!("simulated primary outage")))?;
        assert!(data.source.starts_with("MET Norway"));
        assert!(data.temp.ends_with("°C") && data.summary.contains("湿度"));
        Ok(())
    }
}
