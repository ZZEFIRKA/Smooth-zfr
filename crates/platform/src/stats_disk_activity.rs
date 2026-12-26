//! Identity and sample policy for the opt-in logical-volume activity meter.
//! No Windows calls or filesystem access; tested independently of PDH.
use std::time::{Duration, Instant};

// Memory-only; deliberately no Debug implementation for a machine identifier.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct VolumeId([u8; 36]);
pub(super) type Mount = (char, VolumeId);

pub(super) fn volume_id(wide: &[u16]) -> Option<VolumeId> {
    // GetVolumeNameForVolumeMountPointW returns a null-terminated
    // \\?\Volume{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}\ path.
    let n = wide.iter().position(|&w| w == 0)?;
    if n != 49 { return None; }
    let mut name = [0u8; 49];
    for (out, &w) in name.iter_mut().zip(&wide[..n]) {
        *out = u8::try_from(w).ok()?.to_ascii_lowercase();
    }
    if &name[..11] != br"\\?\volume{" || &name[47..] != br"}\" { return None; }
    let guid: [u8; 36] = name[11..47].try_into().ok()?;
    if !guid.iter().enumerate().all(|(i, b)| {
        if matches!(i, 8 | 13 | 18 | 23) { *b == b'-' } else { b.is_ascii_hexdigit() }
    }) || guid.iter().all(|b| matches!(b, b'0' | b'-')) { return None; }
    Some(VolumeId(guid))
}

/// Refuse duplicated letters and aliased volume mounts rather than guessing
/// which indexed provider instance represents either one.
pub(super) fn unique_mounts(input: Vec<Mount>) -> Vec<Mount> {
    input.iter().copied().filter(|(letter, id)| letter.is_ascii_uppercase()
        && input.iter().filter(|(l, v)| l == letter || v == id).count() == 1).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QueryPlan { Close, Open, Continue }
pub(super) fn query_plan(bound: Option<&[Mount]>, wanted: &[Mount]) -> QueryPlan {
    if wanted.is_empty() { QueryPlan::Close }
    else if bound == Some(wanted) { QueryPlan::Continue }
    else { QueryPlan::Open }
}

#[derive(Clone, Copy)]
pub(super) struct Reading {
    pub at: Instant,
    pub stamp: u64,
    pub first: i64,
    pub second: i64,
}
impl Reading {
    pub fn valid(self) -> bool { self.stamp != 0 && self.first >= 0 && self.second >= 0 }
    pub fn follows(self, old: Self) -> bool {
        self.valid() && old.valid() && self.stamp > old.stamp && self.first >= old.first && self.second > old.second
            && self.at.checked_duration_since(old.at).is_some_and(|dt|
                (Duration::from_millis(100)..=Duration::from_secs(8)).contains(&dt))
    }
}

/// Preserve absence instead of painting an unsupported/invalid counter as 0%.
pub(super) fn active_fraction(idle_percent: f64) -> Option<f32> {
    (0.0..=100.0).contains(&idle_percent).then_some((1.0 - idle_percent / 100.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coded(raw: &str) -> Vec<u16> { raw.encode_utf16().chain([0]).collect() }
    fn identity(last: char) -> VolumeId {
        volume_id(&coded(&format!(r"\\?\Volume{{c4fe346d-151a-4daf-a0ec-43229a267b9{last}}}\"))).unwrap()
    }

    #[test]
    fn volume_names_are_complete_normalized_nonzero_and_never_just_letters() {
        let same = coded(r"\\?\VOLUME{C4FE346D-151A-4DAF-A0EC-43229A267B91}\");
        assert!(volume_id(&same) == Some(identity('1')));
        assert!(volume_id(&same[..same.len() - 1]).is_none());
        for n in [r"C:\", r"\\server\share", r"\\?\Volume{00000000-0000-0000-0000-000000000000}\",
            r"\\?\Volume{c4fe346d-151a-4daf-a0ec-43229a267b9X}\", r"\\?\Volume{c4fe346d-151a-4daf-a0ec-43229a267b91}"] {
            assert!(volume_id(&coded(n)).is_none());
        }
        assert!(identity('1') != identity('2'));
    }

    #[test]
    fn alias_and_remount_do_not_share_samples_and_no_demand_closes() {
        let one = ('C', identity('1'));
        let two = ('D', identity('2'));
        assert!(unique_mounts(vec![one, ('E', one.1), two]) == vec![two]);
        assert!(unique_mounts(vec![one, ('C', two.1)]).is_empty());
        assert_eq!(query_plan(None, &[one]), QueryPlan::Open);
        assert_eq!(query_plan(Some(&[one]), &[one]), QueryPlan::Continue);
        assert_eq!(query_plan(Some(&[one]), &[('C', two.1)]), QueryPlan::Open);
        assert_eq!(query_plan(Some(&[one]), &[]), QueryPlan::Close);
    }

    #[test]
    fn only_a_fresh_forward_pair_is_measurable() {
        let at = Instant::now();
        let old = Reading { at, stamp: 10, first: 20, second: 30 };
        let next = Reading { at: at + Duration::from_secs(1), stamp: 11, first: 20, second: 31 };
        assert!(next.follows(old));
        for invalid in [old, Reading { first: 19, ..next }, Reading { second: 29, ..next },
            Reading { stamp: 9, ..next }, Reading { at: at + Duration::from_secs(20), ..next },
            Reading { at: at + Duration::from_millis(25), ..next }, Reading { first: -1, ..next }] {
            assert!(!invalid.follows(old));
        }
    }

    #[test]
    fn unknown_is_not_idle_and_out_of_range_is_not_clamped() {
        assert_eq!(active_fraction(100.0), Some(0.0));
        assert_eq!(active_fraction(75.0), Some(0.25));
        assert_eq!(active_fraction(0.0), Some(1.0));
        for invalid in [f64::NAN, f64::INFINITY, -1.0, 100.01] { assert_eq!(active_fraction(invalid), None); }
    }
}
