//! "Dentist tomorrow 3pm" / "Dentysta jutro 15:30" → a title, a day and maybe a time.
use crate::date::Date;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub title: String,
    pub day: Date,
    pub explicit_day: bool,
    /// Minutes after midnight. `None` means a thing to do, not an appointment.
    pub minutes: Option<i64>,
}
impl Entry { pub fn day_or(&self, default: Date)->Date {if self.explicit_day {self.day}else{default}} }

const DAYS: [&[&str]; 7] = [
    &["monday", "mon", "poniedziałek", "poniedzialek", "pon", "понедельник"],
    &["tuesday", "tue", "wtorek", "wt", "вторник"],
    &["wednesday", "wed", "środa", "środę", "sroda", "srode", "śr", "среда", "среду"],
    &["thursday", "thu", "czwartek", "czw", "четверг"],
    &["friday", "fri", "piątek", "piatek", "pt", "пятница", "пятницу"],
    &["saturday", "sat", "sobota", "sobotę", "sobote", "sob", "суббота", "субботу"],
    &["sunday", "sun", "niedziela", "niedzielę", "niedziele", "nd", "воскресенье"],
];

fn time(tok: &str) -> Option<i64> {
    let t = tok.to_lowercase();
    let (body, pm) = if let Some(b) = t.strip_suffix("pm") {
        (b.to_string(), Some(true))
    } else if let Some(b) = t.strip_suffix("am") {
        (b.to_string(), Some(false))
    } else {
        (t, None)
    };
    let (h, m) = match body.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?),
        Some(_) => return None,
        None if pm.is_some() => (body.parse().ok()?, 0),
        None => return None,
    };
    let h = match pm {
        Some(p) if (1..=12).contains(&h) => h % 12 + if p { 12 } else { 0 },
        Some(_) => return None,
        None => h,
    };
    ((0..24).contains(&h) && (0..60).contains(&m)).then(|| h * 60 + m)
}

fn day_word(low: &str, today: Date) -> Option<Date> {
    match low {
        "today" | "сегодня" | "dzisiaj" | "dziś" | "dzis" => Some(today),
        "tomorrow" | "завтра" | "jutro" => Some(today.add(1)),
        "pojutrze" | "послезавтра" => Some(today.add(2)),
        _ => DAYS.iter().position(|n| n.contains(&low)).map(|wd| {
            let ahead = (wd as i64 - today.weekday() as i64).rem_euclid(7);
            today.add(if ahead == 0 { 7 } else { ahead })
        }),
    }
}

/// Dots often belong to prices or version numbers. Interpret one as a clock
/// only next to a day marker, a time joiner, or an explicit AM/PM marker.
fn clock_context(low: &str, previous: Option<&str>, next: Option<&str>, today: Date) -> bool {
    if !low.contains('.') || low.ends_with("am") || low.ends_with("pm") { return true; }
    let normalize = |s: &str| s.trim_matches([',',';']).to_lowercase();
    let prev = previous.map(normalize);
    let next = next.map(normalize);
    prev.as_deref().is_some_and(|word| ["at","o","в","@"].contains(&word) || day_word(word,today).is_some())
        || next.as_deref().is_some_and(|word| day_word(word,today).is_some())
}

pub fn parse(text: &str, today: Date) -> Option<Entry> {
    let mut day = today;
    let mut explicit_day=false;
    let mut minutes = None;
    let mut words: Vec<&str> = Vec::new();
    let toks: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0;
    while i < toks.len() {
        let raw = toks[i];
        let low = raw.trim_matches([',', ';']).to_lowercase();
        i += 1;
        if minutes.is_none() {
            // "3 pm"
            if let Some(next) = toks.get(i).map(|t| t.to_lowercase()).filter(|t| t == "pm" || t == "am") {
                if let Some(m) = time(&format!("{low}{next}")) {
                    minutes = Some(m);
                    i += 1;
                    drop_joiner(&mut words);
                    continue;
                }
            }
            let previous = i.checked_sub(2).and_then(|at| toks.get(at)).copied();
            let next = toks.get(i).copied();
            if clock_context(&low, previous, next, today) {
                if let Some(m) = time(&low) {
                    minutes = Some(m);
                    drop_joiner(&mut words);
                    continue;
                }
            }
        }
        if !explicit_day {
            let hit = day_word(&low, today);
            if let Some(d) = hit {
                day = d;
                explicit_day=true;
                drop_joiner(&mut words);
                continue;
            }
        }
        words.push(raw);
    }
    let title = words.join(" ").trim_matches([',', ' ']).to_string();
    (!title.is_empty()).then_some(Entry { title, day, explicit_day, minutes })
}

fn drop_joiner(words: &mut Vec<&str>) {
    if words.last().is_some_and(|w| ["at", "on", "o", "w", "we", "na", "в", "во", "на", "@"].contains(&w.to_lowercase().as_str())) {
        words.pop();
    }
}

/// `25`, `10m`, `1.5h`, `1h 30m`, `90s`, `1:30` → seconds.
pub fn duration(text: &str) -> Option<i64> {
    let t = text.trim().to_lowercase();
    if let Ok(m) = t.parse::<i64>() {
        return (1..=1440).contains(&m).then(|| m * 60);
    }
    if let Some((m, s)) = t.split_once(':') {
        let v = m.trim().parse::<i64>().ok()?.checked_mul(60)?.checked_add(s.trim().parse().ok()?)?;
        return (v > 0 && v <= DAY_MAX).then_some(v);
    }

    let mut total = 0i64;
    let mut rest = t.as_str();
    while !rest.is_empty() {
        // Consume a complete number before the unit. Punctuation is not a
        // separator to discard: otherwise 1.5h silently becomes fifteen hours.
        let number_end = rest.find(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ',')).unwrap_or(rest.len());
        let (num, tail) = rest.split_at(number_end);
        let tail = tail.trim_start();
        let unit_end = tail.find(|c: char| !c.is_alphabetic()).unwrap_or(tail.len());
        let k = match &tail[..unit_end] {
            "h" | "hr" | "hour" | "hours" | "godz" | "g" | "ч" | "час" | "часа" | "часов" => 3600,
            "m" | "min" | "mins" | "minutes" | "minut" | "м" | "мин" | "минута" | "минуты" | "минут" => 60,
            "s" | "sec" | "secs" | "sek" | "с" | "сек" | "секунда" | "секунды" | "секунд" => 1,
            _ => return None,
        };
        let decimal = num.split_once(['.', ',']);
        let (integer, fraction) = decimal.map_or((num, None), |(i,f)| (i, Some(f)));
        if integer.is_empty() || !integer.bytes().all(|b| b.is_ascii_digit()) { return None; }
        let mut seconds = integer.parse::<i64>().ok()?.checked_mul(k)?;
        if let Some(f) = fraction {
            if f.is_empty() || f.len() > 9 || !f.bytes().all(|b| b.is_ascii_digit()) { return None; }
            let scale = 10i64.pow(f.len() as u32);
            seconds = seconds.checked_add((f.parse::<i64>().ok()?.checked_mul(k)? + scale/2) / scale)?;
        }
        total = total.checked_add(seconds)?;
        if total > DAY_MAX { return None; }
        rest = tail[unit_end..].trim_start();
    }
    (total > 0).then_some(total)
}
const DAY_MAX: i64 = 86_400;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn understands() {
        let t = Date::new(2026, 12, 24); // Thursday
        let p = |s: &str| parse(s, t).map(|e| (e.title, e.day, e.minutes));
        assert_eq!(p("Dentist 3pm"), Some(("Dentist".into(), t, Some(900))));
        assert_eq!(p("Dentist at 3 pm tomorrow"), Some(("Dentist".into(), t.add(1), Some(900))));
        assert_eq!(p("Dentysta jutro o 15:30"), Some(("Dentysta".into(), t.add(1), Some(930))));
        assert_eq!(p("Call Sam on Friday"), Some(("Call Sam".into(), t.add(1), None)));
        assert_eq!(p("Obiad w czwartek 12.00"), Some(("Obiad".into(), t.add(7), Some(720))));
        assert_eq!(p("Врач завтра в 15:30"), Some(("Врач".into(), t.add(1), Some(930))));
        assert_eq!(p("Позвонить в пятницу"), Some(("Позвонить".into(), t.add(1), None)));
        assert_eq!(p("Встреча послезавтра 10:00"), Some(("Встреча".into(), t.add(2), Some(600))));
        assert_eq!(p("Buy 2 tickets"), Some(("Buy 2 tickets".into(), t, None)));
        assert_eq!(p("15:00"), None);
        assert_eq!(p("  "), None);
    }
    #[test]
    fn dotted_amount_is_text_unless_clock_context_is_explicit() {
        let t=Date::new(2026,12,24);
        for title in ["Pay 12.50","Buy milk 2.50","Version 1.02"] {
            let e=parse(title,t).unwrap(); assert_eq!((e.title,e.minutes),(title.into(),None));
        }
        let e=parse("Tomorrow pay groceries 2.50",t).unwrap();
        assert_eq!((e.title,e.day,e.minutes),("pay groceries 2.50".into(),t.add(1),None));
        for (text,title,min) in [("Appointment at 12.50","Appointment",770),("Dentist 2.30pm","Dentist",870),("Dentist 12.30 tomorrow","Dentist",750),("Obiad w czwartek 12.00","Obiad",720),("Встреча в 12.30","Встреча",750),("Appointment 12:50","Appointment",770)] {
            let e=parse(text,t).unwrap(); assert_eq!((e.title,e.minutes),(title.into(),Some(min)),"{text}");
        }
    }
    #[test]
    fn invalid_clock_times_do_not_overflow_or_consume_the_title() {
        let t = Date::new(2026, 12, 24);
        for value in ["9223372036854775807:00", "-9223372036854775808:00",
            "9223372036854775807.59", "9223372036854775807pm",
            "24:00", "-1:30", "10:60"] {
            assert_eq!(time(value), None, "{value}");
            let title = format!("Appointment {value}");
            let entry = parse(&title, t).expect("malformed clock is part of the title");
            assert_eq!(entry.title, title);
            assert_eq!(entry.minutes, None);
        }
        assert_eq!(time("00:00"), Some(0));
        assert_eq!(time("23:59"), Some(1439));
        assert_eq!(time("12am"), Some(0));
        assert_eq!(time("12pm"), Some(720));
    }
    #[test]
    fn selected_agenda_day_only_supplies_an_implicit_date_in_each_language() {
        let today=Date::new(2026,12,24); let selected=today.add(4);
        for text in ["Reset today 00:00","Сброс сегодня 00:00","Reset dzisiaj 00:00"] {
            let e=parse(text,today).unwrap(); assert!(e.explicit_day); assert_eq!(e.day_or(selected),today); assert_eq!(e.minutes,Some(0));
        }
        for text in ["Reset tomorrow 00:00","Сброс завтра 00:00","Reset jutro 00:00"] {assert_eq!(parse(text,today).unwrap().day_or(selected),today.add(1));}
        let e=parse("Reset 00:00",today).unwrap();assert!(!e.explicit_day);assert_eq!(e.day_or(selected),selected);
        assert_eq!(parse("Release",today).unwrap().minutes,None);
    }
    #[test]
    fn durations() {
        for (s, v) in [("25", 1500), ("10m", 600), ("1h 30m", 5400), ("1h30", 0), ("90s", 90), ("1ч 30 мин", 5400), ("90 секунд", 90), ("1:30", 90), ("5 min", 300), ("0", 0), ("abc", 0), ("99999999999999999999h", 0),
            ("1.5h", 5400), ("2,5 min", 150), ("0.5 h 10m", 2400), ("1,25ч30сек", 4530),
            ("0.5s", 1), ("1..5h", 0), ("1,5.0h", 0), ("1.5", 0), (".5h", 0),
            ("1.h", 0), ("-1.5h", 0), ("1!5h", 0), ("24.001h", 0)] {
            assert_eq!(duration(s).unwrap_or(0), v, "{s}");
        }
    }
}
