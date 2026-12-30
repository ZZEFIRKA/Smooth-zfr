//! Exclude active and startup apps from an explicit session restore. Never replay a startup command.
use super::{known_folder, link_target, App};
use std::collections::HashSet;
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::CloseHandle,
        System::{Diagnostics::ToolHelp::*, Registry::*},
        UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup},
    },
};

fn key(value: &str) -> String {
    let s = value.trim().to_lowercase();
    s.trim_end_matches(".exe").chars().filter(|c| c.is_alphanumeric()).collect()
}
fn exe(value: &str) -> &str {
    value.rsplit(['\\', '/']).next().unwrap_or(value)
}
#[derive(Default)]
struct Exclusions {
    keys: HashSet<String>,
    commands: Vec<String>,
}
impl Exclusions {
    fn add(&mut self, s: &str) {
        let s = key(s);
        if !s.is_empty() {
            self.keys.insert(s);
        }
    }
    fn skip(&self, app: &App) -> bool {
        let binary = exe(&app.target).to_lowercase();
        [&app.name[..], &app.id, &app.native.model, &binary].into_iter().any(|v| self.keys.contains(&key(v)))
            || self.commands.iter().any(|line| (!binary.is_empty() && line.contains(&binary)) || (app.id.contains('!') && line.contains(&app.id.to_lowercase())))
    }
    fn startup(&mut self) {
        for folder in [FOLDERID_Startup, FOLDERID_CommonStartup] {
            let Some(folder) = known_folder(&folder) else { continue };
            let Ok(entries) = std::fs::read_dir(folder) else { continue };
            for e in entries.flatten().take(512) {
                let path = e.path();
                if let Some(name) = path.file_stem() {
                    self.add(&name.to_string_lossy());
                }
                if path.extension().is_some_and(|s| s.eq_ignore_ascii_case("lnk")) {
                    if let Some(p) = link_target(&path.to_string_lossy()) {
                        self.add(exe(&p));
                    }
                }
            }
        }
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for sub in [
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
                r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce",
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run",
            ] {
                unsafe {
                    let mut h = HKEY::default();
                    if RegOpenKeyExW(hive, &HSTRING::from(sub), None, KEY_READ, &mut h).is_err() {
                        continue;
                    }
                    for i in 0..1024 {
                        let mut buf = [0u16; 512];
                        let mut len = buf.len() as u32;
                        let status = RegEnumValueW(h, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None);
                        if status == windows::Win32::Foundation::ERROR_NO_MORE_ITEMS {
                            break;
                        }
                        if status.is_err() {
                            continue;
                        }
                        let name = String::from_utf16_lossy(&buf[..len as usize]);
                        self.add(&name);
                        if let Some(cmd) = crate::util::reg_text(hive, sub, &name) {
                            self.commands.push(cmd.to_lowercase());
                        }
                    }
                    let _ = RegCloseKey(h);
                }
            }
        }
    }
    fn processes(&mut self, seen: &mut HashSet<u32>) -> bool {
        unsafe {
            let Ok(handle) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
            let mut p = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let ok = Process32FirstW(handle, &mut p).is_ok();
            if ok {
                loop {
                    self.add(&crate::util::text(&p.szExeFile));
                    if seen.insert(p.th32ProcessID) {
                        if let Some(id) = crate::wins::process_aumid(p.th32ProcessID) {
                            self.add(&id);
                        }
                    }
                    if Process32NextW(handle, &mut p).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(handle);
            ok
        }
    }
}
pub fn restore_missing(queue: Vec<App>) {
    let mut exclude = Exclusions::default();
    let mut seen = HashSet::new();
    exclude.startup();
    for app in queue {
        if !exclude.processes(&mut seen) {
            break;
        }
        if exclude.skip(&app) {
            continue;
        }
        exclude.add(&app.id);
        exclude.add(exe(&app.target));
        let _ = super::launch(&app.id, false);
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}
#[test]
fn startup_running_and_aliases_do_not_relaunch() {
    let mut excluded = Exclusions::default();
    let app = App { id: "vpn.app".into(), name: "VPN client".into(), target: r"C:\Tools\ClientTray.exe".into(), ..Default::default() };
    assert!(!excluded.skip(&app));
    excluded.commands.push(r#""c:\tools\clienttray.exe" /hidden"#.into());
    assert!(excluded.skip(&app));
    excluded.commands.clear();
    excluded.add("CLIENTTRAY.EXE");
    assert!(excluded.skip(&app));
    excluded.keys.clear();
    excluded.add("VPN-Client");
    assert!(excluded.skip(&app));
}
