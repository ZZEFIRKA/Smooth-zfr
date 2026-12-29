//! Exact desktop Spotify process proof for its own accessibility surface.
//! No Windows audio session is read or changed by the Spotify panel.
use std::path::PathBuf;
use windows::core::*;
use windows::Win32::{
    Foundation::*,
    Security::{*,Cryptography::{CertGetNameStringW,CERT_NAME_SIMPLE_DISPLAY_TYPE},WinTrust::*},
    Storage::Packaging::Appx::GetPackageFamilyName,
    System::Threading::*,
};
const PACKAGE:&str="SpotifyAB.SpotifyMusic_zpdnekdrzrea0";

struct Handle(HANDLE);
impl Drop for Handle { fn drop(&mut self) { unsafe { let _=CloseHandle(self.0); } } }
impl Handle { fn alive(&self)->bool { unsafe { WaitForSingleObject(self.0,0)==WAIT_TIMEOUT } } }
struct User { words:Vec<usize>,session:u32 }
impl User {
    fn of(h:HANDLE)->Option<Self> {
        unsafe {
            let mut token=HANDLE::default(); OpenProcessToken(h,TOKEN_QUERY,&mut token).ok()?;
            let token=Handle(token); let mut n=0;
            let _=GetTokenInformation(token.0,TokenUser,None,0,&mut n);
            if n < size_of::<TOKEN_USER>() as u32 || n > 16_384 { return None; }
            let mut words=vec![0usize;(n as usize).div_ceil(size_of::<usize>())];
            GetTokenInformation(token.0,TokenUser,Some(words.as_mut_ptr().cast()),n,&mut n).ok()?;
            let mut session=0u32;let mut returned=0;
            GetTokenInformation(token.0,TokenSessionId,Some((&mut session as *mut u32).cast()),size_of::<u32>() as u32,&mut returned).ok()?;
            if returned!=size_of::<u32>() as u32{return None;}
            let user=Self{words,session};IsValidSid(user.sid()).as_bool().then_some(user)
        }
    }
    fn sid(&self)->PSID { unsafe { (*self.words.as_ptr().cast::<TOKEN_USER>()).User.Sid } }
}
#[derive(Clone,PartialEq,Eq,Hash)]
struct ProcessKey { pid:u32, created:u64, image:String, package:bool }
struct Process { key:ProcessKey, handle:Handle }
impl Process {
    fn open(pid:u32, user:&User, session:u32)->Option<Self> {
        unsafe {
            let handle=Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_SYNCHRONIZE,false,pid).ok()?);
            if !handle.alive(){return None;}
            // Both SID and session must come from the same retained process token,
            // not a separate PID lookup made before the handle was acquired.
            let owner=User::of(handle.0)?;
            if owner.session!=session || EqualSid(user.sid(),owner.sid()).is_err(){return None;}
            let (mut created,mut exit,mut kernel,mut usr)=(FILETIME::default(),FILETIME::default(),FILETIME::default(),FILETIME::default());
            GetProcessTimes(handle.0,&mut created,&mut exit,&mut kernel,&mut usr).ok()?;
            let created=u64::from(created.dwHighDateTime)<<32|u64::from(created.dwLowDateTime);
            let mut path=vec![0u16;32768]; let mut n=path.len() as u32;
            QueryFullProcessImageNameW(handle.0,PROCESS_NAME_WIN32,PWSTR(path.as_mut_ptr()),&mut n).ok()?;
            let image=String::from_utf16(&path[..n as usize]).ok()?;
            if !image.rsplit('\\').next().is_some_and(|x| x.eq_ignore_ascii_case("Spotify.exe")) { return None; }
            let mut fam=[0u16;512]; let mut n=fam.len() as u32;
            let status=GetPackageFamilyName(handle.0,&mut n,Some(PWSTR(fam.as_mut_ptr())));
            let package=if status==ERROR_SUCCESS {
                if !crate::util::text(&fam).eq_ignore_ascii_case(PACKAGE) { return None; } true
            } else if status.0==15700 { false } else { return None; }; // APPMODEL_ERROR_NO_PACKAGE
            if !package && !official_location(&image) { return None; }
            Some(Self {key:ProcessKey{pid,created,image:image.to_lowercase(),package},handle})
        }
    }
}
fn official_location(path:&str)->bool {
    // Known standalone locations, not arbitrary similarly named processes.
    ["APPDATA","LOCALAPPDATA","ProgramFiles","ProgramFiles(x86)"].iter().any(|var| {
        let Some(base)=std::env::var_os(var) else { return false; };
        PathBuf::from(base).join("Spotify").join("Spotify.exe").to_str().is_some_and(|p|p.eq_ignore_ascii_case(path))
    })
}
fn signed_spotify(path:&str)->bool {
    // Cache-only local Authenticode trust, no UI or online revocation lookup.
    let path=HSTRING::from(path); unsafe {
        let mut file=WINTRUST_FILE_INFO{cbStruct:size_of::<WINTRUST_FILE_INFO>() as u32,pcwszFilePath:PCWSTR(path.as_ptr()),..Default::default()};
        let mut data=WINTRUST_DATA{
            cbStruct:size_of::<WINTRUST_DATA>() as u32,dwUIChoice:WTD_UI_NONE,fdwRevocationChecks:WTD_REVOKE_NONE,
            dwUnionChoice:WTD_CHOICE_FILE,Anonymous:WINTRUST_DATA_0{pFile:&mut file},dwStateAction:WTD_STATEACTION_VERIFY,
            dwProvFlags:WTD_CACHE_ONLY_URL_RETRIEVAL|WTD_REVOCATION_CHECK_NONE,..Default::default()
        };
        let mut action=WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let ok=WinVerifyTrust(HWND(-1isize as _),&mut action,(&mut data as *mut WINTRUST_DATA).cast())==0;
        let matches=if ok {
            let provider=WTHelperProvDataFromStateData(data.hWVTStateData);
            let signer=if provider.is_null(){std::ptr::null_mut()}else{WTHelperGetProvSignerFromChain(provider,0,false,0)};
            let cert=if signer.is_null(){std::ptr::null_mut()}else{WTHelperGetProvCertFromChain(signer,0)};
            if cert.is_null() || (*cert).pCert.is_null(){false}else{
                let mut buf=[0u16;256];
                let n=CertGetNameStringW((*cert).pCert,CERT_NAME_SIMPLE_DISPLAY_TYPE,0,None,Some(&mut buf));
                n>1 && n<buf.len() as u32 && crate::util::text(&buf)=="Spotify AB"
            }
        } else { false };
        data.dwStateAction=WTD_STATEACTION_CLOSE;
        let _=WinVerifyTrust(HWND(-1isize as _),&mut action,(&mut data as *mut WINTRUST_DATA).cast());
        matches
    }
}
/// A retained process handle for the verified desktop app. Shared by the
/// read-only accessibility worker, without granting an audio session or
/// making a path/title/foreground window itself trustworthy.
pub struct SpotifyDesktopProcess(Process);
impl SpotifyDesktopProcess {
    pub fn capture(pid:u32)->Option<Self>{
        unsafe {
            let user=User::of(GetCurrentProcess())?;
            let process=Process::open(pid,&user,user.session)?;
            if !process.key.package&&!signed_spotify(&process.key.image){return None;}
            process.handle.alive().then_some(Self(process))
        }
    }
    pub fn live_for(&self,pid:u32)->bool{
        pid!=0&&pid==self.0.key.pid&&self.0.handle.alive()
    }
}
