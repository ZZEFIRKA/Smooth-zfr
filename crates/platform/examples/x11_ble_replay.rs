//! Offline replay of Attack Shark X11 firmware 1.12 GATT notifications.
//! Usage: x11_ble_replay "55 40 01 63"
//! No Bluetooth session, device scanning, pairing or remote writes. Inputs must
//! be from the FEE4 characteristic of the FEE0 service of the identified mouse.
//! The USB/2.4-GHz input report has an extra report ID and is not accepted here.
//! Evidence: https://github.com/dau-in/pilotfish/blob/main/docs/protocol.md#bluetooth
use std::process::ExitCode;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Power { Battery, External, Charging }

/// Decode one vendor notification, not a generic GATT packet; unknown device
/// numbers, ACKs, DPI changes, length errors and vendor sentinels are not data.
fn decode(frame: &[u8]) -> Option<(u8, Power)> {
    let &[0x55, 0x40, state, level @ 0..=100] = frame else { return None };
    let power = match state { 1 => Power::Battery, 2 => Power::External, 3 => Power::Charging, _ => return None };
    Some((level, power))
}

fn packet(s: &str) -> Option<[u8; 4]> {
    let mut parts = s.split_ascii_whitespace();
    let mut frame = [0; 4];
    for byte in &mut frame {
        let field = parts.next()?;
        if field.len() != 2 || !field.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
        *byte = u8::from_str_radix(field, 16).ok()?;
    }
    parts.next().is_none().then_some(frame)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let parsed = args.next().and_then(|s| packet(&s)).and_then(|b| decode(&b));
    if args.next().is_none() {
        if let Some((level, power)) = parsed {
            println!("{level}% ({power:?}, supplied Bluetooth frame)");
            return ExitCode::SUCCESS;
        }
    }
    eprintln!("Expected one X11 FEE0/FEE4 battery frame, e.g. \"55 40 01 63\".");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn original_ble_capture_and_real_controls() {
        // Pilotfish protocol.test.js: reported firmware 1.12, Bluetooth channel.
        assert_eq!(decode(&[0x55,0x40,1,0x63]), Some((99,Power::Battery)));
        for f in [&[0x55,0x50,0,5][..], &[0x55,0x10,3,0], &[0xa1,1,0x12]] {
            assert_eq!(decode(f),None);
        }
    }
    #[test] fn malformed_and_other_transports_do_not_become_a_level() {
        for f in [&[][..], &[0x55,0x40,1], &[3,0x55,0x40,1,99], &[0x55,0x40,1,99,0],
            &[0xe5,0x40,1,99], &[0x55,0x40,4,50], &[0x55,0x40,1,101], &[0x55,0x40,1,255]] {
            assert_eq!(decode(f),None);
        }
    }
    #[test] fn external_power_never_fabricates_full() {
        assert_eq!(decode(&[0x55,0x40,2,85]),Some((85,Power::External)));
        assert_eq!(decode(&[0x55,0x40,3,25]),Some((25,Power::Charging)));
        assert_eq!(decode(&[0x55,0x40,1,0]),Some((0,Power::Battery)));
        assert_eq!(decode(&[0x55,0x40,1,100]),Some((100,Power::Battery)));
    }
    #[test] fn parse_one_exact_report_only() {
        assert_eq!(packet("55 40 01 63"),Some([0x55,0x40,1,99]));
        for s in ["", "55 40 1 63", "55 40 01 ff 00", "55 40 01", "55 40 +1 00", "55 40 01 xx"] {
            assert_eq!(packet(s), None);
        }
    }
}
