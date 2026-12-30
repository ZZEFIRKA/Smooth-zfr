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

/// One exact suggestion in one completed geocoding request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TownChoice(u64, usize);

/// Ephemeral suggestions bound to an exact editor revision, not just its
/// text: typing A → B → A must not revive the older A request or button.
#[derive(Default)]
pub struct TownSearch {
    serial: u64,
    request: Option<TownRequest>,
}

struct TownRequest {
    id: u64,
    query: String,
    rows: Option<Vec<Town>>,
}

impl TownSearch {
    pub fn retire(&mut self) {
        self.request = None;
    }

    pub fn begin(&mut self, draft: &str) -> Option<u64> {
        self.retire();
        let query = draft.trim();
        query.chars().nth(1)?;
        let id = self.serial.checked_add(1)?;
        self.serial = id;
        self.request = Some(TownRequest { id, query: query.into(), rows: None });
        Some(id)
    }

    pub fn finish(&mut self, id: u64, draft: &str, mut rows: Vec<Town>) -> bool {
        let Some(r) = self.request.as_mut().filter(|r| {
            r.id == id && r.query == draft.trim() && r.rows.is_none()
        }) else { return false; };
        rows.truncate(6);
        r.rows = Some(rows);
        true
    }

    pub fn choices(&self, draft: &str) -> impl Iterator<Item = (TownChoice, &Town)> {
        self.visible(draft).into_iter().flat_map(|(id, rows)| {
            rows.iter().enumerate().map(move |(i, town)| (TownChoice(id, i), town))
        })
    }

    pub fn choice(&self, draft: &str, choice: TownChoice) -> Option<&Town> {
        let (id, rows) = self.visible(draft)?;
        if id != choice.0 { return None; }
        rows.get(choice.1)
    }

    fn visible(&self, draft: &str) -> Option<(u64, &[Town])> {
        let r = self.request.as_ref().filter(|r| r.query == draft.trim())?;
        Some((r.id, r.rows.as_deref()?))
    }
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
    /// Already-fetched provider-local future hours, sampled at 03:00–21:00.
    pub drilldown: Vec<(Date, HourReading)>,
    /// Optional provider-local daily observations from the same forecast.
    pub daily_details: Vec<DailyDetail>,
}
#[derive(Clone,Debug,PartialEq)]
pub struct DailyDetail {
    pub date:Date,
    pub rain:Option<f32>,
    pub uv:Option<f32>,
    pub sunrise:Option<u16>,
    pub sunset:Option<u16>,
}

pub type HourReading = (u8, f32, Sky, f32);
pub const WEATHER_SHOWN_DAYS: usize = 5;

impl Weather {
    pub fn detail_hours(&self, date: Date) -> impl Iterator<Item = &HourReading> {
        self.drilldown.iter().filter(move |(d, _)| *d == date).map(|(_, reading)| reading)
    }

    pub fn week_days(&self)->impl Iterator<Item=&(Date,f32,f32,Sky)>{
        self.days.iter().filter(|d|d.0>=self.today&&d.0<=self.today.add(6)
            &&self.days.iter().filter(|other|other.0==d.0).count()==1)
    }
    pub fn daily_detail(&self,date:Date)->Option<&DailyDetail>{
        self.week_days().any(|d|d.0==date).then(||self.daily_details.iter().find(|extra|extra.date==date)).flatten()
    }
    fn detail_available(&self, date: Date) -> bool {
        self.days.iter().take(WEATHER_SHOWN_DAYS).any(|d| d.0 == date)
            && self.detail_hours(date).next().is_some()
    }
}

/// A detail action addresses a date and exact rendered forecast/panel, never a row index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForecastDay {
    date: Date,
    epoch: u64,
    selected: bool,
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct ForecastWeek {
    epoch:u64,
    expanded:bool,
}
#[derive(Default)]
pub struct ForecastDetail {
    epoch: u64,
    selected: Option<Date>,
    expanded:bool,
}

impl ForecastDetail {
    pub fn selected(&self) -> Option<Date> { self.selected }
    pub fn expanded(&self)->bool{self.expanded}
    pub fn week_target(&self,forecast:&Weather)->Option<ForecastWeek>{
        (self.expanded||forecast.week_days().next().is_some()).then_some(ForecastWeek{epoch:self.epoch,expanded:self.expanded})
    }
    pub fn week_current(&self,forecast:&Weather,target:ForecastWeek)->bool{self.week_target(forecast)==Some(target)}
    pub fn toggle_week(&mut self,forecast:&Weather,target:ForecastWeek)->bool{
        if !self.week_current(forecast,target){return false;}
        self.expanded=!self.expanded;
        self.selected=if self.expanded{forecast.week_days().next().map(|d|d.0)}else{None};
        self.epoch=self.epoch.wrapping_add(1);
        true
    }
    pub fn target(&self, forecast: &Weather, date: Date) -> Option<ForecastDay> {
        (if self.expanded {forecast.week_days().any(|d|d.0==date)}else{forecast.detail_available(date)}).then_some(ForecastDay {
            date, epoch: self.epoch, selected: self.selected == Some(date),
        })
    }

    pub fn current(&self, forecast: &Weather, target: ForecastDay) -> bool {
        self.target(forecast, target.date) == Some(target)
    }

    pub fn toggle(&mut self, forecast: &Weather, target: ForecastDay) -> bool {
        if !self.current(forecast, target) { return false; }
        if self.expanded&&target.selected{return false;}
        self.selected = (self.expanded||!target.selected).then_some(target.date);
        self.epoch = self.epoch.wrapping_add(1);
        true
    }

    pub fn refresh(&mut self, forecast: Option<&Weather>) {
        self.epoch = self.epoch.wrapping_add(1);
        let Some(forecast)=forecast else{self.selected=None;self.expanded=false;return;};
        if self.expanded{
            let first=forecast.week_days().next().map(|d|d.0);
            self.selected=self.selected.filter(|d|forecast.week_days().any(|row|row.0==*d)).or(first);
            self.expanded=self.selected.is_some();
        }else{
            self.selected=self.selected.filter(|d|forecast.detail_available(*d));
        }
    }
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

fn forecast_minute(value: &Value) -> Option<(Date, u16)> {
    let (date, time) = value.as_str()?.split_once('T')?;
    let b = time.as_bytes();
    if b.len() != 5 || b[2] != b':' || ![0, 1, 3, 4].iter().all(|&i| b[i].is_ascii_digit()) { return None; }
    let h = time[..2].parse::<u8>().ok()?;
    let m = time[3..].parse::<u8>().ok()?;
    (h < 24 && m < 60).then_some((forecast_date(date)?, u16::from(h)*60+u16::from(m)))
}
fn forecast_hour(value:&Value)->Option<(Date,u8)>{
    forecast_minute(value).map(|(d,m)|(d,(m/60) as u8))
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
    let rows = |i: usize, t: &Value| {
        let at = forecast_hour(t)?;
        let reading = (at.1, temperature(&h["temperature_2m"][i])?,
            sky(h["weather_code"][i].as_i64()?), percent(&h["precipitation_probability"][i])?);
        Some((at, reading))
    };
    let times = h["time"].as_array()?;
    // Keep the old 24-reading default exactly, including its provider-local midnight boundary.
    let hours = times.iter().enumerate().filter_map(|(i, t)| {
        let (at, reading) = rows(i, t)?;
        (at >= now).then_some(reading)
    }).take(24).collect();
    // Existing 7-day payload, no new query, capped at six future dates × seven slots.
    let mut drilldown = std::collections::BTreeMap::new();
    let last = now.0.add(6);
    for (i, t) in times.iter().enumerate() {
        let Some(((d, hour), reading)) = rows(i, t) else { continue; };
        if d > now.0 && d <= last && hour > 0 && hour % 3 == 0
            && t.as_str().is_some_and(|s| s.ends_with(":00"))
        {
            drilldown.entry((d, hour)).or_insert(reading);
        }
    }
    let drilldown = drilldown.into_iter().map(|((date, _), reading)| (date, reading)).collect();
    let d = &v["daily"];
    let days:Vec<_> = d["time"]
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
    let times=d["time"].as_array()?;
    let times=if times.len()<=31{times.as_slice()}else{&[]}; // one small bounded forecast window
    // One row per exact source date; optional measurements do not invalidate
    // a usable forecast. Missing, malformed or conflicting data stays absent.
    let mut daily_details=Vec::new();
    for (i,t) in times.iter().enumerate(){
        let Some(date)=t.as_str().and_then(forecast_date)else{continue;};
        if date<now.0||date>last||!days.iter().any(|row|row.0==date)
            ||times.iter().filter(|other|other.as_str().and_then(forecast_date)==Some(date)).count()!=1{continue;}
        let sun=|key:&str|forecast_minute(&d[key][i]).filter(|v|v.0==date).map(|v|v.1);
        let (mut sunrise,mut sunset)=(sun("sunrise"),sun("sunset"));
        if sunrise.zip(sunset).is_some_and(|(rise,set)|rise>=set){sunrise=None;sunset=None;}
        daily_details.push(DailyDetail{date,rain:percent(&d["precipitation_probability_max"][i]),
            uv:reading(&d["uv_index_max"][i]).filter(|v|(0.0..=50.0).contains(v)),sunrise,sunset});
        if daily_details.len()==7{break;}
    }
    Some(Weather {
        today: now.0,
        temp, feels, wind, humidity,
        sky: current_sky,
        day,
        hours,
        days,
        drilldown,
        daily_details,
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
    fn weather_town_edit_retires_keyboard_and_row_choices_before_debounce() {
        let read = |name| towns(&format!(r#"{{"results":[{{"name":"{name}","latitude":1,"longitude":2}}]}}"#));
        let mut search = TownSearch::default();
        let id = search.begin("  London ").unwrap();
        assert!(search.finish(id, "London", read("London")));
        let london = search.choices("London").next().unwrap().0;
        assert_eq!(search.choice("London", london).unwrap().name, "London");
        assert!(search.choices("Paris").next().is_none());

        search.retire();
        assert!(search.choices("Paris").next().is_none());
        assert!(search.choice("London", london).is_none());
        assert_eq!(search.begin(" P "), None);
        let id = search.begin("Paris").unwrap();
        assert!(search.choices("Paris").next().is_none());
        assert!(search.finish(id, "Paris", read("Paris")));
        let paris = search.choices("Paris").next().unwrap().0;
        assert_eq!(search.choice("Paris", paris).unwrap().name, "Paris");
        assert!(search.choice("Paris", london).is_none());
        assert_eq!(search.begin(" P "), None);
        assert!(search.choice("Paris", paris).is_none());
        assert!(search.choices("Paris").next().is_none());
    }

    #[test]
    fn weather_town_old_completion_cannot_replace_newest_or_revive_same_text() {
        let mut search = TownSearch::default();
        let older = search.begin("London").unwrap();
        search.retire();
        let middle = search.begin("Paris").unwrap();
        search.retire();
        let current = search.begin("London").unwrap();
        let row = Town { name: "Latest London".into(), region: String::new(), lat: 1.0, lon: 2.0 };
        assert!(!search.finish(older, "London", vec![]));
        assert!(!search.finish(current, "Paris", vec![]));
        assert!(search.choices("London").next().is_none());
        assert!(search.finish(current, "London", vec![row; 7]));
        assert!(!search.finish(middle, "London", vec![]));
        assert!(!search.finish(current, "London", vec![]));
        assert_eq!(search.choices("London").count(), 6);

        search.retire(); // same draft but language or configured town changed
        assert!(!search.finish(current, "London", vec![]));
        assert!(search.choices("London").next().is_none());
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
    fn drilldown_requires_exact_provider_dates_and_real_sampled_readings() {
        let mut j = freezing_forecast();
        let today = Date::new(2026, 12, 24);
        let tomorrow = today.add(1);
        j["hourly"] = serde_json::json!({
            "time": ["2026-12-24T11:00", "2026-12-25T06:00", "2026-12-25T03:00", "2026-12-25T03:00",
                "2026-12-25T09:15", "2026-12-25T12:00", "2026-12-26T06:00", "2026-12-31T03:00"],
            "temperature_2m": [30, 7, 0, 100, 91, null, 2, 1],
            "weather_code": vec![0; 8], "precipitation_probability": vec![0; 8]
        });
        let w = weather(&j.to_string()).unwrap();
        assert_eq!(w.hours.len(), 7); // The old first-24 ordering and duplicate handling are untouched.
        assert_eq!(w.detail_hours(tomorrow).copied().collect::<Vec<_>>(), [
            (3, 0.0, Sky::Clear, 0.0), (6, 7.0, Sky::Clear, 0.0)
        ]);
        assert_eq!(w.detail_hours(today).count(), 0);
        assert_eq!(w.detail_hours(today.add(2)).count(), 1);
        assert_eq!(w.detail_hours(today.add(7)).count(), 0);

        let mut detail = ForecastDetail::default();
        assert!(detail.target(&w, today.add(2)).is_none()); // No valid visible daily row.
        let open = detail.target(&w, tomorrow).unwrap();
        assert!(detail.toggle(&w, open));
        assert_eq!(detail.selected(), Some(tomorrow));
        assert!(!detail.toggle(&w, open));
        let rendered = detail.target(&w, tomorrow).unwrap();
        detail.refresh(Some(&w));
        assert_eq!(detail.selected(), Some(tomorrow));
        assert!(!detail.toggle(&w, rendered));
        let close = detail.target(&w, tomorrow).unwrap();
        assert!(detail.toggle(&w, close));
        assert_eq!(detail.selected(), None);
        let previous_place = detail.target(&w, tomorrow).unwrap();
        detail.refresh(None);
        assert!(!detail.toggle(&w, previous_place));
        assert_eq!(detail.selected(), None);
    }

    #[test]
    fn optional_daily_metrics_preserve_real_zero_and_reject_wrong_date_or_invalid_values(){
        let mut j=freezing_forecast();
        let today=Date::new(2026,12,24);
        j["daily"]=serde_json::json!({
            "time":["2026-12-24","2026-12-25","2026-12-26","2026-12-27","2026-12-31","2026-12-27"],
            "temperature_2m_min":[0,1,2,3,4,0],"temperature_2m_max":[2,3,4,5,6,9],"weather_code":[0,1,2,3,0,9],
            "precipitation_probability_max":[0,101,null,40,30,3],
            "uv_index_max":[0,1e100,-1,2,2,2],
            "sunrise":["2026-12-24T05:30","2026-12-26T06:00","2026-12-26T18:00","2026-12-27T06:00","2026-12-31T06:00","2026-12-27T05:00"],
            "sunset":["2026-12-24T19:45","2026-12-25T18:00","2026-12-26T06:00","2026-12-27T18:00","2026-12-31T18:00","2026-12-27T14:00"]
        });
        let w=weather(&j.to_string()).unwrap();
        let d=w.daily_detail(today).unwrap();
        assert_eq!((d.rain,d.uv,d.sunrise,d.sunset),(Some(0.0),Some(0.0),Some(330),Some(1185)));
        let d=w.daily_detail(today.add(1)).unwrap();
        assert_eq!((d.rain,d.uv,d.sunrise,d.sunset),(None,None,None,Some(1080)));
        let d=w.daily_detail(today.add(2)).unwrap();
        assert_eq!((d.rain,d.uv,d.sunrise,d.sunset),(None,None,None,None));
        assert!(w.daily_detail(today.add(3)).is_none());
        assert!(w.daily_detail(today.add(7)).is_none());
        assert_eq!(w.week_days().count(),3);
    }
    #[test]
    fn weekly_mode_is_explicit_and_never_reuses_previous_panel_or_forecast_actions(){
        let mut j=freezing_forecast();
        let today=Date::new(2026,12,24);
        let time:Vec<_>=(0..7).map(|i|today.add(i).key()).collect();
        j["daily"]=serde_json::json!({"time":time,"temperature_2m_min":[0,1,2,3,4,5,6],
            "temperature_2m_max":[1,2,3,4,5,6,7],"weather_code":[0,1,2,3,0,1,2]});
        let w=weather(&j.to_string()).unwrap();
        let mut detail=ForecastDetail::default();
        assert_eq!(w.week_days().count(),7);
        let open=detail.week_target(&w).unwrap();
        assert!(!detail.expanded()&&detail.target(&w,today.add(6)).is_none());
        assert!(detail.toggle_week(&w,open));
        assert!(detail.expanded()&&detail.selected()==Some(today));
        assert!(!detail.toggle_week(&w,open));
        let last=detail.target(&w,today.add(6)).unwrap();
        assert!(detail.toggle(&w,last));
        assert_eq!(detail.selected(),Some(today.add(6)));
        let prior=detail.week_target(&w).unwrap();
        detail.refresh(Some(&w));
        assert!(!detail.toggle_week(&w,prior));
        assert!(detail.expanded());
        let close=detail.week_target(&w).unwrap();
        assert!(detail.toggle_week(&w,close)&&!detail.expanded()&&detail.selected().is_none());
        let pending=detail.week_target(&w).unwrap();
        detail.refresh(None);
        assert!(!detail.toggle_week(&w,pending));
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
