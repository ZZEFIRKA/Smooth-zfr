//! Ordering of the mixer rows after Core Audio sessions have been grouped by executable.

pub(super) fn own_path<'a>(pid: u32, rows: impl IntoIterator<Item = (u32, &'a str)>) -> Option<&'a str> {
    let mut matched = None;
    for (owner, exe) in rows {
        if owner == 0 || owner != pid || exe.is_empty() { continue; }
        if matched.is_some_and(|old: &str| !old.eq_ignore_ascii_case(exe)) { return None; }
        matched = Some(exe);
    }
    matched
}

pub(super) fn key(exe: &str, playing: bool, own: Option<&str>) -> (bool, bool, bool, String) {
    (own.is_some_and(|path| !exe.is_empty() && path.eq_ignore_ascii_case(exe)),
     exe.is_empty(), !playing, exe.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_current_process_session_moves_after_all_other_rows() {
        let own = r"C:\Smooth-zfr\smooth.exe";
        let other = r"C:\Other\smooth.exe";
        let media = r"C:\Spotify\Spotify.exe";
        let rows = [(6, other), (8, own), (8, r"C:\SMOOTH-ZFR\SMOOTH.EXE"), (0, "")];
        let mut view = [(own,true), (other,false), ("",true), (media,true)];
        view.sort_by_cached_key(|(exe,playing)| key(exe,*playing,own_path(8,rows)));
        assert_eq!(view.map(|(exe,_)| exe),[media,other,"",own]);
        assert_eq!(own_path(9,rows),None);
        assert_eq!(own_path(8,[(8,own),(8,other)]),None);
        assert_eq!(own_path(0,rows),None);
    }
}
