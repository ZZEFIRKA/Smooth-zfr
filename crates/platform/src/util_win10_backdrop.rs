//! Optional 0.7.0 host-backdrop probe for the Windows 10 review build.
#[cfg(feature = "win10-review")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "win10-review")]
static FAILED: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "win10-review")]
pub(super) fn available(build: u32) -> bool {
    (19041..22000).contains(&build) && !FAILED.load(Ordering::Relaxed)
}

#[cfg(not(feature = "win10-review"))]
pub(super) fn available(_: u32) -> bool {
    false
}

#[cfg(feature = "win10-review")]
pub(super) fn enable(window: isize, build: u32) -> bool {
    use windows::core::{s, w, BOOL};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    if !available(build) {
        return false;
    }

    // Windows 10 has no documented DWM host-backdrop attribute.
    // Probe the upstream compatibility path at runtime. It is allowed to fail.
    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        colour: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Attribute {
        kind: u32,
        data: *mut AccentPolicy,
        size: usize,
    }
    type SetAttribute = unsafe extern "system" fn(HWND, *mut Attribute) -> BOOL;
    let mut policy = AccentPolicy { state: 5, flags: 0, colour: 0, animation: 0 };
    let mut attribute = Attribute { kind: 19, data: &mut policy, size: size_of::<AccentPolicy>() };
    let ok = unsafe {
        GetModuleHandleW(w!("user32.dll")).ok().and_then(|user32| GetProcAddress(user32, s!("SetWindowCompositionAttribute"))).is_some_and(|function| {
            let set: SetAttribute = std::mem::transmute(function);
            set(super::hwnd(window), &mut attribute).as_bool()
        })
    };
    if !ok {
        FAILED.store(true, Ordering::Relaxed);
    }
    ok
}

#[cfg(not(feature = "win10-review"))]
pub(super) fn enable(_: isize, _: u32) -> bool {
    false
}
