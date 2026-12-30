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

/// Lower-priority display-only fallback for Start. Keep core score and fold
/// unchanged: they also select local commands, accounts and windows.
pub struct AppFallback {
    plain: String,
    layout: Option<String>,
}

impl AppFallback {
    pub fn new(query: &str) -> Option<Self> {
        if query.len() > 128 || query.chars().count() > 64
            || !query.chars().all(|c| c.is_alphanumeric() || c.is_whitespace()
                || matches!(c, '-' | '_' | '\u{0300}'..='\u{036f}'))
            || as_url(query).is_some() || shortcut(query).is_some()
        {
            return None;
        }
        let plain = app_plain(query);
        if plain.chars().filter(|c| c.is_alphabetic()).count() < 3 { return None; }
        Some(Self { plain, layout: other_layout(query).map(|s| app_plain(&s)) })
    }

    pub fn score(&self, name: &str) -> Option<i32> {
        if name.len() > 512 { return None; }
        let name = app_plain(name);
        let prefix_match = |q: &str| {
            q.split_whitespace().next().is_some() && q.split_whitespace().all(|word| {
                name.split(|c: char| !c.is_alphanumeric()).any(|part| part.starts_with(word))
            })
        };
        if name == self.plain || prefix_match(&self.plain) { return Some(260); }
        if self.layout.as_ref().is_some_and(|s| name == *s || prefix_match(s)) { return Some(220); }
        // A wrong, missing, surplus or transposed letter. Keep numeric tokens
        // exact, and require the first letter to avoid noisy candidates.
        let typo = self.plain.split_whitespace().all(|word| {
            let q: Vec<char> = word.chars().collect();
            name.split(|c: char| !c.is_alphanumeric()).any(|part| {
                if part.starts_with(word) { return true; }
                if !(4..=40).contains(&q.len()) || !q.iter().all(|c| c.is_alphabetic()) { return false; }
                let candidate: Vec<char> = part.chars().take(q.len() + 1).collect();
                candidate.first() == q.first() && [q.len() - 1, q.len(), q.len() + 1]
                    .into_iter().filter_map(|len| candidate.get(..len))
                    .any(|p| close_word(&q, p))
            })
        });
        typo.then_some(120)
    }
}

/// Display-only normalization, not an app/process identity.
fn app_plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{0300}'..='\u{036f}' => {}
            'ß' | 'ẞ' => out.push_str("ss"),
            'æ' | 'Æ' => out.push_str("ae"),
            'œ' | 'Œ' => out.push_str("oe"),
            _ => out.push(display_fold(c)),
        }
    }
    out
}

fn other_layout(query: &str) -> Option<String> {
    const EN: &str = "qwertyuiop[]asdfghjkl;',.zxcvbnm";
    const RU: &str = "йцукенгшщзхъфывапролджэбюячсмить";
    let lower = query.to_lowercase();
    let latin = lower.chars().find(|c| c.is_alphabetic())?.is_ascii();
    let (from, to) = if latin { (EN, RU) } else { (RU, EN) };
    lower.chars().map(|c| {
        if c.is_whitespace() || c.is_ascii_digit() || matches!(c, '-' | '_') { return Some(c); }
        from.chars().zip(to.chars()).find_map(|(a, b)| (a == c).then_some(b))
    }).collect()
}

fn close_word(q: &[char], p: &[char]) -> bool {
    let same = q.iter().zip(p).take_while(|(a, b)| a == b).count();
    let (q, p) = (&q[same..], &p[same..]);
    match q.len().cmp(&p.len()) {
        std::cmp::Ordering::Less => p.get(1..) == Some(q),
        std::cmp::Ordering::Greater => q.get(1..) == Some(p),
        std::cmp::Ordering::Equal => q.is_empty() || q[1..] == p[1..] ||
            (q.len() > 1 && q[0] == p[1] && q[1] == p[0] && q[2..] == p[2..]),
    }
}

/// Exact basename of a previously catalogued application, never a new
/// command or a fuzzy path. The caller must reject duplicate launcher rows.
pub fn program_name(query: &str, target: &str) -> bool {
    if query.len() < 2 || query.len() > 128 || as_url(query).is_some()
        || !query.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return false;
    }
    let Some(file) = target.rsplit(['\\', '/']).next() else { return false };
    let Some((name, ext)) = file.rsplit_once('.') else { return false };
    const STARTERS: &[&str] = &["update", "launcher", "rundll32", "msiexec", "java", "javaw",
        "wscript", "cscript", "conhost", "chrome_proxy", "msedge_proxy"];
    let one_of = |choices: &[&str], item: &str| choices.iter().any(|c| item.eq_ignore_ascii_case(c));
    one_of(&["exe", "msc", "cpl"], ext) && !one_of(STARTERS, name)
        && one_of(&[name, file], query)
}

#[test]
fn start_fallback_does_not_change_old_action_or_identity_scores() {
    for (query, name, want) in [
        ("strasse", "Straße", 260), ("Cafe\u{0301}", "Café", 260),
        ("вшысщкв", "Discord", 220), ("lrj", "дко", 220),
        ("discrod", "Discord", 120), ("disord", "Discord", 120),
        ("disscord", "Discord", 120), ("disxord", "Discord", 120),
        ("visual studoi", "Visual Studio Code", 120),
    ] {
        assert_eq!(AppFallback::new(query).unwrap().score(name), Some(want), "{query}");
    }
    for (query, name) in [("xiscord", "Discord"), ("disxxrd", "Discord"),
        ("dict", "Discord"), ("game 2025", "Game 2026"), ("notepad", "вg")] {
        assert_eq!(AppFallback::new(query).unwrap().score(name), None, "{query}");
    }
    for q in ["", "yt lofi", "discord.com", r"C:\Discord.exe", "disc@rd", "abc/def", "do", "１２３"] {
        assert!(AppFallback::new(q).is_none(), "{q}");
    }
    // No implicit broadening of the old search used by commands/workspaces.
    assert_eq!(score("discrod", "Discord"), None);
    assert_eq!(fold('ß'), 's');
    assert_eq!(score("вшысщкв", "Discord"), None);
    assert!(program_name("regedit", r"C:\Windows\regedit.EXE"));
    assert!(program_name("regedit.exe", r"C:\Windows\regedit.EXE"));
    assert!(!program_name("reged", r"C:\Windows\regedit.EXE"));
    assert!(!program_name("update.exe", r"C:\Apps\Update.exe"));
    assert!(!program_name("anything.com", r"C:\Apps\anything.com"));
    assert!(!program_name("powershell.exe -arg", r"C:\Windows\PowerShell.exe"));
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
