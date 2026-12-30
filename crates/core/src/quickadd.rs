//! "Dentist tomorrow 3pm" / "Dentysta jutro 15:30" → a title, a day and maybe a time. The words come from the files of the
//! languages, see `Words`.
use crate::date::Date;
use crate::i18n::{locales, words, Locale, Words};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub title: String,
    pub day: Date,
    /// Only an explicitly named day overrides the selected calendar page.
    pub explicit_day: bool,
    /// Minutes after midnight. `None` means a thing to do, not an appointment.
    pub minutes: Option<i64>,
}
impl Entry { pub fn day_or(&self, default: Date)->Date { if self.explicit_day { self.day } else { default } } }

type Say<'a> = &'a [&'static Words];
type Of = fn(&Words) -> &Vec<&'static str>;

fn has(say: Say, of: Of, word: &str) -> bool {
    say.iter().any(|w| of(w).contains(&word))
}
/// How many of the words from `at` on are one of these phrases, the longest one counts.
fn phrase(say: Say, of: Of, low: &[String], at: usize) -> Option<usize> {
    let fits = |p: &str| {
        let n = p.split(' ').count();
        (at + n <= low.len() && p.split(' ').zip(&low[at..]).all(|(p, l)| means(say, l, p))).then_some(n)
    };
    say.iter().flat_map(|w| of(w)).filter_map(|p| fits(p)).max()
}
/// The word itself, or with something short that the language puts behind it.
fn means(say: Say, written: &str, word: &str) -> bool {
    written.strip_prefix(word).is_some_and(|end| end.is_empty() || has(say, |w| &w.particles, end))
}
/// How many of the last words are one of these phrases.
fn ends_with(say: Say, of: Of, low: &[String]) -> usize {
    let fits = |p: &str| {
        let n = p.split(' ').count();
        (n <= low.len() && p.split(' ').eq(low[low.len() - n..].iter().map(String::as_str))).then_some(n)
    };
    say.iter().flat_map(|w| of(w)).filter_map(|p| fits(p)).max().unwrap_or(0)
}

/// `15:30`, `3pm`, `15h30`, `下午3点半`.
struct Time {
    h: i64,
    m: Option<i64>,
    pm: Option<bool>,
    /// Said to be a time by more than its digits.
    sure: bool,
    /// Written like a price.
    dotted: bool,
    /// What follows the hour is a word for it, so minutes may still come.
    open: bool,
}
impl Time {
    fn read(say: Say, tok: &str) -> Option<Time> {
        // Turkish places a known grammatical suffix after a clock. Do not
        // accept arbitrary words/punctuation as part of a numeric time.
        let digits = numeric_digits(tok)?;
        let tok = digits.split_once(['\'', '’']).filter(|t| ["da", "de", "ta", "te"].contains(&t.1)).map_or(digits.as_str(), |t| t.0);
        let tok = say.iter().flat_map(|w| &w.particles).filter_map(|p| tok.strip_suffix(p)).min_by_key(|t| t.len()).unwrap_or(tok);
        let cut = |of: Of| say.iter().flat_map(|w| of(w)).filter_map(|p| tok.strip_suffix(p).or_else(|| tok.strip_prefix(p))).min_by_key(|t|t.len());
        let (body, pm) = match (cut(|w| &w.pm), cut(|w| &w.am)) {
            (Some(t), _) => (t.trim(), Some(true)),
            (_, Some(t)) => (t.trim(), Some(false)),
            _ => (tok, None),
        };
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        let (h, rest) = body.split_at(digits);
        let mut t = Time { h: h.parse().ok().filter(|_| digits <= 2)?, m: None, pm, sure: pm.is_some(), dotted: false, open: false };
        if rest.is_empty() {
            return Some(t);
        }
        t.sure = true;
        if let Some(m) = rest.strip_prefix([':', '.']) {
            if m.len()!=2 || !m.bytes().all(|b|b.is_ascii_digit()) { return None; }
            t.m = Some(m.parse().ok()?);
            t.dotted = rest.starts_with('.') && pm.is_none();
            return Some(t);
        }
        let m = say.iter().flat_map(|w| &w.clock).filter_map(|c| rest.strip_prefix(c)).min_by_key(|m| m.len())?;
        t.open = m.is_empty();
        t.m = if m.is_empty() { None } else { Some(minutes(say, m)?) };
        Some(t)
    }
    fn minutes(&self) -> Option<i64> {
        let h = match self.pm {
            Some(p) if (1..=12).contains(&self.h) => self.h % 12 + if p { 12 } else { 0 },
            Some(_) => return None,
            None => self.h,
        };
        let m = self.m.unwrap_or(0);
        ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
    }
}
/// The part after the hour: `30`, `30分`, or half of it.
fn minutes(say: Say, m: &str) -> Option<i64> {
    let m = numeric_digits(m)?;
    let m = m.as_str();
    if ["半", "반"].contains(&m) {
        return Some(30);
    }
    let n = m.bytes().take_while(u8::is_ascii_digit).count();
    ((1..=2).contains(&n) && (n == 2 && m.len() == 2 || has(say, |w| &w.minutes, &m[n..]))).then(|| m[..n].parse().ok())?
}

/// A time that begins at this word: minutes after midnight, how many words it takes, and whether it could be a price.
fn time_at(say: Say, low: &[String], at: usize) -> Option<(i64, usize, bool)> {
    // The part of the day and how many words it takes: "pm", "de la tarde".
    let half = |i: usize| {
        let pm = phrase(say, |w| &w.pm, low, i).map(|n| (true, n));
        pm.or_else(|| Some((false, phrase(say, |w| &w.am, low, i)?)))
    };
    let mut i = at;
    let before = half(at);
    i += before.map_or(0, |h| h.1);
    let hour = low.get(i)?;
    let mut t = Time::read(say, hour)?;
    i += 1;
    if low.get(i).is_some_and(|w| say.iter().flat_map(|s| &s.clock).any(|c| means(say, w, c))) {
        // "15 Uhr", or "15.30 Uhr"
        (t.sure, t.open, t.dotted) = (true, t.m.is_none(), false);
        i += 1;
    }
    if t.open {
        if let Some(next) = low.get(i) {
            if let Some(m) = minutes(say, next) {
                t.m = Some(m);
                i += 1;
            } else if regional_minute_candidate(hour, next) {
                // A malformed regional minute field is not invisible.
                // Keep the entire hour/minute phrase as text, not 15:00.
                return None;
            }
        }
    }
    if before.is_some() && t.pm.is_some() { return None; }
    let after = half(i).filter(|_| before.is_none() && t.pm.is_none());
    i += after.map_or(0, |h| h.1);
    t.pm = t.pm.or(before.or(after).map(|h| h.0));
    t.dotted &= t.pm.is_none();
    (t.sure || t.pm.is_some()).then_some(())?;
    Some((t.minutes()?, i - at, t.dotted))
}

fn regional_mark(c: char) -> bool {
    digit(c).is_some_and(|(_, set)| set != 0) || matches!(c, '٫' | '٬' | '،' | '؛')
}
fn bidi_format(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
fn regional_minute_candidate(hour: &str, minute: &str) -> bool {
    (hour.chars().any(regional_mark) || minute.chars().any(regional_mark))
        && minute.chars().any(|c| digit(c).is_some())
        && minute.chars().all(|c| digit(c).is_some() || bidi_format(c)
            || matches!(c, '.' | ',' | ':' | '/' | '٫' | '٬' | '،' | '؛' | '+' | '-' | '−'))
}

/// A short form is a day after a joiner ("on sat", "w pt"), or when it is not the first word and nothing but a time follows
/// it ("Dentist sat 3pm"). Never right after "the".
fn means_day(say: Say, low: &[String], at: usize, n: usize) -> bool {
    if ends_with(say, |w| &w.joiners, &low[..at]) > 0 {
        return true;
    }
    let rest = at + n;
    at > 0 && low[at - 1] != "the" && (rest == low.len() || time_at(say, low, rest).is_some_and(|t| rest + t.1 == low.len()))
}
/// A day that begins at this word, and how many words it takes.
fn day_at(say: Say, low: &[String], at: usize, today: Date) -> Option<(Date, usize)> {
    let near: [(Of, i64); 3] = [(|w| &w.today, 0), (|w| &w.tomorrow, 1), (|w| &w.after_tomorrow, 2)];
    let near = near.into_iter().filter_map(|(of, days)| Some((today.add(days), phrase(say, of, low, at)?)));
    let days: [Of; 7] = [|w| &w.days[0], |w| &w.days[1], |w| &w.days[2], |w| &w.days[3], |w| &w.days[4], |w| &w.days[5], |w| &w.days[6]];
    let named = days.into_iter().enumerate().filter_map(|(wd, of)| {
        let n = phrase(say, of, low, at)?;
        if has(say, |w| &w.short, &low[at]) && !means_day(say, low, at, n) {
            return None;
        }
        let ahead = (wd as i64 - today.weekday() as i64).rem_euclid(7);
        Some((today.add(if ahead == 0 { 7 } else { ahead }), n))
    });
    // Installed keyboard languages may share a short spelling with
    // different weekdays (German `so`, Czech `so`). Longest phrase wins
    // only when it identifies a unique date, never by locale iteration order.
    let mut best:Option<(Date,usize)>=None;
    let mut conflict=false;
    for (date,n) in near.chain(named) {
        match best {
            None=>{best=Some((date,n));conflict=false;}
            Some((_,length)) if n>length=>{best=Some((date,n));conflict=false;}
            Some((old,length)) if n==length && old!=date=>conflict=true,
            _=>{}
        }
    }
    if conflict {None}else{best}
}

/// Split only a leading localized day/clock where words are normally joined.
/// The normalized spelling is for recognition only: retain exact original
/// title slices (including full-width characters) rather than transliterating
/// the user's appointment text. Each narrow character corresponds to one
/// original Unicode scalar.
fn packed_parts<'a>(w: &'static Words, part: &'a str) -> Vec<&'a str> {
    let normalized=wide(part);
    let mut rest=normalized.as_str();
    let mut original=part;
    let mut out=Vec::new();
    let half=|t:&str| w.am.iter().chain(&w.pm).filter(|h|t.starts_with(**h)).map(|h|h.len()).max();
    let byte_at=|text:&str,n:usize|text.char_indices().nth(n).map_or(text.len(),|(i,_)|i);
    loop {
        let days=[&w.today,&w.tomorrow,&w.after_tomorrow].into_iter().chain(&w.days).flatten();
        let day=days.filter(|d|rest.starts_with(**d)).map(|d|d.len()).max();
        let time=|| {
            let from=half(rest).unwrap_or(0);
            let ends=rest.char_indices().map(|(i,c)|i+c.len_utf8()).filter(|end|*end>from).take(16);
            let ends=ends.filter(|end|!w.particles.iter().any(|p|rest[..*end].ends_with(p)));
            ends.filter(|end| {
                // Reject an apparently valid prefix of an invalid longer
                // numeric clock, e.g. 12:300 or 12:30.5.
                let tail=&rest[*end..];
                !tail.starts_with(|c:char|digit(c).is_some()||bidi_format(c)||matches!(c,':'|'.'|','|'٫'|'٬'))
                    && Time::read(&[w],&rest[..*end]).is_some_and(|t|
                        t.sure && t.minutes().is_some() && (!t.dotted || tail.is_empty()))
            }).last()
        };
        let Some(end)=day.or_else(time) else { break };
        let goes_on=|t:&str|t.starts_with(|c:char|digit(c).is_some())||half(t).is_some();
        let mut tail=&rest[end..];
        if let Some(t)=w.particles.iter().filter_map(|p|tail.strip_prefix(p).filter(|t|*p!="の"||goes_on(t))).min_by_key(|t|t.len()) { tail=t; }
        // `明日の会議の資料` is a title, not a date. Nor does an arbitrary
        // Latin/alphanumeric suffix make a compact Chinese clock valid.
        if !w.particles.is_empty() && tail.len()+end==rest.len() && !tail.is_empty() && !goes_on(tail) { break; }
        if day.is_none() && tail.starts_with(|c:char|c.is_ascii_alphanumeric()) { break; }
        let prefix=byte_at(original,rest[..end].chars().count());
        let consumed=byte_at(original,rest[..rest.len()-tail.len()].chars().count());
        out.push(&original[..prefix]);
        original=&original[consumed..];
        rest=tail;
    }
    if !original.is_empty() { out.push(original); }
    out
}

pub fn parse(text: &str, today: Date) -> Option<Entry> { read(&words(), text, today) }
fn read(say: Say, text: &str, today: Date) -> Option<Entry> {
    let toks: Vec<&str> = text.split_whitespace().flat_map(|part| {
        // When several installed input languages join words, use the
        // longest verified segmentation; leave all other text untouched.
        say.iter().filter(|w|w.no_spaces).map(|w|packed_parts(w,part))
            .max_by_key(|p|p.len()).unwrap_or_else(||vec![part])
    }).collect();
    let low: Vec<String> = toks.iter().map(|t| wide(t).trim_matches([',', ';', '،', '؛']).to_lowercase()).collect();
    let mut day = None;
    let mut minutes = None;
    // The places of the words that make the title.
    let mut words: Vec<usize> = Vec::new();
    let drop_joiner = |words: &mut Vec<usize>| {
        let last: Vec<String> = words.iter().map(|i| low[*i].clone()).collect();
        words.truncate(words.len() - ends_with(say, |w| &w.joiners, &last));
    };
    // "12.50" may be a price. It is a time next to a day or after "at", so until then it stays a word: its place, and the time.
    let mut maybe: Option<(usize, i64)> = None;
    let mut after_day = false;
    let mut i = 0;
    while i < toks.len() {
        let beside_day = std::mem::take(&mut after_day);
        if minutes.is_none() {
            if let Some((m, n, dotted)) = time_at(say, &low, i) {
                if dotted && !beside_day && ends_with(say, |w| &w.at, &low[..i]) == 0 {
                    maybe = Some((words.len(), m));
                    words.push(i);
                    i += 1;
                    continue;
                }
                minutes = Some(m);
                drop_joiner(&mut words);
                i += n;
                continue;
            }
        }
        if day.is_none() {
            if let Some((d, n)) = day_at(say, &low, i, today) {
                day = Some(d);
                after_day = true;
                if let Some((_, m)) = maybe.filter(|m| minutes.is_none() && m.0 + 1 == words.len()) {
                    minutes = Some(m);
                    words.pop();
                }
                drop_joiner(&mut words);
                i += n;
                continue;
            }
        }
        words.push(i);
        i += 1;
    }
    let title = words.iter().map(|i| toks[*i]).collect::<Vec<_>>().join(" ").trim_matches([',', ' ']).to_string();
    (!title.is_empty()).then_some(Entry { title, day: day.unwrap_or(today), explicit_day: day.is_some(), minutes })
}

/// A calendar-only calculation in Start search. Never creates an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DaySum { Date(Date), Days(u64) }

pub fn day_sum(text: &str, today: Date) -> Option<DaySum> {
    day_sum_with(&words(), text, today)
}

fn day_sum_with(say: Say, text: &str, today: Date) -> Option<DaySum> {
    if text.len() > 160 || !good_day(today) { return None; }
    let text = numeric_digits(&wide(text))?.to_lowercase().replace('+', " + ");
    let low: Vec<String> = text.split_whitespace().map(str::to_owned).collect();
    let mut ops = low.iter().enumerate().filter(|(_, s)| matches!(s.as_str(), "+" | "-" | "−" | "–"));
    let (at, op) = ops.next()?;
    if at == 0 || at + 1 == low.len() || ops.next().is_some() { return None; }
    let from = date_operand(say, &low[..at], today)?;
    let rhs = &low[at+1..];
    let [first, ..] = rhs else { return None };
    // Two separate numeric tokens are not joined, and a missing separator
    // can't transform an ISO date into a day count.
    let digits = first.bytes().take_while(u8::is_ascii_digit).count();
    let (num, suffix) = first.split_at(digits);
    let unit = match rhs {
        [_] => Some(suffix),
        [_, unit] if suffix.is_empty() => Some(unit.as_str()),
        _ => None,
    };
    if unit.is_some_and(|u| matches!(u, "" | "d" | "day" | "days" | "д" | "день" |
        "дня" | "дней" | "dzień" | "dni"))
    {
        let delta: i64 = num.parse().ok()?;
        if delta > 365_250 { return None; }
        let date = from.add(if op == "+" { delta } else { -delta });
        return good_day(date).then_some(DaySum::Date(date));
    }
    let to = date_operand(say, rhs, today).filter(|_| op != "+")?;
    Some(DaySum::Days(from.days().abs_diff(to.days())))
}

fn good_day(d: Date) -> bool {
    (1..=9999).contains(&d.y) && (1..=12).contains(&d.m) && (1..=d.month_len()).contains(&d.d)
}
fn date_operand(say: Say, low: &[String], today: Date) -> Option<Date> {
    if let [word] = low {
        if word.len() == 10 && word.as_bytes().iter().enumerate()
            .all(|(i, b)| if matches!(i, 4 | 7) { *b == b'-' } else { b.is_ascii_digit() })
        {
            return Date::parse(word).filter(|d| good_day(*d));
        }
        let short = word.strip_suffix('.');
        let parts = short.unwrap_or(word).split('.').map(|s| {
            (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<i32>().ok()).flatten()
        }).collect::<Option<Vec<_>>>();
        let day = |y, m: i32, d: i32| {
            let d = Date::new(y, u8::try_from(m).ok()?, u8::try_from(d).ok()?);
            good_day(d).then_some(d)
        };
        match parts.as_deref() {
            Some([d, m]) if short.is_some() => return (today.y..=today.y + 8)
                .filter_map(|y| day(y, *m, *d)).find(|x| *x >= today),
            Some([y @ 1000..=9999, m, d]) => return day(*y, *m, *d),
            Some([d, m, y @ 1000..=9999]) => return day(*y, *m, *d),
            _ => {}
        }
    }
    day_at(say, low, 0, today).filter(|(d, n)| *n == low.len() && good_day(*d)).map(|(d, _)| d)
}

/// The wide letters and signs of a Chinese or Japanese keyboard as ordinary ones.
pub(crate) fn wide(text: &str) -> String {
    text.chars().map(|c| match c {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        '\u{3000}' => ' ',
        c => c,
    }).collect()
}

/// Digit value and its keyboard spelling; unrelated Unicode text stays intact.
pub(crate) fn digit(c: char) -> Option<(char, u8)> {
    let (base, set) = match c {
        '0'..='9' => ('0', 0),
        '٠'..='٩' => ('٠', 1),
        '۰'..='۹' => ('۰', 2),
        _ => return None,
    };
    Some(((b'0' + (c as u32 - base as u32) as u8) as char, set))
}

/// Parser-only spelling. Distinct fields (e.g. hour and minute, or timer
/// units) may use different keyboards; a single numeric field may not mix
/// digit sets. Regional punctuation retains its actual meaning for callers.
fn numeric_digits(text: &str) -> Option<String> {
    let mut set = None;
    let mut out = String::new();
    for c in text.chars() {
        if let Some((ascii, next)) = digit(c) {
            if set.is_some_and(|old| old != next) { return None; }
            set = Some(next);
            out.push(ascii);
        } else {
            if !matches!(c, '.' | ',' | '٫' | '٬') { set = None; }
            out.push(c);
        }
    }
    Some(out)
}

/// Legacy OCR search spelling, not a calendar/time/quantity parser.
pub(crate) fn narrow(text: &str) -> String {
    wide(text).chars().map(|c| {
        if c == '٫' { '.' } else { digit(c).map_or(c, |(ascii, _)| ascii) }
    }).collect()
}
/// Explicit localized timer search command. Prefix matching requires a
/// word boundary in spaced languages; compact CJK timer forms may also use
/// a suffix. The remaining text must satisfy the strict duration grammar.
pub fn timer(text: &str) -> Option<i64> {
    let text=wide(text.trim()).to_lowercase();
    let active=words();
    for w in locales().iter().map(Locale::words) {
        for label in &w.timer {
            let prefix=text.strip_prefix(label).filter(|r|w.no_spaces||r.starts_with(char::is_whitespace));
            let suffix=text.strip_suffix(label).filter(|_|w.no_spaces);
            let mut say=active.clone(); say.push(w);
            for rest in prefix.into_iter().chain(suffix) {
                if let Some(seconds)=length(&say,rest){return Some(seconds);}
            }
        }
    }
    None
}
/// `25`, `10m`, `.5h`, `1h 30`, `90s`, `1:30`, `1:30:00` → seconds.
pub fn duration(text: &str) -> Option<i64> { length(&words(), text) }
fn length(say: Say, text: &str) -> Option<i64> {
    let t = numeric_digits(&wide(text.trim()))?.to_lowercase();
    // U+066B is an explicit decimal; U+066C grouping is not a duration.
    if t.contains('٬') { return None; }
    let t = t.replace('٫', ".");
    if let Ok(m) = t.parse::<i64>() {
        return (1..=1440).contains(&m).then(|| m * 60);
    }
    if t.contains(':') {
        let mut parts = t.split(':').map(|s| {
            let s = s.trim();
            (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<i64>().ok()).flatten()
        });
        let (a, b) = (parts.next()??, parts.next()??);
        let v = match parts.next() {
            None if b < 60 => a.checked_mul(60)?.checked_add(b)?,
            Some(Some(c)) if b < 60 && c < 60 && parts.next().is_none() =>
                a.checked_mul(3600)?.checked_add(b * 60 + c)?,
            _ => return None,
        };
        return (v > 0 && v <= DAY_MAX).then_some(v);
    }

    let mut total = 0i64;
    let mut prev: Option<(i64, bool)> = None;
    let mut rest = t.as_str();
    while !rest.is_empty() {
        // Consume a complete number before the unit. Punctuation is not a
        // separator to discard: otherwise 1.5h silently becomes fifteen hours.
        let number_end = rest.find(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ',')).unwrap_or(rest.len());
        let (num, after_number) = rest.split_at(number_end);
        let tail = after_number.trim_start();
        let unit_end = tail.find(|c: char| !c.is_alphabetic()).unwrap_or(tail.len());
        let unit=&tail[..unit_end];
        let scales=[
            (3600,has(say,|w|&w.hours,unit)),
            (60,has(say,|w|&w.minutes,unit)),
            (1,has(say,|w|&w.seconds,unit)),
        ];
        let mut matches=scales.into_iter().filter(|(_,valid)|*valid);
        let bare = tail.is_empty() && unit.is_empty();
        let k = if bare {
            // Only a final lower unit, separated by whitespace, is implicit.
            // Unlike "1h 30", "1h30" and "1h 30.5" are still ambiguous.
            let (last, spaced) = prev?;
            if !spaced || !num.bytes().all(|b| b.is_ascii_digit()) { return None; }
            let value = num.parse::<i64>().ok()?;
            if value >= 60 { return None; }
            match last { 3600 => 60, 60 => 1, _ => return None }
        } else {
            let k = matches.next()?.0;
            if matches.next().is_some() { return None; }
            k
        };
        let decimal = num.split_once(['.', ',']);
        let (integer, fraction) = decimal.map_or((num, None), |(i,f)| (i, Some(f)));
        if !integer.bytes().all(|b| b.is_ascii_digit()) || (integer.is_empty() && fraction.is_none()) { return None; }
        let whole = if integer.is_empty() { 0 } else { integer.parse::<i64>().ok()? };
        let mut seconds = whole.checked_mul(k)?;
        if let Some(f) = fraction {
            if f.is_empty() || f.len() > 9 || !f.bytes().all(|b| b.is_ascii_digit()) { return None; }
            let scale = 10i64.pow(f.len() as u32);
            seconds = seconds.checked_add((f.parse::<i64>().ok()?.checked_mul(k)? + scale/2) / scale)?;
        }
        total = total.checked_add(seconds)?;
        if total > DAY_MAX { return None; }
        let next = &tail[unit_end..];
        rest = next.trim_start();
        prev = Some((k, rest.len() < next.len()));
    }
    (total > 0).then_some(total)
}
const DAY_MAX: i64 = 86_400;

#[cfg(test)]
mod tests {
    use super::*;
    fn say(codes: &[&str]) -> Vec<&'static Words> {
        codes.iter().map(|c| crate::i18n::find(c).unwrap().words()).collect()
    }
    fn some() -> Vec<&'static Words> {
        say(&["en", "pl", "ru"])
    }
    #[test]
    fn understands() {
        let t = Date::new(2026, 12, 24); // Thursday
        let p = |s: &str| read(&some(), s, t).map(|e| (e.title, e.day, e.minutes));
        assert_eq!(p("Dentist 3pm"), Some(("Dentist".into(), t, Some(900))));
        assert_eq!(p("Dentist at 3 pm tomorrow"), Some(("Dentist".into(), t.add(1), Some(900))));
        assert_eq!(p("Dentist at 3 pm, room 5"), Some(("Dentist room 5".into(), t, Some(900))), "as with \"3pm,\"");
        assert_eq!(p("Dentysta jutro o 15:30"), Some(("Dentysta".into(), t.add(1), Some(930))));
        assert_eq!(p("Call Sam on Friday"), Some(("Call Sam".into(), t.add(1), None)));
        assert_eq!(p("Obiad w czwartek 12.00"), Some(("Obiad".into(), t.add(7), Some(720))));
        assert_eq!(p("Стоматолог завтра в 15:30"), Some(("Стоматолог".into(), t.add(1), Some(930))));
        assert_eq!(p("Обед сегодня в 13:00"), Some(("Обед".into(), t, Some(780))));
        assert_eq!(p("Звонок послезавтра"), Some(("Звонок".into(), t.add(2), None)));
        assert_eq!(p("Обед в четверг 12:00"), Some(("Обед".into(), t.add(7), Some(720))));
        for (name, ahead) in [("понедельник", 4), ("вторник", 5), ("среду", 6), ("пятницу", 1), ("субботу", 2), ("воскресенье", 3)] {
            assert_eq!(p(&format!("Звонок в {name}")), Some(("Звонок".into(), t.add(ahead), None)));
        }
        assert_eq!(p("Buy 2 tickets"), Some(("Buy 2 tickets".into(), t, None)));
        assert_eq!(p("15:00"), None);
        assert_eq!(p("  "), None);
    }
    #[test]
    fn a_price_is_not_a_time() {
        let t = Date::new(2026, 12, 24); // Thursday
        let p = |s: &str| read(&some(), s, t).map(|e| (e.title, e.day, e.minutes)).unwrap();
        assert_eq!(p("Pay 12.50"), ("Pay 12.50".into(), t, None));
        assert_eq!(p("Pay 12.50 on Friday"), ("Pay 12.50".into(), t.add(1), None));
        assert_eq!(p("Pay 12.50 at 15:00"), ("Pay 12.50".into(), t, Some(900)));
        assert_eq!(p("Spend it on 12.50"), ("Spend it on 12.50".into(), t, None));
        assert_eq!(p("Obiad o 12.30"), ("Obiad".into(), t, Some(750)));
        assert_eq!(p("Lunch at 12.30"), ("Lunch".into(), t, Some(750)));
        assert_eq!(p("Lunch tomorrow at 12.30"), ("Lunch".into(), t.add(1), Some(750)));
        assert_eq!(p("Lunch tomorrow 12.30"), ("Lunch".into(), t.add(1), Some(750)));
        assert_eq!(p("Lunch 12.30 tomorrow"), ("Lunch".into(), t.add(1), Some(750)));
        assert_eq!(p("Lunch 3.30pm"), ("Lunch".into(), t, Some(930)));
        assert_eq!(p("Lunch 3.30 pm"), ("Lunch".into(), t, Some(930)));
    }
    #[test]
    fn short_day_names_only_where_a_day_is_meant() {
        let t = Date::new(2026, 12, 24); // Thursday
        let p = |s: &str| read(&some(), s, t).map(|e| (e.title, e.day, e.minutes));
        // After a joiner.
        assert_eq!(p("Call Sam on fri"), Some(("Call Sam".into(), t.add(1), None)));
        assert_eq!(p("Kino w pt"), Some(("Kino".into(), t.add(1), None)));
        // Not the first word, and nothing but a time after it.
        assert_eq!(p("Dentist sat 3pm"), Some(("Dentist".into(), t.add(2), Some(900))));
        assert_eq!(p("Dentist sat 3 pm"), Some(("Dentist".into(), t.add(2), Some(900))));
        assert_eq!(p("Dentysta sob 15:30"), Some(("Dentysta".into(), t.add(2), Some(930))));
        assert_eq!(p("Dentist sat"), Some(("Dentist".into(), t.add(2), None)));
        // Ordinary words.
        assert_eq!(p("Watch the sun rise"), Some(("Watch the sun rise".into(), t, None)));
        assert_eq!(p("Watch the sun"), Some(("Watch the sun".into(), t, None)));
        assert_eq!(p("Get wed in Vegas"), Some(("Get wed in Vegas".into(), t, None)));
        assert_eq!(p("Sat exam"), Some(("Sat exam".into(), t, None)));
        // Full names keep working anywhere.
        assert_eq!(p("Saturday brunch"), Some(("brunch".into(), t.add(2), None)));
        assert_eq!(p("Brunch the saturday"), Some(("Brunch the".into(), t.add(2), None)));
    }
    #[test]
    fn other_languages() {
        let t = Date::new(2026, 12, 24); // Thursday
        let all = [
            ("de", "Zahnarzt morgen um 15 Uhr", "Zahnarzt", 1, Some(900)),
            ("de", "Zahnarzt übermorgen 15 Uhr 30", "Zahnarzt", 2, Some(930)),
            ("de", "Essen am Samstag 12.30 Uhr", "Essen", 2, Some(750)),
            ("de", "Kino Sa 20 Uhr", "Kino", 2, Some(1200)),
            ("de", "Was tun", "Was tun", 0, None),
            ("fr", "Dentiste demain à 15h30", "Dentiste", 1, Some(930)),
            ("fr", "déjeuner 13h", "déjeuner", 0, Some(780)),
            ("fr", "Appeler Luc après-demain", "Appeler Luc", 2, None),
            ("fr", "Dîner samedi 20 h", "Dîner", 2, Some(1200)),
            ("es", "Dentista mañana a las 15:30", "Dentista", 1, Some(930)),
            ("es", "Dentista pasado mañana a las 9", "Dentista a las 9", 2, None),
            ("es", "Comer el sábado 14:00", "Comer", 2, Some(840)),
            ("es", "Cena a las 9 de la noche", "Cena", 0, Some(1260)),
            ("it", "Dentista domani alle ore 15:30", "Dentista", 1, Some(930)),
            ("it", "Cena sabato alle 20:00", "Cena", 2, Some(1200)),
            ("pt", "Dentista amanhã às 15h30", "Dentista", 1, Some(930)),
            ("pt", "Ligar depois de amanhã às 9h", "Ligar", 2, Some(540)),
            ("pt", "Jantar no sábado 20:00", "Jantar", 2, Some(1200)),
            ("pt", "A segunda parte", "A segunda parte", 0, None),
            ("pt", "Depois de amanhã, 9h dentista", "dentista", 2, Some(540)),
            ("pt", "Ligar depois de comer", "Ligar depois de comer", 0, None),
            ("pt", "Dentista 9h amanhã", "Dentista", 1, Some(540)),
            ("cs", "Zubař zítra v 15:30", "Zubař", 1, Some(930)),
            ("cs", "Oběd v sobotu 12:00", "Oběd", 2, Some(720)),
            ("hu", "Fogorvos holnap 15 óra", "Fogorvos", 1, Some(900)),
            ("hu", "Ebéd szombaton 12:30", "Ebéd", 2, Some(750)),
            ("hu", "Holnapután hívd Annát", "hívd Annát", 2, None),
            ("tr", "Dişçi yarın 15:30'da", "Dişçi", 1, Some(930)),
            ("tr", "Yemek cumartesi saat 13:00", "Yemek", 2, Some(780)),
            ("tr", "Yemek akşam 8", "Yemek", 0, Some(1200)),
            ("tr", "Annemi ara öbür gün", "Annemi ara", 2, None),
            ("vi", "Nha sĩ ngày mai lúc 15h30", "Nha sĩ", 1, Some(930)),
            ("vi", "Ăn trưa thứ bảy 12 giờ", "Ăn trưa", 2, Some(720)),
            ("vi", "Họp 3 giờ chiều", "Họp", 0, Some(900)),
            ("ko", "내일 오후 3시 치과", "치과", 1, Some(900)),
            ("ko", "토요일 12시 30분 점심", "점심", 2, Some(750)),
            ("ko", "내일 15:30에 치과", "치과", 1, Some(930)),
            ("zh-cn", "明天下午3点看牙医", "看牙医", 1, Some(900)),
            ("zh-cn", "周六12点半午餐", "午餐", 2, Some(750)),
            ("zh-cn", "后天 15：30 开会", "开会", 2, Some(930)),
            ("zh-cn", "买2张票", "买2张票", 0, None),
            ("zh-tw", "明天下午3點30分看牙醫", "看牙醫", 1, Some(930)),
            ("zh-tw", "看牙醫 星期六 15:30", "看牙醫", 2, Some(930)),
            ("ja", "明日の15時に歯医者", "歯医者", 1, Some(900)),
            ("ja", "明後日 15時30分 会議", "会議", 2, Some(930)),
            ("ja", "土曜日に買い物", "買い物", 2, None),
            ("ja", "午後３時に電話", "電話", 0, Some(900)),
            ("ja", "明日の会議の資料", "明日の会議の資料", 0, None),
            ("ja", "今日中に返事", "今日中に返事", 0, None),
        ];
        for (code,text,title,ahead,time) in all {
            let e=read(&say(&["en",code]),text,t).unwrap_or_else(||panic!("{code}: {text}"));
            assert_eq!((e.title.as_str(),e.day.days()-t.days(),e.minutes),(title,ahead,time),"{code}: {text}");
        }
    }
    #[test]
    fn selected_agenda_day_remains_only_an_implicit_default() {
        let (t,page)=(Date::new(2026,12,24),Date::new(2026,12,30));
        let p=|s|read(&some(),s,t).map(|e|(e.title.clone(),e.day_or(page),e.explicit_day));
        assert_eq!(p("Lunch 13:00"),Some(("Lunch".into(),page,false)));
        assert_eq!(p("Lunch today 13:00"),Some(("Lunch".into(),t,true)));
        assert_eq!(p("Obiad dzisiaj"),Some(("Obiad".into(),t,true)));
        assert_eq!(p("Lunch tomorrow"),Some(("Lunch".into(),t.add(1),true)));
        assert_eq!(p("Today read the Monday report"),Some(("read the Monday report".into(),t,true)));
        for text in ["Reset today 00:00","Сброс сегодня 00:00","Reset dzisiaj 00:00"] {
            let e=parse(text,t).unwrap(); assert_eq!((e.day_or(page),e.minutes,e.explicit_day),(t,Some(0),true));
        }
    }
    #[test]
    fn strict_clocks_and_title_preservation() {
        let t=Date::new(2026,12,24);
        for value in ["9223372036854775807:00","-9223372036854775808:00","9223372036854775807pm",
            "0pm","13pm","24:00","-1:30","10:60","10:-1","12:3","15:30'abc"] {
            let text=format!("Appointment {value}");
            let e=read(&some(),&text,t).unwrap();assert_eq!((e.title.as_str(),e.minutes),(text.as_str(),None),"{value}");
        }
        for (text,minutes) in [("Appointment 00:00",0),("Appointment 23:59",1439),("Appointment 12am",0),("Appointment 12pm",720)] {
            assert_eq!(read(&some(),text,t).unwrap().minutes,Some(minutes));
        }
        let e=read(&say(&["en","zh-cn"]),"明天下午３点看Ａ片",t).unwrap();
        assert_eq!((e.title,e.day,e.minutes),("看Ａ片".into(),t.add(1),Some(900)));
        let e=read(&say(&["en","zh-cn"]),"12：300abc",t).unwrap();
        assert_eq!((e.title,e.minutes),("12：300abc".into(),None));
        for text in ["Pay 12.50","Buy milk 2.50","Version 1.02","Tomorrow pay groceries 2.50"] {
            assert_eq!(read(&some(),text,t).unwrap().minutes,None,"{text}");
        }
        // Multiple no-space input languages are supported without rewriting
        // the title, and one language's shorter prefix cannot win by order.
        let e=read(&say(&["en","zh-cn","ja"]),"明日の15時に歯医者",t).unwrap();
        assert_eq!((e.title,e.day,e.minutes),("歯医者".into(),t.add(1),Some(900)));
    }
    #[test]
    fn regional_time_and_duration_fields_are_exact() {
        let t=Date::new(2026,12,24);
        let say=say(&["en","de"]);
        let e=read(&say,"موعد tomorrow ١٥:30؛",t).unwrap();
        assert_eq!((e.title.as_str(),e.day,e.minutes),("موعد",t.add(1),Some(930)));
        for text in ["Meet at ١٥٫٣٠", "Meet ١5:٣٠", "Meet ١٥ Uhr ٩٩٩",
            "Meet ١٥ Uhr ٣۰", "Meet ١٥ Uhr ٣٠٫٥", "Meet 15 Uhr +٣٠",
            "Meet ١٥ Uhr +30", "Meet ١٥ Uhr −٣٠", "Meet ١٥ Uhr \u{200f}٣٠",
            "Meet ١٥ Uhr ٣\u{200f}٠", "Meet ١٥ Uhr ٣٠،٣١"] {
            let e=read(&say,text,t).unwrap();
            assert_eq!((e.title.as_str(),e.minutes),(text,None),"{text}");
        }
        assert_eq!(length(&say,"١h ۳۰m"),Some(5400));
        assert_eq!(length(&say,"١٫٥h"),Some(5400));
        assert_eq!(length(&say,"١5m"),None);
        assert_eq!(length(&say,"١٬٠٠٠s"),None);
        assert_eq!(day_sum_with(&say,"２０２６-۱۲-۲۴ + ٣",t),Some(DaySum::Date(t.add(3))));
        assert_eq!(day_sum_with(&say,"۲۰۲6-۱۲-۲۴ + ٣",t),None);
    }
    #[test]
    fn date_arithmetic_does_not_consume_prices_bare_dates_or_partial_entries() {
        let t = Date::new(2026, 12, 24);
        let sum = |text| day_sum_with(&some(), text, t);
        for (text, date) in [("today+90", t.add(90)), ("friday - 2 days", t.add(-1)),
            ("завтра − 3 дня", t.add(-2)), ("jutro + 3 dni", t.add(4)),
            ("2028-02-29 - 1", Date::new(2028, 2, 28)),
            ("1.2.2027 + 7", Date::new(2027, 2, 8))] {
            assert_eq!(sum(text), Some(DaySum::Date(date)), "{text}");
        }
        assert_eq!(sum("24.12. - today"), Some(DaySum::Days(0)));
        assert_eq!(sum("today - 2027-01-01"), Some(DaySum::Days(8)));
        for text in ["2027-01-01", "2027-02-29 - 2", "today + 2 3", "today + 1.5",
            "today + 9999999999999", "today + tomorrow", "today + 15 min",
            "24.12 - today", "today - tomorrow meeting", "today + - 2",
            "today +", "+ 1", "9999-12-31 + 1", "2027-00-01 + 2"] {
            assert_eq!(sum(text), None, "{text}");
        }
    }
    #[test]
    fn durations() {
        for (s, v) in [("25", 1500), ("10m", 600), ("1h 30m", 5400), ("1h30", 0), ("90s", 90), ("1ч 30 мин", 5400), ("90 секунд", 90), ("1:30", 90), ("5 min", 300), ("0", 0), ("abc", 0), ("99999999999999999999h", 0),
            ("1.5h", 5400), ("2,5 min", 150), ("0.5 h 10m", 2400), ("1,25ч30сек", 4530),
            ("0.5s", 1), ("1..5h", 0), ("1,5.0h", 0), ("1.5", 0), (".5h", 1800),
            ("1.h", 0), ("-1.5h", 0), ("1!5h", 0), ("24.001h", 0),
            ("1:-30",0),("1:60",0),("5-10 min",0),("5/10m",0),("1 30m",0),("5m!",0),
            ("1 hour 2 minutes",3720),("1 godzinę 2 minuty",3720),("45 sekund",45),
            ("1h 30",5400),("1ч 30",5400),("1 min 15",75),("1:30:00",5400),("٠:٠١:٠٥",65),
            ("1h .5m",3630),("1h 60",0),("1h -3",0),("1h 30.5",0),("1h 30 5",0),
            ("1:60:00",0),("1:00:60",0),("1:1:1:1",0),("1:+2:3",0),("24:00:01",0)] {
            assert_eq!(duration(s).unwrap_or(0), v, "{s}");
        }
    }
    #[test]
    fn conflicting_short_dates_and_compact_prices_stay_literal() {
        let t=Date::new(2026,12,24);
        for order in [["en","de","cs"],["en","cs","de"]] {
            let e=read(&say(&order),"Lunch so 12:30",t).unwrap();
            assert_eq!((e.title,e.day,e.explicit_day,e.minutes),("Lunch so".into(),t,false,Some(750)));
        }
        let german=read(&say(&["en","de"]),"Lunch so 12:30",t).unwrap();
        let czech=read(&say(&["en","cs"]),"Lunch so 12:30",t).unwrap();
        assert_eq!((german.day,czech.day),(t.add(3),t.add(2)));
        assert!(german.explicit_day && czech.explicit_day);
        for (text,title,explicit,minutes) in [("12.50元 付款","12.50元 付款",false,None),
            ("明天12.50元","12.50元",true,None),("明天１２．５０元","１２．５０元",true,None),
            ("明天12.50 付款","付款",true,Some(770)),("明天下午3点付款","付款",true,Some(900))] {
            let e=read(&say(&["en","zh-cn"]),text,t).unwrap();
            assert_eq!((e.title.as_str(),e.explicit_day,e.minutes),(title,explicit,minutes),"{text}");
        }
    }
    #[test]
    fn localized_timer_requires_an_exact_command_and_strict_length() {
        for (text,v) in [("Timer 10 Minuten",600),("minuteur 1h 30min",5400),("计时10分钟",600),
            ("10分タイマー",600),("タイマー １時間３０分",5400),("타이머 25",1500),("zamanlayıcı 90 sn",90),
            ("hẹn giờ 5 phút",300),("таймер 1,5 ч",5400),("timer",0),("timers 10",0),("таймер 5-10 минут",0),
            ("timer 1.5",0),("timer 5m!",0),("timer 1.5h",5400)] {
            assert_eq!(timer(text).unwrap_or(0),v,"{text}");
        }
    }
}
