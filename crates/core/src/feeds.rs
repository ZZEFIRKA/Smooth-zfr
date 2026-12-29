//! Parsers for the few things that come from the network, and for Steam's own files.
use crate::date::Date;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Town {
    pub name: String,
    pub region: String,
    pub lat: f64,
    pub lon: f64,
}

/// Open-Meteo's geocoding answer: every town of that name, so the user can pick.
pub fn towns(json: &str) -> Vec<Town> {
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    let s = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let region = [s(t, "admin1"), s(t, "country")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
            Some(Town { name: s(t, "name"), region, lat: t["latitude"].as_f64()?, lon: t["longitude"].as_f64()? })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Partly,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Storm,
}

pub fn sky(code: i64) -> Sky {
    match code {
        0 | 1 => Sky::Clear,
        2 => Sky::Partly,
        45 | 48 => Sky::Fog,
        51..=67 | 80..=82 => Sky::Rain,
        71..=77 | 85 | 86 => Sky::Snow,
        95.. => Sky::Storm,
        _ => Sky::Cloudy,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub today: Date,
    pub temp: f32,
    pub feels: f32,
    pub wind: f32,
    pub humidity: f32,
    pub sky: Sky,
    pub day: bool,
    /// Local hour, temperature, sky, chance of rain.
    pub hours: Vec<(u8, f32, Sky, f32)>,
    /// Date, low, high, sky.
    pub days: Vec<(Date, f32, f32, Sky)>,
}

// Only the provider's plain local ISO fields, not another date/time or a
// truncated field that happens to have digits at the expected positions.
fn forecast_date(s: &str) -> Option<Date> {
    let b = s.as_bytes();
    if b.len() != 10 || !b.iter().enumerate().all(|(i, b)| {
        if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() }
    }) { return None; }
    Date::parse(s)
}

fn forecast_hour(value: &Value) -> Option<(Date, u8)> {
    let (date, time) = value.as_str()?.split_once('T')?;
    let b = time.as_bytes();
    if b.len() != 5 || b[2] != b':' || ![0, 1, 3, 4].iter().all(|&i| b[i].is_ascii_digit()) { return None; }
    let h = time[..2].parse::<u8>().ok()?;
    let m = time[3..].parse::<u8>().ok()?;
    (h < 24 && m < 60).then_some((forecast_date(date)?, h))
}

fn reading(value: &Value) -> Option<f32> {
    let f = value.as_f64()? as f32;
    f.is_finite().then_some(f)
}

fn temperature(value: &Value) -> Option<f32> {
    // Limit only implausible provider data, also keeping downstream degrees
    // and temperature-range geometry finite after unit conversion.
    reading(value).filter(|f| (-1000.0..=1000.0).contains(f))
}

fn percent(value: &Value) -> Option<f32> {
    reading(value).filter(|f| (0.0..=100.0).contains(f))
}

pub fn weather(json: &str) -> Option<Weather> {
    let v: Value = serde_json::from_str(json).ok()?;
    let c = v.get("current")?;
    let now = forecast_hour(&c["time"])?;
    let temp = temperature(&c["temperature_2m"])?;
    let feels = temperature(&c["apparent_temperature"])?;
    let wind = reading(&c["wind_speed_10m"]).filter(|f| *f >= 0.0)?;
    let humidity = percent(&c["relative_humidity_2m"])?;
    let current_sky = sky(c["weather_code"].as_i64()?);
    let day = match c["is_day"].as_i64()? { 0 => false, 1 => true, _ => return None };
    let h = &v["hourly"];
    let hours = h["time"]
        .as_array()?
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let at = forecast_hour(t)?;
            if at < now { return None; }
            Some((at.1, temperature(&h["temperature_2m"][i])?, sky(h["weather_code"][i].as_i64()?), percent(&h["precipitation_probability"][i])?))
        })
        .take(24)
        .collect();
    let d = &v["daily"];
    let days = d["time"]
        .as_array()?
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let date = forecast_date(t.as_str()?)?;
            let low = temperature(&d["temperature_2m_min"][i])?;
            let high = temperature(&d["temperature_2m_max"][i])?;
            (date >= now.0 && low <= high).then_some((date, low, high, sky(d["weather_code"][i].as_i64()?)))
        })
        .take(7)
        .collect();
    Some(Weather {
        today: now.0,
        temp, feels, wind, humidity,
        sky: current_sky,
        day,
        hours,
        days,
    })
}

/// The public contributions calendar of a GitHub profile: `(date, level 0-4, count)`, oldest first.
pub fn contributions(html: &str) -> Vec<(Date, u8, u32)> {
    let attr = |tag: &str, k: &str| -> Option<String> {
        let s = tag.find(&format!("{k}=\""))? + k.len() + 2;
        Some(tag[s..].split('"').next()?.to_string())
    };
    let mut counts = std::collections::HashMap::new();
    for t in html.split("<tool-tip").skip(1) {
        let (Some(id), Some(text)) = (attr(t.split('>').next().unwrap_or(""), "for"), t.split('>').nth(1)) else { continue };
        let n = text.trim_start().split(' ').next().unwrap_or("").replace(',', "").parse::<u32>().unwrap_or(0);
        counts.insert(id, n);
    }
    let mut out: Vec<_> = html
        .split("<td")
        .skip(1)
        .filter_map(|t| {
            let tag = t.split('>').next()?;
            let date = Date::parse(&attr(tag, "data-date")?)?;
            let n = attr(tag, "id").and_then(|id| counts.get(&id).copied()).unwrap_or(0);
            Some((date, attr(tag, "data-level")?.parse().ok()?, n))
        })
        .collect();
    out.sort();
    out
}

/// `"key" "value"` pairs anywhere in a Valve KeyValues file.
pub fn vdf<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    text.lines()
        .filter_map(|l| {
            let mut q = l.split('"');
            q.next()?;
            let k = q.next()?;
            q.next()?;
            let v = q.next()?;
            k.eq_ignore_ascii_case(key).then_some(v)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picks_a_london() {
        let t = towns(
            r#"{"results":[{"name":"London","admin1":"England","country":"United Kingdom","latitude":51.5,"longitude":-0.1},{"name":"London","admin1":"Ontario","country":"Canada","latitude":42.9,"longitude":-81.2}]}"#,
        );
        assert_eq!(t[1].region, "Ontario, Canada");
        assert!(towns("{}").is_empty() && towns("x").is_empty());
    }
    #[test]
    fn reads_weather() {
        let w = weather(
            r#"{"current":{"time":"2026-12-24T11:15","temperature_2m":5.1,"apparent_temperature":2.0,"wind_speed_10m":9,"relative_humidity_2m":80,"weather_code":61,"is_day":1},
          "hourly":{"time":["2026-12-24T10:00","2026-12-24T11:00","2026-12-24T12:00"],"temperature_2m":[4,5,6],"weather_code":[3,61,0],"precipitation_probability":[1,2,3]},
          "daily":{"time":["2026-12-24"],"temperature_2m_min":[1],"temperature_2m_max":[7],"weather_code":[95]}}"#,
        )
        .unwrap();
        assert_eq!((w.sky, w.hours.len(), w.hours[0].0, w.days[0].3), (Sky::Rain, 2, 11, Sky::Storm));
        assert!(weather("{}").is_none());
    }
    fn freezing_forecast() -> Value {
        serde_json::json!({
            "current": {"time":"2026-12-24T11:15","temperature_2m":0,"apparent_temperature":0,
                "wind_speed_10m":0,"relative_humidity_2m":0,"weather_code":0,"is_day":0},
            "hourly": {"time": ["2026-12-24T11:00","2026-12-24T12:00","2026-12-24T13:00","2026-12-24T14:00"],
                "temperature_2m":[null,0,9,13],"weather_code":[0,0,0,0],"precipitation_probability":[30,0,null]},
            "daily": {"time":["2026-12-24","2026-12-25","2026-12-26","2026-12-27"],
                "temperature_2m_min":[null,0,4,0],"temperature_2m_max":[2,0,3],"weather_code":[0,0,0,0]}
        })
    }

    #[test]
    fn forecast_preserves_measured_zero_but_skips_missing_or_inverted_rows() {
        let w = weather(&freezing_forecast().to_string()).unwrap();
        assert_eq!((w.temp, w.feels, w.wind, w.humidity, w.day), (0.0, 0.0, 0.0, 0.0, false));
        assert_eq!(w.today, Date::new(2026, 12, 24));
        assert_eq!(w.hours, [(12, 0.0, Sky::Clear, 0.0)]);
        // The current day is deliberately absent; the first valid day
        // does not acquire the "Today" label.
        assert_eq!(w.days, [(Date::new(2026, 12, 25), 0.0, 0.0, Sky::Clear)]);
    }

    #[test]
    fn incomplete_current_forecasts_are_not_a_successful_snapshot() {
        let valid = freezing_forecast();
        for key in ["temperature_2m", "apparent_temperature", "wind_speed_10m", "relative_humidity_2m", "weather_code", "is_day"] {
            let mut j = valid.clone();
            j["current"][key] = Value::Null;
            assert!(weather(&j.to_string()).is_none(), "{key}");
        }
        for (key, value) in [("temperature_2m", serde_json::json!(1e100)), ("is_day", serde_json::json!(2)),
            ("time", serde_json::json!("2026-12-24T24:00")), ("time", serde_json::json!("2026-12-24T12:60")),
            ("time", serde_json::json!("2026-12-24T11:150")), ("time", serde_json::json!("20д6-12-24T11:15"))] {
            let mut j = valid.clone();
            j["current"][key] = value;
            assert!(weather(&j.to_string()).is_none(), "{key}");
        }
    }

    #[test]
    fn hour_limit_is_applied_after_validation_and_keeps_correct_day_boundary() {
        let mut j = freezing_forecast();
        let start = Date::new(2026, 12, 24);
        j["current"]["time"] = serde_json::json!("2026-12-24T23:15");
        let time: Vec<_> = (0..60).map(|h| format!("{}T{:02}:00", start.add(h / 24).key(), h % 24)).collect();
        let temperature: Vec<_> = (0..time.len()).map(|i| (i >= 31).then_some(i)).collect();
        j["hourly"] = serde_json::json!({"time":time,"temperature_2m":temperature,
            "weather_code": vec![0;60],"precipitation_probability":vec![0;60]});
        let w = weather(&j.to_string()).unwrap();
        assert_eq!(w.hours.len(), 24);
        assert_eq!(w.hours[0], (7, 31.0, Sky::Clear, 0.0));
        assert_eq!(w.hours[23], (6, 54.0, Sky::Clear, 0.0));
    }

    #[test]
    fn stale_forecast_receipt_cannot_repopulate_a_changed_town_or_schedule_its_retry() {
        use crate::calendar_sync::{Finished, Refresh};
        let mut refresh = Refresh::default();
        let departed = refresh.begin().unwrap();
        refresh.invalidate(); // The selected town changed.
        refresh.invalidate(); // Even if it was changed back again.
        assert!(!departed.current());
        assert!(refresh.begin().is_none()); // One in-flight request.
        assert_eq!(refresh.finish(departed.id()), Finished::Retry); // Immediate refresh of current town, no payload accepted.
        let current = refresh.begin().unwrap();
        assert_eq!(refresh.finish(departed.id()), Finished::Ignore);
        assert!(current.current());
        assert_eq!(refresh.finish(current.id()), Finished::Accept);
        assert_eq!(refresh.finish(current.id()), Finished::Ignore);
    }

    #[test]
    fn reads_contributions() {
        let h = r#"<td data-date="2026-12-24" id="d-0-1" data-level="3" role="x"></td><td data-date="2026-12-23" id="d-0-0" data-level="0"></td>
          <tool-tip id="t1" for="d-0-1" x>13 contributions on December 24th.</tool-tip><tool-tip for="d-0-0">No contributions on December 23rd.</tool-tip>"#;
        assert_eq!(contributions(h), [(Date::new(2026, 12, 23), 0, 0), (Date::new(2026, 12, 24), 3, 13)]);
    }
    #[test]
    fn reads_steam() {
        assert_eq!(vdf("\"AppState\"\n{\n\t\"appid\"\t\t\"322170\"\n\t\"name\"\t\t\"Geometry Dash\"\n}", "name"), ["Geometry Dash"]);
    }
}
