//! Opt-in diagnostics for fullscreen shell regressions. No normal typed keys, window titles or
//! application paths. Callers use numeric status fields and static event labels only. Never do
//! file I/O inside a keyboard hook or a window callback.
use std::io::{BufWriter, Write};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::OnceLock;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

struct Event {
    at: u64,
    label: &'static str,
    n: [i64; 5],
}
static TRACE: OnceLock<Option<SyncSender<Event>>> = OnceLock::new();

pub fn start() {
    TRACE.get_or_init(|| {
        // The opt-in path is chosen by the medium caller, not a privileged file-write channel.
        // The elevated helper never invokes start; also reject a manually elevated GUI here.
        if crate::wins::confirmed_elevated(std::process::id()) != Some(false) { return None; }
        let path = std::env::var_os("SMOOTH_SHELL_TRACE")?;
        // Do not overwrite an unrelated file, or mix two sessions into the same trace.
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(path).ok()?;
        let (tx, rx) = sync_channel::<Event>(256);
        crate::util::thread("shell trace", move || {
            let mut file = BufWriter::new(file);
            let _ = writeln!(file, "Smooth shell trace, monotonic milliseconds, numeric status only");
            for e in rx.iter().take(4096) {
                if writeln!(file, "{} {} {:?}", e.at, e.label, e.n).and_then(|_| file.flush()).is_err() { break; }
            }
        });
        Some(tx)
    });
}

pub fn enabled() -> bool { TRACE.get().is_some_and(Option::is_some) }

pub fn note(label: &'static str, n: [i64; 5]) {
    if let Some(Some(tx)) = TRACE.get() {
        let _ = tx.try_send(Event { at: unsafe { GetTickCount64() }, label, n });
    }
}

pub fn foreground(label: &'static str, h: HWND) {
    if enabled() {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        note(label, [crate::util::id(h) as i64, pid as i64, 0, 0, 0]);
    }
}

pub fn focused(label: &'static str) {
    if enabled() { foreground(label, unsafe { GetForegroundWindow() }); }
}
