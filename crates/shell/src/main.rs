#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod acts;
// A WinRT dispatcher can outlive a test thread. Give native graphics
// fixtures separate processes even when cargo runs a whole test group.
#[cfg(test)]
fn isolated_graphics_test(key: &str) -> bool {
    const CHILD: &str = "SMOOTH_GRAPHICS_FIXTURE";
    if std::env::var(CHILD).as_deref() == Ok(key) { return false; }
    let test = key.split_once("::").unwrap().1;
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .env(CHILD, key)
        .args(["--exact", test, "--ignored", "--nocapture", "--test-threads=1"])
        .output().expect("start isolated graphics test");
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success() && output.contains("1 passed;"),
        "{test} failed ({})\n{output}\n{}", result.status, String::from_utf8_lossy(&result.stderr));
    for line in output.lines().filter(|l| l.contains("settings frames")) { println!("{line}"); }
    true
}

mod app;
mod battery_history;
mod calendar_alerts;
mod calendar_file;
mod clips;
mod drop;
mod drop_policy;
mod guard;
mod icons;
mod input;
mod input_policy;
mod install;
mod notebook;
mod jobs;
mod kept_timer;
mod headsetcontrol;
mod layout;
mod level_feed;
mod overlay;
mod pick;
mod settings_file;
mod projects;
mod platform_review;
mod diagnostics;
mod render;
mod search;
mod search_identity;
mod scrollbar;
mod resume;
mod discord;
mod spotify;
mod spotify_reads;
mod spotify_rate;
mod spotify_volume;
mod spotify_web;
mod state;
mod stats_scope;
mod power_scope;
mod surface;
mod switch_session;
mod take;
mod ui;
mod uia;
mod update;
mod views;
mod win;

use smooth_platform::{taskbar, util};
use std::time::{Duration, Instant};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::HiDpi::*;

const HELP: &str = "smooth [option]
  (nothing)     start, or open the settings of the running copy
  --try         start beside the Windows taskbar: nothing is hidden, no keys are taken
  --quit        end the running copy
  --restore     bring the Windows taskbar back
  --install     copy to your programs, with a shortcut
  --uninstall   remove that copy
  --spotify-login  connect a personal Spotify app\n  --version
  --platform    report the compiled build flavor";

/// How long to wait for Explorer where there is nothing else to do.
const PATIENCE: Duration = Duration::from_secs(2);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map_or("", |s| s.as_str());
    let first = arg(0);
    // Before any profile, shell, helper, installer or autostart operation.
    // Review images have a deliberately tiny read-only diagnostic CLI.
    if first=="--platform"&&args.len()==1{
        let _=unsafe{AttachConsole(ATTACH_PARENT_PROCESS)};
        println!("{}",smooth_core::release::FLAVOR.receipt());
        return;
    }
    if first=="--version"&&args.len()==1{
        let _=unsafe{AttachConsole(ATTACH_PARENT_PROCESS)};
        println!("{} {}",smooth_core::APP,env!("CARGO_PKG_VERSION"));
        return;
    }
    if smooth_core::release::FLAVOR.review_only(){
        let _=unsafe{AttachConsole(ATTACH_PARENT_PROCESS)};
        match (first,args.len()){
            ("--version",1)=>{println!("{} {}",smooth_core::APP,env!("CARGO_PKG_VERSION"));return;}
            ("--help"|"-h"|"/?",1)=>{println!("Smooth platform review only. Use --version, --platform, or scripts/Test-PlatformBuild.ps1 -Smoke in a matching native test environment.");return;}
            _=>{
                let Some(mut output)=platform_review::synthetic_output(&args)else{
                    eprintln!("Platform review build: normal startup, installation, update and profile actions are unavailable. Use the isolated synthetic smoke script.");
                    std::process::exit(2);
                };
                let _=unsafe{SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)};
                if let Err(e)=render::review_start(&mut output.file){eprintln!("{e}");std::process::exit(1);}
                return;
            }
        }
    }
    // A standard x64 image running in emulation is not a supported native
    // shell. Before any profile/ownership/helper/updater work, fail closed.
    if !platform_review::standard_native_x64(){
        let _=unsafe{AttachConsole(ATTACH_PARENT_PROCESS)};
        eprintln!("Smooth-zfr requires a native Windows x64 system.");
        std::process::exit(2);
    }
    if first == "--elevated-input-helper" {
        // The elevated side has no GUI, installer, clipboard, feeds, profile or executable launch
        // facilities. It authenticates the parent before installing a narrowly scoped hook.
        smooth_platform::elevated_input::helper(&args[1..]);
        return;
    }
    if first=="--spotify-login"{
        let _=unsafe{AttachConsole(ATTACH_PARENT_PROCESS)};
        smooth_core::i18n::set_language(util::system_look().language);
        if let Err(error)=spotify_web::standalone_login(){eprintln!("{error}");std::process::exit(1);}
        return;
    }
    if matches!(first, "--render" | "--help" | "-h" | "/?" | "--version") {
        // A program without a console can still write to the one it was started from.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    let end = |r: windows::core::Result<()>| {
        if let Err(e) = r {
            install::failed(&e);
            std::process::exit(1);
        }
    };
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    smooth_core::i18n::set_language(util::system_look().language);
    match first {
        "" | "--try" => run(first == "--try", None),
        "--guard-restart" => run(false, Some((arg(1).parse().unwrap_or(0), arg(2).parse().unwrap_or(0)))),
        "--render" => {
            if let Err(e) = render::run(&args[1..]) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        "--guard" => guard::detach(arg(1).parse().unwrap_or(0), arg(2).parse().unwrap_or(0)),
        "--watch" => guard::watch(arg(1).parse().unwrap_or(0), arg(2).parse().unwrap_or(0)),
        "--guard-recover" => std::process::exit(guard::recover(arg(1).parse().unwrap_or(0), arg(2).parse().unwrap_or(0), arg(3) == "settle")),
        taskbar::PLACE => taskbar::place(&args[1..]),
        "--handover" => update::hand_over(arg(1).parse().unwrap_or(0), arg(2).parse().unwrap_or(0), arg(3), &args[4.min(args.len())..]),
        "--restore" => taskbar::restore(),
        "--quit" => {
            // Come back only when it is gone, so that whatever follows can start a new one.
            if let Some(pid) = win::call(win::Call::Quit) {
                guard::ended(pid, Duration::from_secs(10));
            }
        }
        "--install" => end(install::install()),
        "--uninstall" => end(install::uninstall()),
        "--claude-statusline" => install::claude_line(),
        "--version" => println!("{} {}", smooth_core::APP, env!("CARGO_PKG_VERSION")),
        "--help" | "-h" | "/?" => println!("{HELP}"),
        other => {
            eprintln!("unknown option: {other}\n{HELP}");
            std::process::exit(2);
        }
    }
}

fn run(trial: bool, restart: Option<(u32, u64)>) {
    if let Some((pid, created)) = restart {
        if !guard::alone() || !guard::lease_matches(pid, created) { return; }
    }
    smooth_platform::shell_trace::start();
    let since = Instant::now();
    while restart.is_none() && !guard::alone() {
        // The other copy may be about to end. Then this one takes its place.
        match win::call(win::Call::Show) {
            Some(pid) if !guard::ended(pid, Duration::from_millis(1500)) => return,
            _ if since.elapsed() > guard::START_WAIT => return,
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let var = |k: &str| std::env::var(k).ok();
    let screens = var("SMOOTH_SCREEN").map_or(0, |s| s.split(',').filter_map(|n| n.trim().parse::<u32>().ok()).filter(|n| *n < 32).fold(0, |bits, n| bits | 1 << n));
    let how = app::Run { trial, hands_off: std::env::var_os("SMOOTH_TEST").is_some(), screens };
    if !trial {
        // A copy that did not end properly may have left the taskbar hidden.
        taskbar::give_back(PATIENCE);
        if !guard::start() {
            // Hiding the native bar without a recovery generation is unsafe.
            let e = windows::core::Error::new(windows::Win32::Foundation::E_FAIL,
                smooth_core::i18n::tr("Could not prepare safe taskbar recovery."));
            install::failed(&e);
            return;
        }
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let text = format!("{} {}\n{p}\n{}\n", smooth_core::APP, env!("CARGO_PKG_VERSION"), std::backtrace::Backtrace::force_capture());
        let _ = std::fs::write(util::data_dir().join("crash.txt"), text);
        before(p);
    }));
    match std::panic::catch_unwind(|| app::start(how)) {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            taskbar::give_back(PATIENCE);
            install::failed(&e);
            std::process::exit(1);
        }
        Err(_) => {
            taskbar::give_back(PATIENCE);
            std::process::exit(guard::PANIC as i32);
        }
    }
}
