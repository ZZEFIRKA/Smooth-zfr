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

fn apply_change<T, E>(previous: &[(u32, ERole, T)], value: &T, mut set: impl FnMut(u32, ERole, &T) -> std::result::Result<(), E>) -> std::result::Result<(), E> {
    for (i, (pid, role, _)) in previous.iter().enumerate() {
        if let Err(error) = set(*pid, *role, value) {
            for (pid, role, old) in previous[..i].iter().rev() {
                let _ = set(*pid, *role, old);
            }
            return Err(error);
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

    pub fn change(&self, pids: &[u32], output: Option<&str>) -> Result<()> {
        let value = output.map(pack).unwrap_or_default(); // Empty HSTRING resets the app to the Windows default.
        let mut previous = vec![];
        for &pid in pids {
            for role in ROLES {
                previous.push((pid, role, self.get(pid, role)?));
            }
        }
        apply_change(&previous, &value, |pid, role, endpoint| self.set(pid, role, endpoint))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejected_role_restores_already_changed_routes() {
        let prior = [(1, eMultimedia, "a"), (1, eConsole, "b"), (2, eMultimedia, "c")];
        let mut calls = vec![];
        let result = apply_change(&prior, &"new", |pid, role, endpoint| {
            calls.push((pid, role, *endpoint));
            if pid == 2 { Err("disappeared") } else { Ok(()) }
        });
        assert_eq!(result, Err("disappeared"));
        assert_eq!(calls, [(1, eMultimedia, "new"), (1, eConsole, "new"), (2, eMultimedia, "new"), (1, eConsole, "b"), (1, eMultimedia, "a")]);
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
