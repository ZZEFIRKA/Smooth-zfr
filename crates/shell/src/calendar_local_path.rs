/// DOS drive paths only. No UNC, device aliases, relative components, alternate
/// streams, empty segments or ambiguous normalization. The picker is not a
/// substitute for checking the selected object.
pub(super) fn selected_parts(path: &str) -> Option<(&str, Vec<&str>)> {
    let bytes = path.as_bytes();
    if bytes.len() < 7 || bytes.len() > 4096 || !bytes[0].is_ascii_alphabetic() || bytes[1..3] != *b":\\" { return None; }
    let rest = &path[3..];
    if rest.contains([':', '/', '"', '<', '>', '|', '*', '?']) || rest.chars().any(char::is_control) { return None; }
    let parts: Vec<_> = rest.split('\\').collect();
    if parts.len() > 64 || parts.iter().any(|name| {
        let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
        name.is_empty() || name.ends_with(['.', ' '])
            || matches!(stem.as_str(), "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$")
            || stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).is_some_and(|suffix| {
                matches!(suffix, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
            })
    }) { return None; }
    let (name, ext) = parts.last()?.rsplit_once('.')?;
    (!name.is_empty() && ext.eq_ignore_ascii_case("ics")).then_some((&path[..3], parts))
}

/// The selected DOS spelling must match the canonical held object's path.
pub(super) fn resolved_matches(selected:&str,resolved:&str)->bool{
    resolved.strip_prefix(r"\\?\").is_some_and(|p|p.eq_ignore_ascii_case(selected))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn only_a_plain_absolute_ics_path_is_admissible(){
        for p in [r"C:\Calendar\Новый.ICS",r"D:\2026.ics"]{assert!(selected_parts(p).is_some());}
        for p in [r"\\server\share\file.ics",r"\\?\C:\one.ics",r"C:one.ics",r"C:\one.ics:stream",r"C:\sub\..\one.ics",r"C:\sub.\one.ics",r"C:\NUL.ics",r"C:\COM²\one.ics",r"C:\one.ics.exe",r"C:\\one.ics",r"C:\.ics"]{assert!(selected_parts(p).is_none());}
    }
    #[test]
    fn canonical_handle_path_cannot_be_a_substituted_drive_alias_or_short_name(){
        assert!(resolved_matches(r"C:\Calendar\Today.ics",r"\\?\c:\calendar\today.ics"));
        assert!(resolved_matches(r"C:\",r"\\?\C:\"));
        assert!(!resolved_matches(r"X:\Today.ics",r"\\?\C:\Alias\Today.ics"));
        assert!(!resolved_matches(r"C:\CALEND~1\Today.ics",r"\\?\C:\Calendar\Today.ics"));
        assert!(!resolved_matches(r"C:\Today.ics",r"\\?\UNC\server\share\Today.ics"));
        assert!(!resolved_matches(r"C:\Today.ics",r"\\?\C:\Other.ics"));
    }
}
