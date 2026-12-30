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
    // Distinct verification phrases, not broad words like Russian "код"
    // or Chinese "码" that also match product, postal and discount codes.
    "код подтверждения", "код входа", "одноразовый код",
    "ověřovací kód", "doğrulama kodu", "doğrulama kodunuz", "mã xác minh", "mã xác thực",
    "验证码", "校验码", "动态码", "确认码", "登录码", "一次性密码",
    "驗證碼", "動態碼", "確認碼", "一次性密碼", "認証コード", "確認コード", "ワンタイムコード", "パスコード",
    "인증번호", "인증 번호", "인증코드", "인증 코드", "확인 코드",
];

fn year_shaped(tok: &str) -> bool {
    tok.len() == 4 && tok.bytes().all(|b|b.is_ascii_digit()) && (tok.starts_with("19") || tok.starts_with("20"))
}

fn phrase_end(text: &str, phrase: &str) -> bool {
    text.strip_suffix(phrase).is_some_and(|rest|rest.chars().last().is_none_or(|c|!c.is_alphanumeric()))
}

/// A year-like number is newly eligible only at a narrow, explicit code label.
/// We never widen general number collection because a message contains "code".
fn explicit_code_label(before: &[char], after: &[char]) -> bool {
    // A year which begins an ISO, dotted or slashed date is never an OTP.
    if matches!(after.first(), Some('-' | '/' | ':' | '：'))
        || matches!(after.first(), Some('.' | ',')) && after.get(1).is_some_and(|c| c.is_ascii_digit()) { return false; }
    let start = before.len().saturating_sub(96);
    let prefix = before[start..].iter().collect::<String>().to_lowercase();
    let s = prefix.trim_end();
    const LABELS: &[&str] = &["verification code","login code","sign-in code","security code","authentication code","one-time code","one time code","your code","passcode","otp","kod weryfikacyjny","kod jednorazowy","twój kod","код подтверждения","код входа","одноразовый код","ваш код",
        "ověřovací kód", "doğrulama kodu", "doğrulama kodunuz", "mã xác minh", "mã xác thực",
        "인증번호", "인증 번호", "인증코드", "인증 코드", "확인 코드"];
    const EAST_ASIAN: &[&str] = &["验证码", "校验码", "动态码", "确认码", "登录码", "一次性密码",
        "驗證碼", "動態碼", "確認碼", "一次性密碼", "認証コード", "確認コード", "ワンタイムコード", "パスコード"];
    let exact = |label: &str| LABELS.iter().any(|p| phrase_end(label,p))
        || EAST_ASIAN.iter().any(|p| label.ends_with(p));
    if let Some(label) = s.strip_suffix([':', '：']) {
        let label=label.trim_end();
        if exact(label) { return true; }
        // Bare code labels are accepted on their own line, not as a substring
        // of product/postal/source code or arbitrary prose.
        return (start == 0 || label.contains('\n')) && ["code","kod","код"].contains(&label.rsplit('\n').next().unwrap_or("").trim());
    }
    [" is"," to"," je", "是", "为", "為", "は"].into_iter().any(|suffix| s.strip_suffix(suffix).is_some_and(|label| exact(label.trim_end())))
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
    let hint = HINTS.iter().filter_map(|h|low.find(h)).min();
    // Lowercasing can expand a single Unicode letter. Count the original
    // characters, which is also the coordinate used for numeric candidates.
    let hint_at = hint.map(|at| {
        let mut bytes=0;
        text.chars().take_while(|c| { bytes += c.to_lowercase().map(char::len_utf8).sum::<usize>(); bytes <= at }).count()
    });
    // A generic Russian label is considered only via the exact label
    // check below, never as a hint for all other digits in the message.
    if hint_at.is_none() && !low.contains("код") { return None; }
    let bytes: Vec<char> = text.chars().collect();
    let mut toks: Vec<(usize, String, bool)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphanumeric() {
            let s = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() { i += 1; }
            let money = s > 0 && matches!(bytes[s - 1], '$' | '€' | '£' | '#' | '.' | ',' | ':' | '/' | '+' | '@')
                || i < bytes.len() && matches!(bytes[i], ':' | '/' | '%' | '@')
                || i + 1 < bytes.len() && matches!(bytes[i], '.' | ',') && bytes[i + 1].is_ascii_digit();
            let bad = money && !(s > 0 && bytes[s - 1] == ':' && (s < 2 || !bytes[s - 2].is_ascii_digit()));
            toks.push((s, bytes[s..i].iter().collect(), bad));
        } else { i += 1; }
    }
    // Dates and phone numbers are often made of three short numeric pieces.
    // Exclude the entire matched run rather than mistaking a four-digit last
    // piece for an OTP or joining two of its three-digit pieces. Bound gaps
    // to ordinary telephone separators; arbitrary text is never skipped.
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b|b.is_ascii_digit());
    for i in 2..toks.len() {
        let w=&toks[i-2..=i];
        let lengths=[w[0].1.len(),w[1].1.len(),w[2].1.len()];
        if !w.iter().all(|t|digits(&t.1)) || lengths.iter().any(|&n|n>4) { continue; }
        let a=&bytes[w[0].0+lengths[0]..w[1].0];
        let b=&bytes[w[1].0+lengths[1]..w[2].0];
        let date = a.len()==1 && a==b && matches!(a[0], '-'|'/'|'.')
            && (lengths[0]==4 && lengths[1]<=2 && lengths[2]<=2
                || lengths[2]==4 && lengths[0]<=2 && lengths[1]<=2);
        let phone_gap = |gap: &[char]| !gap.is_empty() && gap.len()<=4
            && gap.iter().all(|c| c.is_whitespace() || matches!(c,'-'|'.'|'('|')'));
        let phone = lengths.iter().sum::<usize>()>=9 && lengths[0]>=2 && lengths[1]>=2 && lengths[2]>=3
            && phone_gap(a) && phone_gap(b);
        if date || phone { toks[i-2..=i].iter_mut().for_each(|t|t.2=true); }
    }
    // "482 913" and "482-913" are one code, not any arbitrary punctuation.
    let mut cands: Vec<(usize, String, bool)> = Vec::new();
    if hint_at.is_some() {
        for w in toks.windows(2) {
            let d3 = |t: &str| t.len() == 3 && digits(t);
            if d3(&w[0].1) && d3(&w[1].1) && w[1].0 == w[0].0 + 4 && !w[0].2 && !w[1].2
                && (bytes[w[0].0+3].is_whitespace() || bytes[w[0].0+3]=='-') {
                cands.push((w[0].0, format!("{}{}", w[0].1, w[1].1),false));
            }
        }
        cands.extend(toks.iter().filter(|t| !t.2 && plausible(&t.1)).map(|t| (t.0, t.1.clone(),false)));
    }
    cands.extend(toks.iter().filter(|t|!t.2 && (year_shaped(&t.1) || hint_at.is_none() && plausible(&t.1))
        && explicit_code_label(&bytes[..t.0], &bytes[t.0+t.1.len()..])).map(|t|(t.0,t.1.clone(),true)));
    cands.into_iter().min_by_key(|(at,c,explicit)|(!*explicit,c.len()!=6,at.abs_diff(hint_at.unwrap_or(0)))).map(|c|c.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn telephone_numbers_are_no_codes() {
        assert_eq!(find("Your verification code is 48291. Questions? Call 800 555 0199").as_deref(), Some("48291"));
        assert_eq!(find("Twój kod: 7391. Infolinia 801 302 302").as_deref(), Some("7391"));
        assert_eq!(find("Call +1 800-555-0199 if this login was not you"), None);
        // A date after the code does not make it one.
        assert_eq!(find("Login code 482913 24-12-2026 14:30").as_deref(), Some("482913"));
        assert_eq!(find("Login code 482 913, valid until 24.12.2026").as_deref(), Some("482913"));
    }
    #[test]
    fn a_code_may_look_like_a_year() {
        for t in ["Your verification code is 2024", "Kod: 2024. Ważny 10 minut", "Twój kod to 2024", "Code:2024", "验证码：2024", "認証コードは2024です"] {
            assert_eq!(find(t).as_deref(), Some("2024"), "{t}");
        }
        for t in ["Last login: 2024-12-25", "Login code: 2024-12-25", "New login in 2024", "Verify your account by May 2026", "Your code expires: 2026"] {
            assert_eq!(find(t), None, "{t}");
        }
        assert_eq!(find("Your code is 4821, valid until 2026").as_deref(), Some("4821"));
    }
    #[test]
    fn the_nearest_number_counts() {
        for t in [
            "Zgłoszenie żółć, źródło, świąteczną łączność: kod 482913, nr 771204",
            "🔐🔐🔐🔐🔐 code 482913, ticket 771204",
            "İİİİİİİİİİİİ code 482913, ticket 771204",
            "Ticket 771204: your code is 482913",
        ] {
            assert_eq!(find(t).as_deref(), Some("482913"), "{t}");
        }
    }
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
    fn telephone_and_date_fragments_are_not_codes() {
        for (text,want) in [
            ("Your verification code is 48291. Questions? Call 800 555 0199",Some("48291")),
            ("Twój kod: 7391. Infolinia 801 302 302",Some("7391")),
            ("Login code 482913 24-12-2026 14:30",Some("482913")),
            ("Login code 482 913, valid until 24.12.2026",Some("482913")),
            ("Call +1 800-555-0199 if this login was not you",None),
            ("Call +1 (800) 555-0199 if this login was not you",None),
            ("Login code: 2024-12-25",None),
            ("Your code is 2024-12",None),
            ("Your code 482;913",None),
            ("Login code 482-913",Some("482913")),
        ] { assert_eq!(find(text).as_deref(),want,"{text}"); }
    }
    #[test]
    fn localized_security_labels_and_unicode_positions() {
        for text in ["Ваш код подтверждения: 482913", "Ваш код: 482913", "Код: 482913", "Váš ověřovací kód je 482913", "Doğrulama kodunuz: 482913",
            "Mã xác minh của bạn là 482913", "【银行】您的验证码是482913，5分钟内有效，请勿泄露。",
            "驗證碼：482913，請於10分鐘內輸入", "認証コードは482913です。10分以内に入力してください", "[Web발신] 인증번호 482913 를 입력해 주세요",
            "İİİİİİİİİİİİ code 482913, ticket 771204", "🔐🔐🔐🔐🔐 code 482913, ticket 771204"] {
            assert_eq!(find(text).as_deref(),Some("482913"),"{text}");
        }
        for text in ["验证码：2024", "認証コードは2024です", "Код подтверждения: 2024"] { assert_eq!(find(text).as_deref(),Some("2024"),"{text}"); }
        for text in ["Код товара 482913", "Ваш код товара: 482913", "Ваш код скидки: 482913", "Почтовый код 482913", "Артикул 482913", "验证码：2024-12-25"] {
            assert_eq!(find(text),None,"{text}");
        }
    }
    #[test]
    fn ignores() {
        for t in ["Meeting at 14:30 in room 204512", "Your code review is ready, 2026", "Kod rabatowy na zakupy za 199,99 zł", "Login from 192.168.1.10", "Order #123456 login to view"] {
            assert_eq!(find(t), None, "{t}");
        }
    }
}
