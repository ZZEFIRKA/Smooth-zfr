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

fn normalize(src: &str, style: DecimalStyle) -> Option<String> {
    if !src.contains(['.', ',']) { return Some(src.into()); }
    let mut out = String::new();
    let mut run = String::new();
    for c in src.chars() {
        if c.is_ascii_digit() || matches!(c,'.'|',') { run.push(c); }
        else {
            if !run.is_empty() { out.push_str(&number(&run,style)?); run.clear(); }
            out.push(c);
        }
    }
    if !run.is_empty() { out.push_str(&number(&run,style)?); }
    Some(out)
}

pub fn eval(src: &str) -> Option<f64> { eval_locale(src, DecimalStyle::Unknown) }
pub fn eval_locale(src: &str, style: DecimalStyle) -> Option<f64> {
    let s = normalize(src.trim().trim_end_matches('='), style)?.replace('×', "*").replace('÷', "/").replace(" of ", "*").replace(" z ", "*");
    if !s.chars().any(|c| c.is_ascii_digit()) && !s.contains("pi") {
        return None;
    }
    // A bare number is not a calculation.
    if s.parse::<f64>().is_ok() {
        return None;
    }
    let mut p = P { c: s.chars().filter(|c| !c.is_whitespace()).collect(), i: 0, depth: 0 };
    let v = p.sum()?;
    (p.i == p.c.len() && v.is_finite()).then_some(v)
}

pub fn show(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    let s = format!("{v:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    // What rounds away to nothing has no sign either: `1-0.9-0.1` is a hair below zero.
    if s == "-0" { "0" } else { s }.to_string()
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
        let mut v = self.product()?;
        loop {
            if self.eat('+') {
                v += self.product()?
            } else if self.eat('-') {
                v -= self.product()?
            } else {
                self.depth -= 1;
                return Some(v);
            }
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
        let mut b = self.atom()?;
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
        Some(b)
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
        Some(match name.as_str() {
            "sqrt" => v.sqrt(),
            "sin" => v.sin(),
            "cos" => v.cos(),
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
        ok("sqrt(2)*10", "14.1421356237");
        ok("2(3)", "6");
        for bad in ["42", "disc", "3+", "1/0", "c++", "2026-", "x64"] {
            assert_eq!(eval(bad), None, "{bad}");
        }
        assert_eq!(eval(&"(".repeat(100_000)), None);
        assert_eq!(eval(&"2^".repeat(100_000)), None);
        ok("2^3^2", "512");
        ok("1-0.9-0.1", "0");
        ok("-sin(pi)", "0");
    }
}
