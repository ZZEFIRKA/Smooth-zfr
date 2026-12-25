//! Finds one-time codes in notification text. Runs on this PC only.

const HINTS: &[&str] = &[
    "code",
    "otp",
    "one-time",
    "one time",
    "passcode",
    "verification",
    "verify",
    "login",
    "log in",
    "sign in",
    "sign-in",
    "2fa",
    "kod",
    "kodu",
    "kodem",
    "hasło jednorazowe",
    "weryfik",
    "logowani",
    "autoryz",
    "uwierzyteln",
    "código",
    "codigo",
    "codice",
    "bestätigung",
    "bestatigung",
];

fn year_shaped(tok: &str) -> bool {
    tok.len() == 4 && tok.bytes().all(|b|b.is_ascii_digit()) && (tok.starts_with("19") || tok.starts_with("20"))
}

fn phrase_end(text: &str, phrase: &str) -> bool {
    text.strip_suffix(phrase).is_some_and(|rest|rest.chars().last().is_none_or(|c|!c.is_alphanumeric()))
}

/// A year-like number is newly eligible only at a narrow, explicit code label.
/// We never widen general number collection because a message contains "code".
fn explicit_year_code(before: &[char]) -> bool {
    let start = before.len().saturating_sub(96);
    let prefix = before[start..].iter().collect::<String>().to_lowercase();
    let s = prefix.trim_end();
    const LABELS: &[&str] = &["verification code","login code","sign-in code","security code","authentication code","one-time code","one time code","your code","passcode","otp","kod weryfikacyjny","kod jednorazowy","twój kod","код подтверждения","код входа","одноразовый код","ваш код"];
    if let Some(label) = s.strip_suffix(':') {
        let label=label.trim_end();
        if LABELS.iter().any(|p| phrase_end(label,p)) { return true; }
        // Bare code labels are accepted on their own line, not as a substring
        // of product/postal/source code or arbitrary prose.
        return (start == 0 || label.contains('\n')) && ["code","kod","код"].contains(&label.rsplit('\n').next().unwrap_or("").trim());
    }
    [" is"," to"].into_iter().any(|suffix| s.strip_suffix(suffix).is_some_and(|label| LABELS.iter().any(|p|phrase_end(label,p))))
}

fn plausible(tok: &str) -> bool {
    let n = tok.chars().count();
    let digits = tok.chars().filter(|c| c.is_ascii_digit()).count();
    if digits == n {
        return (4..=8).contains(&n) && !year_shaped(tok);
    }
    // Mixed codes: 6-8 characters, upper case only, at least one digit.
    (6..=8).contains(&n) && digits >= 1 && tok.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

pub fn find(text: &str) -> Option<String> {
    let low = text.to_lowercase();
    let hint_at = HINTS.iter().filter_map(|h|low.find(h)).min().map(|at|low[..at].chars().count());
    // Russian labels are supported only for the explicit year-shaped exception,
    // never as a new broad hint for arbitrary digits in other notifications.
    if hint_at.is_none() && !["код подтверждения","код входа","одноразовый код","ваш код","код:"].iter().any(|h|low.contains(h)) { return None; }
    let bytes: Vec<char> = text.chars().collect();
    let mut toks: Vec<(usize, String, bool)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphanumeric() {
            let s = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let money = s > 0 && matches!(bytes[s - 1], '$' | '€' | '£' | '#' | '.' | ',' | ':' | '/' | '+' | '@')
                || i < bytes.len() && matches!(bytes[i], ':' | '/' | '%' | '@')
                || i + 1 < bytes.len() && matches!(bytes[i], '.' | ',') && bytes[i + 1].is_ascii_digit();
            let bad = money && !(s > 0 && bytes[s - 1] == ':' && (s < 2 || !bytes[s - 2].is_ascii_digit()));
            toks.push((s, bytes[s..i].iter().collect(), bad));
        } else {
            i += 1;
        }
    }
    // "482 913" and "482-913" are one code.
    let mut cands: Vec<(usize, String, bool)> = Vec::new();
    if hint_at.is_some() {
        for w in toks.windows(2) {
            let d3 = |t: &str| t.len() == 3 && t.bytes().all(|c| c.is_ascii_digit());
            if d3(&w[0].1) && d3(&w[1].1) && w[1].0 == w[0].0 + 4 && !w[0].2 && !w[1].2 {
                cands.push((w[0].0, format!("{}{}", w[0].1, w[1].1),false));
            }
        }
        cands.extend(toks.iter().filter(|t| !t.2 && plausible(&t.1)).map(|t| (t.0, t.1.clone(),false)));
    }
    cands.extend(toks.iter().filter(|t|!t.2 && year_shaped(&t.1) && explicit_year_code(&bytes[..t.0])).map(|t|(t.0,t.1.clone(),true)));
    cands.into_iter().min_by_key(|(at,c,explicit)|(!*explicit,c.len()!=6,at.abs_diff(hint_at.unwrap_or(0)))).map(|c|c.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds() {
        assert_eq!(find("Your login code is 482913").as_deref(), Some("482913"));
        assert_eq!(find("482 913 to Twój kod weryfikacyjny").as_deref(), Some("482913"));
        assert_eq!(find("Verification code: 7KQ2XM").as_deref(), Some("7KQ2XM"));
        assert_eq!(find("Kod: 0042. Ważny 10 minut").as_deref(), Some("0042"));
        assert_eq!(find("G-123456 is your Google verification code").as_deref(), Some("123456"));
    }
    #[test]
    fn year_shaped_codes_need_explicit_verification_phrasing() {
        for (text,want) in [("Your verification code is 2024","2024"),("OTP: 1999","1999"),("Your code is 2001","2001"),("Kod: 2026","2026"),("Код подтверждения: 2025","2025"),("Your verification code is 2024. Order 654321","2024")] {
            assert_eq!(find(text).as_deref(),Some(want),"{text}");
        }
        for text in ["Your code review is ready, 2026","Product code is 2024","Postal code is 2024","Login event in 2025","Verification code: 2024/12/25"] { assert_eq!(find(text),None,"{text}"); }
    }
    #[test]
    fn ignores() {
        for t in ["Meeting at 14:30 in room 204512", "Your code review is ready, 2026", "Kod rabatowy na zakupy za 199,99 zł", "Login from 192.168.1.10", "Order #123456 login to view"] {
            assert_eq!(find(t), None, "{t}");
        }
    }
}
