//! The calculator inside search: `2*(3+4)`, `sqrt(2)`, `15% of 80`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecimalStyle { Dot, Comma, Unknown }

/// A conventional grouped integer: 1-3 nonzero-leading digits, then groups
/// of exactly three. A zero-leading "0,100" remains an unambiguous decimal.
fn grouped(s: &str, separator: char) -> Option<String> {
    let mut parts = s.split(separator);
    let first = parts.next()?;
    if first.is_empty() || first.len() > 3 || first.starts_with('0') || !first.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let mut out = first.to_string();
    let mut count = 0;
    for p in parts {
        if p.len() != 3 || !p.bytes().all(|b| b.is_ascii_digit()) { return None; }
        out.push_str(p); count += 1;
    }
    (count > 0).then_some(out)
}

fn number(s: &str, style: DecimalStyle) -> Option<String> {
    // These are explicit numeric punctuation, not locale-dependent aliases
    // for a Latin dot/comma. Do not repair mixed grouping.
    if s.contains(['٫','٬']) {
        if s.contains(['.',',']) { return None; }
        let (whole, fraction) = s.split_once('٫').map_or((s,None), |(a,b)|(a,Some(b)));
        let whole = if whole.contains('٬') { grouped(whole,'٬')? } else {
            if !whole.bytes().all(|b|b.is_ascii_digit()) { return None; }
            whole.to_owned()
        };
        return match fraction {
            Some(f) if !f.is_empty() && f.bytes().all(|b|b.is_ascii_digit()) =>
                Some(format!("{whole}.{f}")),
            Some(_) => None,
            None => Some(whole),
        };
    }
    let (decimal, thousand) = match style { DecimalStyle::Dot => ('.',','), DecimalStyle::Comma => (',','.'), DecimalStyle::Unknown => ('\0','\0') };
    let dots = s.matches('.').count(); let commas = s.matches(',').count();
    if dots == 0 && commas == 0 { return Some(s.into()); }
    if dots > 0 && commas > 0 {
        if style == DecimalStyle::Unknown { return None; }
        let (left,right) = s.split_once(decimal)?;
        if right.is_empty() || !right.bytes().all(|b|b.is_ascii_digit()) { return None; }
        return Some(format!("{}.{}",grouped(left,thousand)?,right));
    }
    let sep = if dots > 0 { '.' } else { ',' };
    let count = dots + commas;
    if sep == decimal { return (count == 1).then(||s.replace(sep,".")); }
    if let Some(g) = grouped(s,sep) {
        // A single group could also be a decimal with 3 places. Only a known
        // regional preference chooses the interpretation; no hidden guess.
        if style == DecimalStyle::Unknown { return None; }
        return Some(g);
    }
    // Retain the existing alternate decimal spelling for input such as 1,5
    // and 0.1. Multiple malformed separators are not a number.
    (count == 1).then(||s.replace(sep,"."))
}

/// A space-separated number represents a conventional thousands group, never
/// two adjacent arbitrary numbers or a decimal split by a space. The final
/// group may carry a decimal fraction; punctuation cannot mix grouping styles.
fn spaced_number(parts: &[String], style: DecimalStyle) -> Option<String> {
    if parts.len() == 1 { return number(&parts[0], style); }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let first = &parts[0];
    if first.len() > 3 || first.starts_with('0') || !digits(first) { return None; }
    let mut out = first.clone();
    for (i, part) in parts.iter().enumerate().skip(1) {
        let (whole, fraction) = match part.find(['.', ',', '٫']) {
            Some(n) if i + 1 == parts.len() => {
                let separator=part[n..].chars().next()?;
                (&part[..n], Some((separator, &part[n+separator.len_utf8()..])))
            },
            Some(_) => return None,
            None => (part.as_str(), None),
        };
        if whole.len() != 3 || !digits(whole) { return None; }
        out.push_str(whole);
        if let Some((separator, fraction)) = fraction {
            if !digits(fraction) { return None; }
            // With a known regional preference an alternate three-place
            // separator could be an attempted mixed grouping. Do not guess.
            if fraction.len() == 3 && matches!((style, separator),
                (DecimalStyle::Dot, ',') | (DecimalStyle::Comma, '.')) { return None; }
            out.push('.'); out.push_str(fraction);
        }
    }
    Some(out)
}

fn normalize(src: &str, style: DecimalStyle) -> Option<String> {
    let digit = crate::quickadd::digit;
    let numeric = |c: char| digit(c).is_some() || matches!(c, '.' | ',' | '٫' | '٬');
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if !numeric(chars[i]) { out.push(chars[i]); i += 1; continue; }
        let mut parts: Vec<String> = Vec::new();
        let mut set = None;
        loop {
            let mut part = String::new();
            while i < chars.len() && numeric(chars[i]) {
                let c = chars[i];
                if let Some((ascii, next)) = digit(c) {
                    if set.is_some_and(|old| old != next) { return None; }
                    set = Some(next);
                    part.push(ascii);
                } else {
                    part.push(c);
                }
                i += 1;
            }
            parts.push(part);
            let gap = i;
            while i < chars.len() && chars[i].is_whitespace() { i += 1; }
            if gap == i || i == chars.len() || !numeric(chars[i]) { i = gap; break; }
            // Only spaces used as digit group separators, including common
            // non-breaking spaces. Newlines/tabs never glue digits together.
            if !chars[gap..i].iter().all(|c| matches!(c, ' ' | '\u{00a0}' | '\u{202f}' | '\u{2009}')) { return None; }
        }
        // An exponent has an ungrouped mantissa: a result such as 1.234e-7
        // must remain reusable in either decimal locale, not become 1234e-7.
        if chars.get(i) == Some(&'e') {
            let [mantissa] = parts.as_slice() else { return None };
            if mantissa.contains('٬') || mantissa.matches(['.', ',', '٫']).count() > 1 { return None; }
            out.push_str(&mantissa.replace([',','٫'], "."));
        } else {
            out.push_str(&spaced_number(&parts, style)?);
        }
    }
    Some(out)
}

pub fn eval(src: &str) -> Option<f64> { eval_locale(src, DecimalStyle::Unknown) }
pub fn eval_locale(src: &str, style: DecimalStyle) -> Option<f64> {
    let src = crate::quickadd::wide(src).to_ascii_lowercase();
    let s = normalize(src.trim().trim_end_matches('='), style)?.replace('×', "*").replace('÷', "/").replace(" of ", "*").replace(" z ", "*");
    if !s.chars().any(|c| c.is_ascii_digit() || c == 'e') && !s.contains("pi") {
        return None;
    }
    // A bare number is not a calculation.
    let whole: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let iso_date = whole.len() == 10 && whole.as_bytes().iter().enumerate()
        .all(|(i, b)| if matches!(i, 4 | 7) { *b == b'-' } else { b.is_ascii_digit() })
        && crate::date::Date::parse(&whole).is_some();
    if whole == "e" || whole.parse::<f64>().is_ok() || iso_date { return None; }
    let mut p = P { c: whole.chars().collect(), i: 0, depth: 0 };
    let v = p.sum()?;
    (p.i == p.c.len() && v.is_finite()).then_some(v)
}

pub fn show(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    if v.is_finite() && v != 0.0 && v.abs() < 1e-6 {
        let s = format!("{v:.6e}");
        let (mantissa, exponent) = s.split_once('e').unwrap_or((&s, "0"));
        return format!("{}e{exponent}", mantissa.trim_end_matches('0').trim_end_matches('.'));
    }
    let digits = (14 - v.abs().log10().floor() as i32).clamp(1, 10) as usize;
    let s = format!("{v:.digits$}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Bounded exact decimal addition for plain literals. Once a term involves
/// multiplication, a function, an exponent or a percentage, use the normal
/// floating-point path. Never heuristically erase a small result based on
/// the magnitude of another term.
#[derive(Clone, Copy)]
struct Decimal(i128, u32);
impl Decimal {
    fn read(chars: &[char]) -> Option<Self> {
        if chars.len() > 25 { return None; }
        let (sign, digits) = match chars {
            ['-', digits @ ..] => (-1, digits),
            ['+', digits @ ..] => (1, digits),
            _ => (1, chars),
        };
        let (mut value, mut places, mut after_point, mut seen_digit) = (0_i128, 0, false, false);
        for &c in digits {
            if c == '.' && !after_point { after_point = true; continue; }
            let n = c.to_digit(10)?;
            seen_digit = true;
            value = value * 10 + i128::from(n);
            places += u32::from(after_point);
        }
        seen_digit.then_some(Self(sign * value, places))
    }
    fn combine(self, other: Self, sign: i128) -> Option<Self> {
        let scale = self.1.max(other.1);
        let a = self.0.checked_mul(10_i128.pow(scale - self.1))?;
        let b = other.0.checked_mul(10_i128.pow(scale - other.1))?.checked_mul(sign)?;
        Some(Self(a.checked_add(b)?, scale))
    }
    fn value(self) -> f64 { self.0 as f64 / 10_f64.powi(self.1 as i32) }
}

struct P {
    c: Vec<char>,
    i: usize,
    depth: u32,
}

impl P {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn eat(&mut self, c: char) -> bool {
        let ok = self.peek() == Some(c);
        self.i += ok as usize;
        ok
    }
    fn sum(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let from = self.i;
        let mut v = self.product()?;
        let mut decimal = Decimal::read(&self.c[from..self.i]);
        loop {
            let sign = if self.eat('+') { 1 } else if self.eat('-') { -1 }
                else { self.depth -= 1; return Some(v); };
            let from = self.i;
            let by = self.product()?;
            decimal = decimal.and_then(|a| a.combine(Decimal::read(&self.c[from..self.i])?, sign));
            v = decimal.map_or(v + sign as f64 * by, Decimal::value);
            if !v.is_finite() { return None; }
        }
    }
    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            if self.eat('*') {
                v *= self.unary()?
            } else if self.eat('/') {
                v /= self.unary()?
            } else if self.peek() == Some('(') {
                v *= self.unary()?
            } else {
                return Some(v);
            }
            if !v.is_finite() { return None; }
        }
    }
    fn unary(&mut self) -> Option<f64> {
        let mut neg = false;
        while let Some(c @ ('-' | '+')) = self.peek() {
            neg ^= c == '-';
            self.i += 1;
        }
        let v = self.power()?;
        Some(if neg { -v } else { v })
    }
    fn power(&mut self) -> Option<f64> {
        let mut b = self.atom().filter(|v| v.is_finite())?;
        while self.eat('%') {
            b /= 100.0;
        }
        if self.eat('^') {
            self.depth += 1;
            if self.depth > 64 {
                return None;
            }
            b = b.powf(self.unary()?);
            self.depth -= 1;
        }
        b.is_finite().then_some(b)
    }
    fn atom(&mut self) -> Option<f64> {
        if self.eat('(') {
            let v = self.sum()?;
            return self.eat(')').then_some(v);
        }
        let s = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
            self.i += 1;
        }
        if self.i > s {
            if self.eat('e') {
                self.i += matches!(self.peek(), Some('+' | '-')) as usize;
                while self.peek().is_some_and(|c| c.is_ascii_digit()) { self.i += 1; }
            }
            return self.c[s..self.i].iter().collect::<String>().parse().ok();
        }
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        let name: String = self.c[s..self.i].iter().collect();
        match name.as_str() {
            "pi" => return Some(std::f64::consts::PI),
            "e" => return Some(std::f64::consts::E),
            _ => {}
        }
        if !self.eat('(') {
            return None;
        }
        let v = self.sum()?;
        if !self.eat(')') {
            return None;
        }
        // Preserve zero at representable right angles without rounding
        // every small trigonometric answer to zero.
        let step = (v / std::f64::consts::FRAC_PI_2).round();
        let quadrant = (step.abs() <= 128.0 && v == step * std::f64::consts::FRAC_PI_2)
            .then(|| (step as i32).rem_euclid(4));
        Some(match name.as_str() {
            "sqrt" => v.sqrt(),
            "sin" if matches!(quadrant, Some(0 | 2)) => 0.0,
            "sin" => v.sin(),
            "cos" if matches!(quadrant, Some(1 | 3)) => 0.0,
            "cos" => v.cos(),
            "tan" if matches!(quadrant, Some(0 | 2)) => 0.0,
            "tan" => v.tan(),
            "ln" => v.ln(),
            "log" => v.log10(),
            "abs" => v.abs(),
            "round" => v.round(),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn many_digit_separators_follow_explicit_regional_format_not_a_guess() {
        let check = |text,style,want| assert_eq!(eval_locale(text,style).map(show).as_deref(),want,"{text} {style:?}");
        for (text,want) in [("5,000+500",Some("5500")),("1,000,000+1",Some("1000001")),("1,234.50*2",Some("2469")),("1,5 * 2",Some("3")),("0,100+1",Some("1.1")),("1,23,456+1",None)] { check(text,DecimalStyle::Dot,want); }
        for (text,want) in [("5,000+500",Some("505")),("1.000+2",Some("1002")),("1.234,50*2",Some("2469")),("0.1+0.2",Some("0.3")),("1,000,000+1",None)] { check(text,DecimalStyle::Comma,want); }
        check("1,500*2",DecimalStyle::Unknown,None);
        check("1.500*2",DecimalStyle::Unknown,None);
        check("1,5*2",DecimalStyle::Unknown,Some("3"));
    }
    #[test]
    fn regional_number_marks_have_explicit_unambiguous_roles() {
        for style in [DecimalStyle::Dot,DecimalStyle::Comma,DecimalStyle::Unknown] {
            for (expr,value) in [("٢٫٥٠٠*٢",5.),("١٬٢٣٤٫٥+١",1235.5),
                ("۱۲٬۳۴۵+۶",12351.),("2+٣",5.),("١ ٢٣٤٫٥+١",1235.5)] {
                assert_eq!(eval_locale(expr,style),Some(value),"{expr} {style:?}");
            }
            for bad in ["١٬٢+٣","١٢٣٤٬٥٦٧+١","١٬٢٣٤.٥+١","١٫٢٫٣+٤",
                "١2+٣","٣.۵+١","١ 234٫٥+١","١٬٠٠٠e2+1"] {
                assert_eq!(eval_locale(bad,style),None,"{bad} {style:?}");
            }
        }
    }
    #[test]
    fn spaces_only_join_complete_thousands_groups() {
        for (text, style, value) in [
            ("10 000 * 2", DecimalStyle::Dot, "20000"),
            ("1 000 000.5+1", DecimalStyle::Dot, "1000001.5"),
            ("1\u{00a0}234,50*2", DecimalStyle::Comma, "2469"),
            ("1\u{202f}234,50*2", DecimalStyle::Unknown, "2469"),
            (" 2 * ( 3 + 4 ) ", DecimalStyle::Unknown, "14"),
        ] { assert_eq!(eval_locale(text, style).map(show).as_deref(), Some(value), "{text}"); }
        for text in ["7 11", "2026 12", "10 000", " 42 ", "2 3*4", "4*2 3", "1.5 000+1",
            "1000 000+1", "1 00+1", "0 123+1", "1 234.5 000+1", "1,234 000+1", "1 234,567+1",
            "1\t000+1", "1\n000+1"] {
            assert_eq!(eval_locale(text, DecimalStyle::Dot), None, "{text}");
        }
    }
    #[test]
    fn upstream_functions_and_exponents_keep_local_number_grammar() {
        for style in [DecimalStyle::Dot, DecimalStyle::Comma, DecimalStyle::Unknown] {
            for (expr, value) in [("Ln(E)", "1"), ("ＳＱＲＴ(１６)", "4"), ("۱۲+۳", "15"),
                ("٢٫٥*٢", "5"), ("15% OF 80", "12"), ("1/8000000", "1.25e-7"),
                ("1.234e-7/1e-7", "1.234"), ("45000.55*12", "540006.6"),
                ("100+10%", "100.1"), ("1-0.9-0.1", "0"), ("5-5+1/10^15", "1e-15"),
                ("10000000000000000-9999999999999998", "2"), ("1-0.9999999999999999", "1e-16"),
                ("sin(1e-16)", "1e-16"), ("-sin(pi)", "0"), ("cos(pi/2)", "0")] {
                assert_eq!(eval_locale(expr, style).map(show).as_deref(), Some(value), "{expr} {style:?}");
            }
            for bad in ["e", "2027-02-01", "1e-7", "1e+", "1/(1/0)", "sqrt(-1)^0",
                "1/(10^400)", "1/(10^200*10^200)", "1e309*0", "1,234.50e-7*2", "1 234e-7*2"] {
                assert_eq!(eval_locale(bad, style), None, "{bad} {style:?}");
            }
            let displayed = show(eval_locale("1/8000000", style).unwrap());
            assert_eq!(eval_locale(&format!("{displayed}*2"), style), Some(2.5e-7));
        }
    }
    #[test]
    fn works() {
        let ok = |s: &str, v: &str| assert_eq!(eval(s).map(show).as_deref(), Some(v), "{s}");
        ok("2*(3+4)", "14");
        ok("2×3", "6");
        ok("8÷2", "4");
        ok("2+3*4-1", "13");
        ok("-2^2", "-4");
        ok("15% of 80", "12");
        ok("1,5 * 2", "3");
        ok("0.1+0.2", "0.3");
        ok("1-0.9-0.1", "0");
        ok("-sin(pi)", "0");
        ok("sqrt(2)*10", "14.1421356237");
        ok("2(3)", "6");
        for bad in ["42", "disc", "3+", "1/0", "c++", "2026-", "x64"] {
            assert_eq!(eval(bad), None, "{bad}");
        }
        assert_eq!(eval(&"(".repeat(100_000)), None);
        assert_eq!(eval(&"2^".repeat(100_000)), None);
        ok("2^3^2", "512");
    }
}
