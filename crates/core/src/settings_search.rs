//! Text-only matching for Settings. Never changes Start ranking or identity rules.
use crate::{i18n::english_aliases, search::fold};

fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let spelling = match c {
            'ß' | 'ẞ' => "ss",
            'æ' | 'Æ' => "ae",
            'œ' | 'Œ' => "oe",
            '\u{300}'..='\u{36f}' | '\u{640}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{200c}' => "",
            _ => {
                out.push(match c.to_lowercase().next().unwrap_or(c) {
                    'ă' | 'ā' | 'ả' | 'ạ' | 'ằ' | 'ẳ' | 'ẵ' | 'ắ' | 'ặ' | 'ầ' | 'ẩ' | 'ẫ' | 'ấ' | 'ậ' => 'a',
                    'ď' | 'đ' => 'd',
                    'ē' | 'ė' | 'ẻ' | 'ẽ' | 'ẹ' | 'ề' | 'ể' | 'ễ' | 'ế' | 'ệ' => 'e',
                    'ğ' | 'ģ' => 'g',
                    'ı' | 'ī' | 'į' | 'ỉ' | 'ĩ' | 'ị' => 'i',
                    'ķ' => 'k',
                    'ľ' | 'ĺ' | 'ļ' => 'l',
                    'ņ' => 'n',
                    'ő' | 'ỏ' | 'ọ' | 'ồ' | 'ổ' | 'ỗ' | 'ố' | 'ộ' | 'ơ' | 'ờ' | 'ở' | 'ỡ' | 'ớ' | 'ợ' => 'o',
                    'ř' | 'ŕ' => 'r',
                    'ș' | 'ş' => 's',
                    'ť' | 'ț' | 'ţ' => 't',
                    'ű' | 'ū' | 'ų' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ừ' | 'ử' | 'ữ' | 'ứ' | 'ự' => 'u',
                    'ỳ' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
                    'ά' => 'α', 'έ' => 'ε', 'ή' => 'η', 'ί' | 'ϊ' | 'ΐ' => 'ι',
                    'ό' => 'ο', 'ύ' | 'ϋ' | 'ΰ' => 'υ', 'ώ' => 'ω', 'ς' => 'σ',
                    'أ' | 'إ' | 'آ' | 'ٱ' => 'ا', 'ي' | 'ى' | 'ئ' => 'ی',
                    'ك' => 'ک', 'ة' => 'ه', 'ؤ' => 'و',
                    '\u{660}'..='\u{669}' | '\u{6f0}'..='\u{6f9}' => (b'0' + (c as u32 & 15) as u8) as char,
                    lower => fold(lower),
                });
                continue;
            }
        };
        out.push_str(spelling);
    }
    out
}

/// Normalize the query once per settings pass, not once per candidate row.
/// An input made only of ignored marks still means a nonmatching query.
pub fn query(text: &str) -> String {
    let text = text.trim();
    let normalized = plain(text);
    if normalized.trim().is_empty() && !text.is_empty() { text.into() } else { normalized }
}

/// Each word may be in the title, subtitle or section, including matching
/// their English wording when a localized interface is in use.
pub fn matches(query: &str, texts: [&str; 3]) -> bool {
    if query.is_empty() { return true; }
    let shown = texts.map(plain);
    if query.split_whitespace().all(|word| shown.iter().any(|text| text.contains(word))) {
        return true;
    }
    let aliases: Vec<_> = texts.into_iter().flat_map(english_aliases).map(|name| plain(name)).collect();
    query.split_whitespace().all(|word| shown.iter().chain(&aliases).any(|text| text.contains(word)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Lang, i18n::{set_language, tr}};

    #[test]
    fn search_combines_sections_and_accents_without_fuzzy_matches() {
        assert!(matches(&query("  KARTE  groSSe "), ["Karte", "", "Größe"]));
        assert!(matches(&query("CISNIENIE"), ["Ciśnienie", "", "Pogoda"]));
        assert!(matches(&query("cafe"), ["cafe\u{301}", "", ""]));
        assert!(!matches(&query("cafe fail"), ["cafe", "", ""]));
        assert!(!matches(&query("\u{301} \u{301}"), ["café", "", ""]));
    }

    #[test]
    fn original_english_names_find_fork_controls_in_russian_and_polish() {
        for lang in [Lang::Ru, Lang::Pl] {
            set_language(lang);
            for (key, search) in [
                ("Show per-app audio routing", "per-app audio"),
                ("Panel anchors by display", "anchors display"),
                ("Minimize on second click", "second click"),
                ("Share theme and colours", "theme colours"),
                ("Group background panels without dragging", "background dragging"),
            ] {
                let shown = tr(key);
                // Polish 1.8.3 shows this one control in English. Keep the
                // catalog/fallback exact and exercise search in either case.
                if (lang, key) != (Lang::Pl, "Minimize on second click") {
                    assert_ne!(shown, key, "{lang:?}: {key}");
                }
                assert!(matches(&query(search), [shown, "", ""]), "{lang:?}: {key}");
                assert!(matches(&query(shown), [shown, "", ""]), "{lang:?}: {key}");
            }
            assert!(matches(&query("routing"), ["", "", tr("Show per-app audio routing")]));
        }
    }

    #[test]
    fn all_added_ltr_catalogues_find_local_labels_and_original_english_settings_terms(){
        for locale in &crate::i18n::locales()[16..]{
            set_language(locale.lang);
            for key in ["Language","Settings"]{
                let shown=tr(key);
                assert!(matches(&query(shown),[shown,"",""]),"{} {key}",locale.code);
                assert!(matches(&query(key),[shown,"",""]),"{} original {key}",locale.code);
                assert!(!matches(&query("no_such_settings_term_42"),[shown,"",""]));
            }
            // No invented translations for fork-only controls.
            let key="__unknown_fork_only_label__";assert_eq!(tr(key),key);
            assert!(matches(&query(key),[tr(key),"",""]));
        }
        set_language(Lang::En);
    }

    #[test]
    fn reverse_aliases_do_not_override_actual_translation_or_fall_across_languages() {
        set_language(Lang::Ru);
        let value = tr("Show per-app audio routing");
        let aliases = english_aliases(value);
        assert!(aliases.contains(&"Show per-app audio routing"));
        assert!(aliases.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(aliases.iter().all(|key| tr(key) == value));
        set_language(Lang::En);
        assert!(english_aliases(value).is_empty());
    }
}
