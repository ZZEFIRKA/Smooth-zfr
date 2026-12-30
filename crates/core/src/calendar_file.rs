//! Import the contents of an explicitly selected file for the current session.
//! The caller owns the picker and its single local file handle; this module
//! neither resolves file names nor retrieves any URLs.
use crate::{calendar_sync, date::Date, ics::{self, Event}};
use std::io::Read;

const UTF8_BOM: &[u8] = &[0xef, 0xbb, 0xbf];

fn text(buf: Vec<u8>) -> Option<String> {
    let utf16 = if buf.starts_with(&[0xff, 0xfe]) { Some(true) }
        else if buf.starts_with(&[0xfe, 0xff]) { Some(false) } else { None };
    if let Some(little) = utf16 {
        let (pairs, tail) = buf[2..].as_chunks::<2>();
        if !tail.is_empty() { return None; }
        let units = pairs.iter().map(|&pair| {
            if little { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) }
        });
        let mut out = String::new();
        for ch in char::decode_utf16(units) {
            let ch = ch.ok()?;
            if out.len() + ch.len_utf8() > calendar_sync::MAX_BYTES { return None; }
            out.push(ch);
        }
        Some(out)
    } else {
        let offset = if buf.starts_with(UTF8_BOM) { UTF8_BOM.len() } else { 0 };
        let mut out = String::from_utf8(buf).ok()?;
        out.drain(..offset);
        Some(out)
    }
}

/// Read at most the announced length plus one byte; detect partial or modified
/// reads, and check cancellation at bounded read and parse boundaries.
pub fn preview(
    mut file: impl Read,
    length: u64,
    today: Date,
    to_local: &dyn Fn(i64) -> i64,
    current: impl Fn() -> bool,
) -> Option<Vec<Event>> {
    let length: usize = length.try_into().ok()?;
    if length > calendar_sync::MAX_BYTES || !current() { return None; }
    let mut bytes = Vec::with_capacity(length);
    let mut chunk = [0; 8192];
    loop {
        if !current() { return None; }
        let cap = chunk.len().min(length.checked_sub(bytes.len())? + 1);
        let got = file.read(&mut chunk[..cap]).ok()?;
        if got == 0 { break; }
        if got > cap || got + bytes.len() > length { return None; }
        bytes.extend_from_slice(&chunk[..got]);
    }
    if bytes.len() != length || !current() { return None; }
    let text = text(bytes)?;
    if !current() || !calendar_sync::complete(&text) { return None; }
    let mut events = ics::subscription_checked(&text, 0, today.add(-60), today.add(370), to_local)?;
    if !current() { return None; }
    // A session preview does not produce persistent hidden-event IDs,
    // notifications, or clickable links to addresses contained in the file.
    for event in &mut events {
        event.key = None;
        event.link = None;
    }
    Some(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    const ICS: &str = concat!(
        "BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VEVENT\nUID:preview\n",
        "SUMMARY:Тест\nDTSTART:20261225T210000Z\nDTEND:20261225T220000Z\n",
        "URL:https://example.test/never-opened\nRRULE:FREQ=DAILY;COUNT=2\n",
        "ATTACH:https://example.test/never-retrieved\nEND:VEVENT\nEND:VCALENDAR\n",
    );

    #[test]
    fn exact_existing_expansion_from_utf8_and_both_utf16_byte_orders() {
        let today = Date::new(2026, 12, 25);
        let mut inputs = vec![ICS.as_bytes().to_vec(), [UTF8_BOM, ICS.as_bytes()].concat()];
        for little in [true, false] {
            let mut input = if little { vec![0xff, 0xfe] } else { vec![0xfe, 0xff] };
            for unit in ICS.encode_utf16() {
                input.extend(if little { unit.to_le_bytes() } else { unit.to_be_bytes() });
            }
            inputs.push(input);
        }
        for input in inputs {
            let events = preview(input.as_slice(), input.len() as u64, today, &|t| t + 3 * 3600, || true).unwrap();
            assert_eq!(events.len(), 2);
            assert_eq!((events[0].start, events[0].end), (today.add(1).at(0), today.add(1).at(60)));
            assert_eq!(events[0].start_utc, Some(today.at(21 * 60)));
            assert!(!events[0].all_day);
            assert!(events.iter().all(|e| e.title == "Тест" && e.link.is_none() && e.key.is_none()));
        }
    }

    #[test]
    fn fails_closed_on_incomplete_invalid_or_revoked_input() {
        let today = Date::new(2026, 12, 25);
        let read = |b: &[u8], length| preview(b, length, today, &|t| t, || true);
        let bytes = ICS.as_bytes();
        assert!(read(bytes, bytes.len() as u64 + 1).is_none());
        assert!(read(bytes, bytes.len() as u64 - 1).is_none());
        assert!(read(bytes, calendar_sync::MAX_BYTES as u64 + 1).is_none());
        for malformed in [b"BEGIN:VCALENDAR\n".as_slice(), &[0xfe, 0xff, 0x41], &[0xff, 0x00]] {
            assert!(read(malformed, malformed.len() as u64).is_none());
        }
        let remaining = Cell::new(3u8);
        assert!(preview(bytes, bytes.len() as u64, today, &|t| t, || {
            let n = remaining.get();
            remaining.set(n.saturating_sub(1));
            n > 0
        }).is_none());
    }
}
