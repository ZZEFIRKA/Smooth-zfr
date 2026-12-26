//! Windows 11 per-application preferred playback output. No global default changes.
//! The factory ABI can disappear on a Windows update; the mixer stays usable without it.
//! ABI reference: https://github.com/File-New-Project/EarTrumpet/blob/master/EarTrumpet/Interop/MMDeviceAPI/IAudioPolicyConfigFactoryVariantFor21H2.cs

use std::ffi::c_void;
use windows::core::*;
use windows::Win32::Media::Audio::{eConsole, eMultimedia, eRender, EDataFlow, ERole};
use windows::Win32::System::WinRT::RoGetActivationFactory;

windows::core::imp::define_interface!(IAudioPolicyConfigFactory, AudioPolicyConfigFactoryVtable, 0xab3d4648_e242_459f_b02f_541c70306324);
#[repr(C)]
pub struct AudioPolicyConfigFactoryVtable {
    base: IInspectable_Vtbl,
    // The intervening methods are irrelevant to app routing and never invoked.
    _reserved: [usize; 19],
    set: unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut c_void) -> HRESULT,
    get: unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut HSTRING) -> HRESULT,
}

const PREFIX: &str = r"\\?\SWD#MMDEVAPI#";
const RENDER: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
const ROLES: [ERole; 2] = [eMultimedia, eConsole];

fn pack(id: &str) -> HSTRING {
    HSTRING::from(format!("{PREFIX}{id}{RENDER}"))
}
fn unpack(path: &str) -> &str {
    // The PnP path is case-insensitive; don't change the inner endpoint identity.
    let head = path.get(..PREFIX.len()).filter(|s| s.eq_ignore_ascii_case(PREFIX)).map_or(path, |_| &path[PREFIX.len()..]);
    let Some(at) = head.len().checked_sub(RENDER.len()) else { return head };
    if head.get(at..).is_some_and(|s| s.eq_ignore_ascii_case(RENDER)) {
        &head[..at]
    } else {
        head
    }
}

/// User-facing failure classification, intentionally no PID, endpoint ID, process
/// path or raw Windows diagnostic text. An unsuccessful setter does not prove
/// that every route is unchanged, and a failed restore must never be hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChangeFailure {
    SnapshotUnavailable,
    RejectedRestored,
    RestorationUncertain,
}
impl ChangeFailure {
    pub(super) fn message_key(self) -> &'static str {
        match self {
            Self::SnapshotUnavailable => "Windows could not read the app's previous outputs. No changes were attempted.",
            Self::RejectedRestored => "Windows rejected the app output change. Previous settings were restored.",
            Self::RestorationUncertain => "Some app audio routes may still be changed. Check the app's output in Windows sound settings.",
        }
    }
}
fn apply_change<T: PartialEq, E>(
    previous: &[(u32, ERole, T)],
    value: &T,
    mut set: impl FnMut(u32, ERole, &T) -> std::result::Result<(), E>,
    mut read: impl FnMut(u32, ERole) -> std::result::Result<T, E>,
) -> std::result::Result<(), ChangeFailure> {
    for (i, (pid, role, _)) in previous.iter().enumerate() {
        if set(*pid, *role, value).is_err() {
            let mut uncertain = false;
            // Restore only prior successful, previously read roles in reverse
            // order; attempt all of them even when one restore is rejected.
            for (pid, role, old) in previous[..i].iter().rev() {
                uncertain |= set(*pid, *role, old).is_err();
            }
            // A rejected setter or even a reported successful rollback is not
            // proof of its final state. Read each touched role, including the
            // rejected one. Do not perform any further speculative writes to it
            // or to roles the user never requested. An unreadable/mismatched
            // role or an explicit rollback error means restoration is uncertain.
            for (pid, role, old) in &previous[..=i] {
                uncertain |= !read(*pid, *role).is_ok_and(|actual| &actual == old);
            }
            return Err(if uncertain { ChangeFailure::RestorationUncertain } else { ChangeFailure::RejectedRestored });
        }
    }
    Ok(())
}
pub struct Policy(IAudioPolicyConfigFactory);
impl Policy {
    pub fn open() -> Result<Self> {
        Ok(Self(unsafe { RoGetActivationFactory(h!("Windows.Media.Internal.AudioPolicyConfig"))? }))
    }

    fn get(&self, pid: u32, role: ERole) -> Result<HSTRING> {
        let mut value = HSTRING::new();
        let result = unsafe { (self.0.vtable().get)(self.0.as_raw(), pid, eRender, role, &mut value) };
        if result == HRESULT::from_win32(1168) || result == HRESULT::from_win32(2) {
            return Ok(HSTRING::new());
        }
        result.ok()?;
        Ok(value)
    }

    fn set(&self, pid: u32, role: ERole, value: &HSTRING) -> Result<()> {
        // A WinRT HSTRING is an opaque handle, not a UTF-16 buffer pointer.
        unsafe { (self.0.vtable().set)(self.0.as_raw(), pid, eRender, role, std::mem::transmute_copy(value)).ok() }
    }

    pub fn preferred(&self, pid: u32) -> Result<Option<String>> {
        for role in ROLES {
            let value = self.get(pid, role)?;
            if !value.is_empty() {
                return Ok(Some(unpack(&value.to_string_lossy()).into()));
            }
        }
        Ok(None)
    }

    pub fn change(&self, pids: &[u32], output: Option<&str>) -> std::result::Result<(), ChangeFailure> {
        let value = output.map(pack).unwrap_or_default(); // Empty HSTRING resets the app to the Windows default.
        let mut previous = vec![];
        for &pid in pids {
            for role in ROLES {
                previous.push((pid, role, self.get(pid, role).map_err(|_| ChangeFailure::SnapshotUnavailable)?));
            }
        }
        apply_change(&previous, &value, |pid, role, endpoint| self.set(pid, role, endpoint), |pid, role| self.get(pid, role))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejected_role_restores_already_changed_routes() {
        let prior = [(1, eMultimedia, "a"), (1, eConsole, "b"), (2, eMultimedia, "c")];
        let mut calls = vec![];
        let mut reads = vec![];
        let result = apply_change(
            &prior,
            &"new",
            |pid, role, endpoint| {
                calls.push((pid, role, *endpoint));
                if pid == 2 {
                    Err("disappeared")
                } else {
                    Ok(())
                }
            },
            |pid, role| {
                reads.push((pid, role));
                Ok(prior.iter().find(|(p, r, _)| *p == pid && *r == role).unwrap().2)
            },
        );
        assert_eq!(result, Err(ChangeFailure::RejectedRestored));
        assert_eq!(calls, [(1, eMultimedia, "new"), (1, eConsole, "new"), (2, eMultimedia, "new"), (1, eConsole, "b"), (1, eMultimedia, "a")]);
        assert_eq!(reads, [(1, eMultimedia), (1, eConsole), (2, eMultimedia)]);
    }
    #[test]
    fn failed_rollback_must_not_be_reported_as_plain_rejection() {
        let prior = [(1, eMultimedia, "a"), (1, eConsole, "b"), (2, eMultimedia, "c")];
        let state = std::cell::RefCell::new(prior);
        let mut calls = vec![];
        let result = apply_change(
            &prior,
            &"new",
            |pid, role, endpoint| {
                calls.push((pid, role, *endpoint));
                if pid == 2 {
                    Err("apply rejected")
                } else if role == eConsole && *endpoint == "b" {
                    Err("rollback rejected")
                } else {
                    state.borrow_mut().iter_mut().find(|(p, r, _)| *p == pid && *r == role).unwrap().2 = *endpoint;
                    Ok(())
                }
            },
            |pid, role| Ok(state.borrow().iter().find(|(p, r, _)| *p == pid && *r == role).unwrap().2),
        );
        assert_eq!(calls.last(), Some(&(1, eMultimedia, "a")), "attempt remaining restoration despite one failure");
        assert_eq!(result, Err(ChangeFailure::RestorationUncertain));
        assert_eq!(state.borrow()[0].2, "a");
        assert_eq!(state.borrow()[1].2, "new");
        assert_eq!(state.borrow()[2].2, "c");
        assert!(ChangeFailure::RestorationUncertain.message_key().contains("may still be changed"));
    }
    #[test]
    fn restore_return_codes_are_not_proof_of_final_state() {
        let prior = [(1, eMultimedia, "a"), (2, eConsole, "b"), (3, eMultimedia, "untouched")];
        let state = std::cell::RefCell::new(prior);
        let mut calls = vec![];
        let mut reads = vec![];
        let result = apply_change(
            &prior,
            &"new",
            |pid, role, value| {
                calls.push((pid, role, *value));
                // The first role's rollback appears to succeed but is ignored;
                // the second role changes, then reports a failed setter.
                if *value == "new" {
                    state.borrow_mut().iter_mut().find(|(p, r, _)| *p == pid && *r == role).unwrap().2 = *value;
                }
                if pid == 2 {
                    Err("partial rejection")
                } else {
                    Ok(())
                }
            },
            |pid, role| {
                reads.push((pid, role));
                Ok(state.borrow().iter().find(|(p, r, _)| *p == pid && *r == role).unwrap().2)
            },
        );
        assert_eq!(result, Err(ChangeFailure::RestorationUncertain));
        assert_eq!(calls, [(1, eMultimedia, "new"), (2, eConsole, "new"), (1, eMultimedia, "a")]);
        assert_eq!(reads, [(1, eMultimedia), (2, eConsole)]);
        assert_eq!(state.borrow()[2].2, "untouched");
    }
    #[test]
    fn readback_failure_and_explicit_restore_error_are_uncertain_even_with_other_old_values() {
        let prior = [(1, eMultimedia, "a"), (2, eConsole, "b")];
        let result = apply_change(&prior, &"new", |pid, _, _| if pid == 2 { Err("apply rejected") } else { Ok(()) }, |pid, _| if pid == 2 { Err("could not read") } else { Ok("a") });
        assert_eq!(result, Err(ChangeFailure::RestorationUncertain));
        let result = apply_change(&prior, &"new", |pid, _, endpoint| if pid == 2 || *endpoint == "a" { Err("setter rejected") } else { Ok(()) }, |pid, _| Ok(if pid == 1 { "a" } else { "b" }));
        assert_eq!(result, Err(ChangeFailure::RestorationUncertain));
    }
    #[test]
    fn successful_routing_keeps_existing_roles_and_does_not_read_back_or_rollback() {
        let prior = [(1, eMultimedia, "a"), (1, eConsole, "b")];
        let mut calls = vec![];
        let result = apply_change(
            &prior,
            &"new",
            |pid, role, v| {
                calls.push((pid, role, *v));
                Ok::<(), ()>(())
            },
            |_, _| panic!("success requires no rollback reads"),
        );
        assert_eq!(result, Ok(()));
        assert_eq!(calls, [(1, eMultimedia, "new"), (1, eConsole, "new")]);
        assert_eq!(ROLES, [eMultimedia, eConsole]);
    }
    #[test]
    fn route_failure_notices_have_russian_and_polish_translations() {
        use smooth_core::config::Lang;
        for failure in [ChangeFailure::SnapshotUnavailable, ChangeFailure::RejectedRestored, ChangeFailure::RestorationUncertain] {
            for language in [Lang::Ru, Lang::Pl] {
                assert!(smooth_core::i18n::known(language, failure.message_key()));
            }
        }
    }
    #[test]
    fn packs_and_preserves_endpoint_identity() {
        let id = "{0.0.0.00000000}.{C4A7DEE2-3550-4DA9-8218-996901BE57A2}";
        assert_eq!(unpack(&pack(id).to_string_lossy()), id);
        assert_eq!(unpack(id), id);
        assert_eq!(unpack(""), "");
        assert_eq!(unpack("Écouteurs"), "Écouteurs");
        let upper = format!("{}{id}{}", PREFIX.to_ascii_uppercase(), RENDER.to_ascii_uppercase());
        assert_eq!(unpack(&upper), id);
    }
}
