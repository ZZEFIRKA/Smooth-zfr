//! Ranking for Start and Alt+Tab: accent-blind, forgiving, and fast enough to run on every key.

pub fn fold(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'ą' | 'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'ć' | 'ç' | 'č' => 'c',
        'ę' | 'é' | 'è' | 'ê' | 'ë' | 'ě' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ł' => 'l',
        'ń' | 'ñ' | 'ň' => 'n',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
        'ś' | 'š' | 'ß' => 's',
        'ú' | 'ù' | 'û' | 'ü' | 'ů' => 'u',
        'ź' | 'ż' | 'ž' => 'z',
        'ý' | 'ÿ' => 'y',
        'ё' => 'е',
        c => c,
    }
}

/// Additional *display search* approximations from the localized upstream
/// catalogue. Deliberately do not change public fold(): removal matching,
/// stored names and other identity-sensitive callers retain their old rules.
fn search_extension(c: char) -> Option<char> {
    Some(match c {
        'ă' | 'Ă' => 'a',
        'ď' | 'Ď' | 'đ' | 'Đ' => 'd',
        'ľ' | 'Ľ' | 'ĺ' | 'Ĺ' => 'l',
        'ő' | 'Ő' => 'o',
        'ř' | 'Ř' | 'ŕ' | 'Ŕ' => 'r',
        'ș' | 'Ș' | 'ş' | 'Ş' => 's',
        'ť' | 'Ť' | 'ț' | 'Ț' | 'ţ' | 'Ţ' => 't',
        'ű' | 'Ű' => 'u',
        _ => return None,
    })
}
fn display_fold(c: char) -> char {
    search_extension(c).unwrap_or_else(|| fold(c))
}
/// Higher is better; `None` when `query` does not match. Every query word must match somewhere.
/// Preserve every existing score. Only if the old spelling cannot match,
/// try the extra locale letters; give a directly matching spelling priority
/// (also over the ordinary running-app bonus in Start).
pub fn score(query: &str, name: &str) -> Option<i32> {
    score_with(query, name, fold).or_else(|| {
        if !query.chars().chain(name.chars()).any(|c| search_extension(c).is_some()) {
            return None;
        }
        score_with(query, name, display_fold).map(|s| s - 32)
    })
}
fn score_with(query: &str, name: &str, fold: fn(char) -> char) -> Option<i32> {
    let name: Vec<char> = name.chars().collect();
    let low: Vec<char> = name.iter().map(|&c| fold(c)).collect();
    let start = |i: usize| i == 0 || !low[i - 1].is_alphanumeric() || (name[i].is_uppercase() && name[i - 1].is_lowercase()) || (low[i].is_ascii_digit() && !low[i - 1].is_ascii_digit());
    let mut total = 0;
    let mut any = false;
    for word in query.split_whitespace() {
        any = true;
        let q: Vec<char> = word.chars().map(fold).collect();
        total += word_score(&q, &low, &start)?;
    }
    any.then_some(total - (low.len() as i32) / 4)
}

fn word_score(q: &[char], low: &[char], start: &dyn Fn(usize) -> bool) -> Option<i32> {
    let n = q.len();
    if n > low.len() {
        return None;
    }
    let mut best: Option<i32> = None;
    for i in 0..=low.len() - n {
        if low[i..i + n] == *q {
            let s = if i == 0 && n == low.len() {
                1000
            } else if i == 0 {
                800
            } else if start(i) {
                600
            } else {
                300 - i.min(40) as i32
            };
            best = best.max(Some(s + n as i32 * 4));
        }
    }
    if best.is_some() {
        return best;
    }
    // Initials: "vsc" finds Visual Studio Code.
    let initials: Vec<char> = (0..low.len()).filter(|&i| low[i].is_alphanumeric() && start(i)).map(|i| low[i]).collect();
    if n >= 2 && initials.starts_with(q) {
        return Some(500 + n as i32 * 4);
    }
    // Letters in order, starting at a word, without big holes.
    if n < 3 {
        return None;
    }
    (0..low.len())
        .filter(|&i| low[i] == q[0] && start(i))
        .filter_map(|s| {
            let (mut at, mut gaps) = (s, 0i32);
            for &c in &q[1..] {
                let next = low[at + 1..].iter().position(|&x| x == c)?;
                gaps += next as i32;
                at += next + 1;
            }
            (gaps <= n as i32).then_some(200 - gaps * 15)
        })
        .max()
}

/// `yt lofi` and friends. Returns the label and the address.
pub const SHORTCUTS: &[(&str, &str, &str)] = &[
    ("sp", "Spotify", "spotify:search:"),
    ("steam", "Steam", "https://store.steampowered.com/search/?term="),
    ("ytm", "YouTube Music", "https://music.youtube.com/search?q="),
    ("cal", "Google Calendar", "https://calendar.google.com/calendar/u/0/r/search?q="),
    ("mail", "Gmail", "https://mail.google.com/mail/u/0/#search/"),
    ("yt", "YouTube", "https://www.youtube.com/results?search_query="),
    ("gh", "GitHub", "https://github.com/search?q="),
    ("wiki", "Wikipedia", "https://en.wikipedia.org/w/index.php?search="),
    ("maps", "Google Maps", "https://www.google.com/maps/search/?api=1&query="),
    ("so", "Stack Overflow", "https://stackoverflow.com/search?q="),
    ("crates", "crates.io", "https://crates.io/search?q="),
];

pub fn shortcut(query: &str) -> Option<(&'static str, String)> {
    shortcut_enabled(query, &[])
}

pub fn shortcut_enabled(query: &str, disabled: &[String]) -> Option<(&'static str, String)> {
    let (key, rest) = query.trim().split_once(char::is_whitespace)?;
    let rest = rest.trim();
    if rest.is_empty() { return None; }
    let key = if key.eq_ignore_ascii_case("w") { "wiki" } else { key };
    let &(id, name, base) = SHORTCUTS.iter().find(|(id, _, _)| id.eq_ignore_ascii_case(key))?;
    if disabled.iter().any(|d| d == id) { return None; }
    Some((name, format!("{base}{}", encode(rest))))
}

#[test]
fn shortcuts_encode_once_and_respect_disabled_aliases() {
    for &(key,name,base) in SHORTCUTS {
        assert_eq!(shortcut(&format!("{key} A&B/#?")), Some((name,format!("{base}A%26B%2F%23%3F"))));
        assert_eq!(shortcut_enabled(&format!("{key} abc"), &[key.into()]), None);
    }
    assert_eq!(shortcut_enabled("W term", &["wiki".into()]), None);
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// `example.com/x` typed into search is an address, `file.txt` is not.
pub fn as_url(q: &str) -> Option<String> {
    let q = q.trim();
    if q.contains(char::is_whitespace) {
        return None;
    }
    if q.starts_with("https://") || q.starts_with("http://") {
        return (q.len() > 10).then(|| q.to_string());
    }
    let host = q.split('/').next()?;
    let tld = host.rsplit('.').next()?;
    let known = ["com", "org", "net", "io", "dev", "pl", "eu", "de", "uk", "app", "ai", "gg", "tv", "me", "co", "gov", "edu", "xyz", "rs"];
    (host.contains('.') && !host.starts_with('.') && known.contains(&tld)).then(|| format!("https://{q}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn best<'a>(q: &str, names: &[&'a str]) -> Option<&'a str> {
        names.iter().filter_map(|n| score(q, n).map(|s| (s, *n))).max_by_key(|x| x.0).map(|x| x.1)
    }
    #[test]
    fn ranks() {
        let apps = ["Visual Studio Code", "Discord", "Disk Cleanup", "Microsoft Edge", "Settings", "Źródło", "Paint 3D", "Notepad++", "Steam"];
        assert_eq!(best("disc", &apps), Some("Discord"));
        assert_eq!(best("vsc", &apps), Some("Visual Studio Code"));
        assert_eq!(best("code", &apps), Some("Visual Studio Code"));
        assert_eq!(best("zrodlo", &apps), Some("Źródło"));
        assert_eq!(best("edge mic", &apps), Some("Microsoft Edge"));
        assert_eq!(best("dscrd", &apps), Some("Discord"));
        assert_eq!(best("qqq", &apps), None);
        assert_eq!(best("", &apps), None);
        assert!(score("steam", "Steam") > score("steam", "Steam Support Center"));
    }
    #[test]
    fn extra_accent_matches_are_display_fallbacks_only() {
        for (typed, name) in [
            ("priklad", "Příklad"), ("tazky", "Ťažký"), ("dabel", "Ďábel"),
            ("lubica", "Ľubica"), ("laska", "Ĺáska"), ("martin", "Maŕtin"),
            ("erzsebet furdo", "Erzsébet Fürdő"), ("tuz", "Tűz"),
            ("stiri tari", "Știri Țări"), ("scoala", "Şcoală"), ("tara", "Ţară"),
            ("dorde", "Đorđe"), ("da bang", "Đà Băng"),
        ] {
            assert_eq!(score_with(typed, name, fold), None, "{typed} / {name}");
            let fallback = score(typed, name).unwrap();
            assert_eq!(fallback, score_with(typed, name, display_fold).unwrap() - 32);
            assert!(score(typed, typed).unwrap() > fallback, "{typed}");
            assert_eq!(score(name, name), score_with(name, name, fold));
        }
        assert!(score("Příklad", "Příklad") > score("Příklad", "Priklad"));
        assert!(score("Priklad", "Priklad").unwrap() > score("Priklad", "Příklad").unwrap() + 25);
        assert_eq!(score("Příklad xyz", "Priklad"), None);
        // Existing Polish, Russian, ASCII and other ranking scores unchanged,
        // including the historical global fold used for removal identities.
        for (q,n) in [
            ("zrodlo", "Źródło"), ("елка", "Ёлка"), ("vsc", "Visual Studio Code"),
            ("dscrd", "Discord"), ("steam", "Steam Support Center"), ("設定", "設定"),
            ("q", "Ťažký"), ("", "Tűz"), ("x", "Priklad"),
        ] { assert_eq!(score(q,n), score_with(q,n,fold)); }
        for c in ['ă','ď','đ','ľ','ĺ','ő','ř','ŕ','ș','ş','ť','ț','ţ','ű'] {
            assert_eq!(fold(c), c);
        }
        assert_eq!(fold('Ё'), 'е');
        assert_eq!(fold('Ź'), 'z');
    }
    #[test]
    fn urls_and_shortcuts() {
        assert_eq!(as_url("github.com/x").as_deref(), Some("https://github.com/x"));
        assert_eq!(as_url("notes.txt"), None);
        assert_eq!(as_url("hello world.com"), None);
        assert_eq!(shortcut("yt lo fi").unwrap().1, "https://www.youtube.com/results?search_query=lo%20fi");
        assert_eq!(encode("zażółć"), "za%C5%BC%C3%B3%C5%82%C4%87");
    }
}
