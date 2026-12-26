//! Credential policy for exact supported new WLAN profiles. No OS calls and no
//! secret storage: callers keep the existing owned, wiped password/XML buffers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NewSecurity {
    Open,
    Wpa2,
    Wpa3,
}
impl NewSecurity {
    /// WPA3-SAE uses a passphrase only, never a WPA2-style 64-hex PSK.
    /// Microsoft WLAN sharedKey supports 8..63 printable ASCII for SAE/AES.
    pub fn credentials(self, password: &str) -> Option<(&'static str, &'static str)> {
        let auth = match self {
            Self::Open => return None,
            Self::Wpa2 => "WPA2PSK",
            Self::Wpa3 => "WPA3SAE",
        };
        let key = if (8..=63).contains(&password.len()) && password.bytes().all(|c| (0x20..=0x7e).contains(&c)) {
            "passPhrase"
        } else if self == Self::Wpa2 && password.len() == 64 && password.bytes().all(|c| c.is_ascii_hexdigit()) {
            "networkKey"
        } else { return None; };
        Some((auth, key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sae_uses_only_printable_passphrase_never_raw_psk() {
        for p in ["12345678".into(), "a".repeat(63), "fixture &<p".into()] {
            assert_eq!(NewSecurity::Wpa3.credentials(&p), Some(("WPA3SAE", "passPhrase")));
        }
        for p in ["".into(), "1234567".into(), "a".repeat(64), "f".repeat(65), "bad\0text".into(), "bad\ntext".into(), "Пароль123".into()] {
            assert_eq!(NewSecurity::Wpa3.credentials(&p), None);
        }
    }
    #[test]
    fn existing_wpa2_psk_and_open_contract_is_not_broadened() {
        assert_eq!(NewSecurity::Wpa2.credentials("fixture-pass"), Some(("WPA2PSK", "passPhrase")));
        assert_eq!(NewSecurity::Wpa2.credentials(&"A1".repeat(32)), Some(("WPA2PSK", "networkKey")));
        assert_eq!(NewSecurity::Wpa2.credentials(&"Q".repeat(64)), None);
        assert_eq!(NewSecurity::Open.credentials("fixture-pass"), None);
        assert_eq!(NewSecurity::Open.credentials(""), None);
    }
}
