//! English is the source language; the key is the English text itself.
use crate::config::Lang;
use std::collections::HashMap;
use std::sync::OnceLock;
const LANGS: &[(Lang,&str)] = &[
    (Lang::En,"en"),
    (Lang::Cs,"cs"),
    (Lang::De,"de"),
    (Lang::Es,"es"),
    (Lang::Fr,"fr"),
    (Lang::It,"it"),
    (Lang::Hu,"hu"),
    (Lang::Pl,"pl"),
    (Lang::Pt,"pt"),
    (Lang::Vi,"vi"),
    (Lang::Tr,"tr"),
    (Lang::Ru,"ru"),
    (Lang::Ja,"ja"),
    (Lang::ZhCn,"zh-cn"),
    (Lang::ZhTw,"zh-tw"),
    (Lang::Ko,"ko"),
];
pub fn by_code(code:&str)->Lang {
    LANGS.iter().find(|(_,s)|*s==code).map_or(Lang::En,|x|x.0)
}
pub fn set_language(lang:Lang){
    crate::locale::set_language(LANGS.iter().find(|(k,_)|*k==lang).map_or("en",|x|x.1))
}
pub fn language()->Lang { by_code(language_code()) }
pub use crate::locale::{language_code,decimal_comma};

fn table(lang: Lang) -> Option<&'static HashMap<&'static str, &'static str>> {
    static PL: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    static RU: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let (slot, data) = match lang {
        Lang::Pl => (&PL, include_str!("pl.txt")),
        Lang::Ru => (&RU, include_str!("ru.txt")),
        _ => return None,
    };
    Some(slot.get_or_init(|| data.lines().filter_map(|l| l.split_once(" = ")).filter(|(key, value)| !key.is_empty() && !value.is_empty()).collect()))
}

pub fn tr(en: &'static str) -> &'static str {
    table(language()).and_then(|t| t.get(en).copied()).unwrap_or_else(||crate::locale::tr(en))
}
pub fn known(lang: Lang, en: &str) -> bool {
    table(lang).is_some_and(|t| t.contains_key(en))
}

/// `n` of something, with three forms in Polish and Russian.
pub fn plural(n: u64, one: &str, many: &str, pl: [&str; 3], ru: [&str; 3]) -> String {
    let word = match language() {
        Lang::Pl => match (n, n % 10, n % 100) {
            (1, ..) => pl[0],
            (_, 2..=4, t) if !(12..=14).contains(&t) => pl[1],
            _ => pl[2],
        },
        Lang::Ru => match (n % 10, n % 100) {
            (1, t) if t != 11 => ru[0],
            (2..=4, t) if !(12..=14).contains(&t) => ru[1],
            _ => ru[2],
        },
        _ => return crate::locale::plural(n,one,many),
    };
    format!("{n} {word}")
}

const MONTHS_PL: [&str; 12] = ["stycznia", "lutego", "marca", "kwietnia", "maja", "czerwca", "lipca", "sierpnia", "września", "października", "listopada", "grudnia"];
const MONTHS_PL_NOM: [&str; 12] = ["Styczeń", "Luty", "Marzec", "Kwiecień", "Maj", "Czerwiec", "Lipiec", "Sierpień", "Wrzesień", "Październik", "Listopad", "Grudzień"];
const MONTHS_RU: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
const MONTHS_RU_NOM: [&str; 12] = ["Январь", "Февраль", "Март", "Апрель", "Май", "Июнь", "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь"];
const DAYS_PL: [&str; 7] = ["poniedziałek", "wtorek", "środa", "czwartek", "piątek", "sobota", "niedziela"];
const SHORT_PL: [&str; 7] = ["pon.", "wt.", "śr.", "czw.", "pt.", "sob.", "niedz."];
const DAYS_RU: [&str; 7] = ["понедельник", "вторник", "среда", "четверг", "пятница", "суббота", "воскресенье"];
const SHORT_RU: [&str; 7] = ["пн", "вт", "ср", "чт", "пт", "сб", "вс"];

pub fn weekday(w: usize) -> &'static str {
    match language() { Lang::Pl => DAYS_PL[w % 7], Lang::Ru => DAYS_RU[w % 7], _ => crate::locale::weekday(w%7) }
}
pub fn weekday_short(w: usize) -> &'static str {
    match language() { Lang::Pl => SHORT_PL[w % 7], Lang::Ru => SHORT_RU[w % 7], _ => crate::locale::weekday_short(w%7) }
}
pub fn month(m: u8) -> &'static str {
    let i = (m.max(1) as usize - 1) % 12;
    match language() { Lang::Pl => MONTHS_PL_NOM[i], Lang::Ru => MONTHS_RU_NOM[i], _ => crate::locale::month(i as u8+1) }
}
/// Polish and Russian weekday names are normally lowercase, except at the beginning of a line.
pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}
/// `Thursday, December 24` / `czwartek, 24 grudnia` / `четверг, 24 декабря`.
pub fn long_date(d: crate::date::Date) -> String {
    let i = (d.m.max(1) as usize - 1) % 12;
    match language() {
        Lang::Pl => format!("{}, {} {}", weekday(d.weekday()), d.d, MONTHS_PL[i]),
        Lang::Ru => format!("{}, {} {}", weekday(d.weekday()), d.d, MONTHS_RU[i]),
        _ => crate::locale::long_date(d),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn russian_covers_the_existing_polish_dictionary() {
        let old = table(Lang::Pl).unwrap();
        assert!(old.len() >= 500);
        let missing: Vec<_> = old.keys().filter(|key| !known(Lang::Ru,key)).collect();
        assert!(missing.is_empty(), "Russian missing previously translated keys: {missing:?}");
    }
    #[test]
    fn plurals_and_dates() {
        let p = ["plik", "pliki", "plików"];
        let r = ["файл", "файла", "файлов"];
        let f = |n| plural(n, "file", "files", p, r);
        let day = crate::date::Date::new(2026, 12, 24);
        assert_eq!((f(1), f(2)), ("1 file".into(), "2 files".into()));
        set_language(Lang::Pl);
        assert_eq!(language_code(), "pl");
        assert!(decimal_comma());
        assert!(known(Lang::Pl, "Home"));
        assert_ne!(tr("Home"), "Home");
        assert_eq!((0..7).map(|d| capital(weekday(d))).collect::<String>(), "PoniedziałekWtorekŚrodaCzwartekPiątekSobotaNiedziela");
        assert_eq!([f(1), f(3), f(5), f(12), f(22)], ["1 plik", "3 pliki", "5 plików", "12 plików", "22 pliki"].map(String::from));
        assert_eq!(long_date(day), "czwartek, 24 grudnia");
        set_language(Lang::Ru);
        assert_eq!(language_code(), "ru");
        assert!(decimal_comma());
        assert!(known(Lang::Ru, "Home"));
        assert_eq!([0, 1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 101, 111].map(f),
            ["0 файлов", "1 файл", "2 файла", "4 файла", "5 файлов", "11 файлов", "12 файлов", "14 файлов", "21 файл", "22 файла", "25 файлов", "101 файл", "111 файлов"].map(String::from));
        assert_eq!(long_date(day), "четверг, 24 декабря");
        assert_eq!(capital(weekday(0)), "Понедельник");
        assert_eq!((0..7).map(weekday_short).collect::<Vec<_>>(), SHORT_RU);
        assert_eq!((1..=12).map(month).collect::<Vec<_>>(), MONTHS_RU_NOM);
        for (m, gen) in MONTHS_RU.iter().enumerate() {
            assert!(long_date(crate::date::Date::new(2026,m as u8+1,1)).ends_with(gen));
        }
        // Missing translations always return the English key, never a panic or another language.
        let missing = "__not_a_real_translation__";
        assert_eq!(tr(missing), missing);
        assert_ne!(tr("Home"), "Home");
        set_language(Lang::En);
        assert_eq!(language_code(), "en");
        assert!(!decimal_comma());
        assert_eq!(tr("Home"),"Home");
        assert_eq!(long_date(day), "Thursday, December 24");
        set_language(Lang::Auto);
        assert_eq!(language(),Lang::En);
    }
}
