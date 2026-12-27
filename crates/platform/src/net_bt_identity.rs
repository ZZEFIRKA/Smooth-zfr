//! Within one paired snapshot, Windows may identify an HFP profile by its
//! Bluetooth address rather than the container/AEP used by the shell. Never
//! use names, reversed addresses, instance-path substrings or VID/PID here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Address(u64);
impl Address {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        let sep = match bytes.len() {
            12 => None,
            17 if matches!(bytes[2], b':' | b'-') => Some(bytes[2]),
            _ => return None,
        };
        let mut value = 0u64;
        for (i, &b) in bytes.iter().enumerate() {
            if sep.is_some() && i % 3 == 2 {
                if Some(b) != sep { return None; }
            } else {
                value = (value << 4) | u64::from((b as char).to_digit(16)?);
            }
        }
        (value != 0 && value != 0xffffffffffff).then_some(Self(value))
    }
}
// Only use a complete PnP instance id in a canonical AQS string. The
// supported form is enumerator\device\instance, never a partial id.
pub(super) fn profile_instance(text: &str) -> Option<String> {
    let parts: Vec<_> = text.split('\\').collect();
    (text.len() < 200 && parts.len() == 3 && parts.iter().all(|p| !p.is_empty())
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"\\&_-{}.+".contains(&b)))
        .then(|| text.to_ascii_lowercase())
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum AddressClaim { #[default] Missing, Known(Address), Conflict }
impl AddressClaim {
    pub(super) fn observe(&mut self, current: Address) {
        *self = match *self {
            Self::Missing => Self::Known(current),
            Self::Known(old) if old == current => *self,
            _ => Self::Conflict,
        };
    }
}

#[derive(Clone, Debug)]
pub(super) struct Alias {
    pub owner: String,     // existing pin key, never changed by address lookup
    pub endpoint: String,  // exact AEP key
    pub address: Option<Address>,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Match<'a> { Exact(&'a str), Legacy, Deny }
pub(super) fn match_report<'a>(aliases: &'a [Alias], container: Option<&str>, aep: Option<&str>, address: Option<Address>, complete: bool) -> Match<'a> {
    let mut matched: Option<&str> = None;
    for a in aliases {
        let by_container = Some(a.owner.as_str()) == container;
        let by_aep = Some(a.endpoint.as_str()) == aep;
        let by_address = address.is_some() && a.address == address;
        if !by_container && !by_aep && !by_address { continue; }
        // A missing container is not a mismatch. A different physical
        // container, even on an endpoint with the same BT address, is.
        if container.is_some_and(|id| a.owner.starts_with("container:") && a.owner != id) ||
            matched.is_some_and(|old| old != a.owner) {
            return Match::Deny;
        }
        matched = Some(&a.owner);
    }
    if let Some(owner) = matched {
        // If a second available authoritative identifier was supplied, it
        // must agree with a known alias of the selected physical owner.
        if aep.is_some_and(|id| !aliases.iter().any(|a| a.owner == owner && a.endpoint == id)) ||
           address.is_some_and(|addr| aliases.iter().any(|a| a.owner == owner && a.address.is_some()) &&
               !aliases.iter().any(|a| a.owner == owner && a.address == Some(addr))) {
            return Match::Deny;
        }
        let stable = container == Some(owner) || aep.is_some_and(|id| aliases.iter().any(|a| a.owner == owner && a.endpoint == id));
        if !complete && !stable { return Match::Deny; }
        Match::Exact(owner)
    } else if address.is_some() || !complete {
        Match::Deny
    } else {
        Match::Legacy
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn row(owner: &str, endpoint: &str, addr: &str) -> Alias {
        Alias { owner: owner.into(), endpoint: endpoint.into(), address: Address::parse(addr) }
    }
    #[test] fn strict_forward_address() {
        assert_eq!(Address::parse("de:ad:be:ef:01:23"), Address::parse("DEADBEEF0123"));
        for bad in ["00:00:00:00:00:00", "ffffFFFFFFFF", "12:34-56:78:9a:bc","12:34:56:78:9a:bc extra","123","abcdef+12345","xx001122334455"] { assert!(Address::parse(bad).is_none()); }
    }
    #[test] fn profile_queries_require_complete_literal_instance_ids() {
        assert_eq!(profile_instance(r"BTHHFENUM\BthHFPAudio\8&6390A_1").as_deref(),
                   Some(r"bthhfenum\bthhfpaudio\8&6390a_1"));
        for bad in [r"BTHHFENUM\Audio",r"BTHHFENUM\\1",r#"BTHHFENUM\Audio\1" OR "*"#,
            "BTHHFENUM\\Audio\\1\n",r"BTHHFENUM\Audio\1*"] {
            assert!(profile_instance(bad).is_none());
        }
    }
    #[test] fn exact_interface_address_reports_must_agree() {
        let a=Address::parse("123456789abc").unwrap();
        let b=Address::parse("23456789abcd").unwrap();
        let mut claim=AddressClaim::default();
        claim.observe(a); claim.observe(a);
        assert_eq!(claim,AddressClaim::Known(a));
        claim.observe(b); claim.observe(a);
        assert_eq!(claim,AddressClaim::Conflict);
    }
    #[test] fn exact_profile_even_when_aep_does_not_expose_container_or_use_headset_name() {
        let a = [row("aep:one","aep:one","123456789abc")];
        assert_eq!(match_report(&a, Some("container:driver"), None, Address::parse("12:34:56:78:9A:BC"),true), Match::Exact("aep:one"));
        assert_eq!(match_report(&a, Some("container:driver"), None, a[0].address,false),Match::Deny);
    }
    #[test] fn contradictory_or_ambiguous_evidence_is_not_a_name_match() {
        let a = [row("container:one","aep:left","123456789abc"),row("container:two","aep:right","23456789abcd")];
        assert_eq!(match_report(&a,Some("container:one"),Some("aep:right"),None,true),Match::Deny);
        assert_eq!(match_report(&a,Some("container:old"),None,a[0].address,true),Match::Deny);
        assert_eq!(match_report(&a,None,None,Address::parse("876543211234"),true),Match::Deny);
        let b = [a[0].clone(),row("aep:two","aep:two","123456789abc")];
        assert_eq!(match_report(&b,None,None,b[0].address,true),Match::Deny);
    }
    #[test] fn classic_and_le_same_known_container_are_one_owner() {
        let a=[row("container:x","aep:classic","000001234567"),row("container:x","aep:le","0123456789ab")];
        assert_eq!(match_report(&a,Some("container:x"),Some("aep:classic"),a[0].address,false),Match::Exact("container:x"));
        assert_eq!(match_report(&a,None,Some("aep:le"),a[1].address,true),Match::Exact("container:x"));
        assert_eq!(match_report(&a,Some("container:x"),None,Address::parse("123456789abc"),true),Match::Deny);
    }
}
