//! Retained same-user/session identity of the installed, locally trusted
//! Discord desktop process. No network, UI or credentials are consulted.
use std::path::PathBuf;
use windows::core::*;
use windows::Win32::{Foundation::*,Security::{*,Cryptography::{CertGetNameStringW,CERT_NAME_SIMPLE_DISPLAY_TYPE},WinTrust::*},System::Threading::*};
struct Handle(HANDLE);
impl Drop for Handle{fn drop(&mut self){unsafe{let _=CloseHandle(self.0);}}}
impl Handle{fn alive(&self)->bool{unsafe{WaitForSingleObject(self.0,0)==WAIT_TIMEOUT}}}
struct User{words:Vec<usize>,session:u32}
impl User{
    fn of(h:HANDLE)->Option<Self>{unsafe{
        let mut token=HANDLE::default();OpenProcessToken(h,TOKEN_QUERY,&mut token).ok()?;let token=Handle(token);
        let mut n=0;let _=GetTokenInformation(token.0,TokenUser,None,0,&mut n);
        if n<size_of::<TOKEN_USER>()as u32||n>16384{return None;}
        let mut words=vec![0usize;(n as usize).div_ceil(size_of::<usize>())];
        GetTokenInformation(token.0,TokenUser,Some(words.as_mut_ptr().cast()),n,&mut n).ok()?;
        let(mut session,mut returned)=(0u32,0u32);
        GetTokenInformation(token.0,TokenSessionId,Some((&mut session as *mut u32).cast()),size_of::<u32>()as u32,&mut returned).ok()?;
        let user=Self{words,session};(returned==size_of::<u32>()as u32&&IsValidSid(user.sid()).as_bool()).then_some(user)
    }}
    fn sid(&self)->PSID{unsafe{(*self.words.as_ptr().cast::<TOKEN_USER>()).User.Sid}}
}
fn numeric_version(s:&str)->bool{
    let Some(v)=s.strip_prefix("app-").or_else(||s.strip_prefix("phoenix-"))else{return false;};
    let parts:Vec<_>=v.split('.').collect();(2..=4).contains(&parts.len())&&parts.iter().all(|p|!p.is_empty()&&p.len()<=10&&p.bytes().all(|c|c.is_ascii_digit()))
}
fn installed_path(base:&str,path:&str)->bool{
    let base=base.trim_end_matches('\\');let prefix=format!("{}\\",base.to_ascii_lowercase());
    let lower=path.to_ascii_lowercase();let Some(rest)=lower.strip_prefix(&prefix)else{return false;};
    let parts:Vec<_>=rest.split('\\').collect();
    if parts.len()!=3||!numeric_version(parts[1]){return false;}
    matches!((parts[0],parts[2]),("discord","discord.exe")|("discordcanary","discordcanary.exe")|("discordptb","discordptb.exe"))
}
fn signed_discord(path:&str)->bool{
    let path=HSTRING::from(path);unsafe{
        let mut file=WINTRUST_FILE_INFO{cbStruct:size_of::<WINTRUST_FILE_INFO>()as u32,pcwszFilePath:PCWSTR(path.as_ptr()),..Default::default()};
        let mut data=WINTRUST_DATA{cbStruct:size_of::<WINTRUST_DATA>()as u32,dwUIChoice:WTD_UI_NONE,fdwRevocationChecks:WTD_REVOKE_NONE,
            dwUnionChoice:WTD_CHOICE_FILE,Anonymous:WINTRUST_DATA_0{pFile:&mut file},dwStateAction:WTD_STATEACTION_VERIFY,
            dwProvFlags:WTD_CACHE_ONLY_URL_RETRIEVAL|WTD_REVOCATION_CHECK_NONE,..Default::default()};
        let mut action=WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let ok=WinVerifyTrust(HWND(-1isize as _),&mut action,(&mut data as *mut WINTRUST_DATA).cast())==0;
        let publisher=if ok{
            let provider=WTHelperProvDataFromStateData(data.hWVTStateData);
            let signer=if provider.is_null(){std::ptr::null_mut()}else{WTHelperGetProvSignerFromChain(provider,0,false,0)};
            let cert=if signer.is_null(){std::ptr::null_mut()}else{WTHelperGetProvCertFromChain(signer,0)};
            if cert.is_null()||(*cert).pCert.is_null(){false}else{
                let mut buf=[0u16;256];let n=CertGetNameStringW((*cert).pCert,CERT_NAME_SIMPLE_DISPLAY_TYPE,0,None,Some(&mut buf));
                n>1&&n<buf.len()as u32&&matches!(crate::util::text(&buf).as_str(),"Discord Inc."|"Discord Inc")
            }
        }else{false};
        data.dwStateAction=WTD_STATEACTION_CLOSE;let _=WinVerifyTrust(HWND(-1isize as _),&mut action,(&mut data as *mut WINTRUST_DATA).cast());publisher
    }
}
/// Handle lifetime and SID/session belong to the same actual native process.
pub struct DiscordDesktopProcess{handle:Handle,pid:u32}
impl DiscordDesktopProcess{
    pub fn capture(pid:u32)->Option<Self>{unsafe{
        let own=User::of(GetCurrentProcess())?;let handle=Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_SYNCHRONIZE,false,pid).ok()?);
        if !handle.alive(){return None;}
        let current=User::of(handle.0)?;
        if own.session!=current.session||EqualSid(own.sid(),current.sid()).is_err(){return None;}
        let mut text=vec![0u16;32768];let mut len=text.len()as u32;
        QueryFullProcessImageNameW(handle.0,PROCESS_NAME_WIN32,PWSTR(text.as_mut_ptr()),&mut len).ok()?;
        let image=String::from_utf16(&text[..len as usize]).ok()?;
        let local=PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        if !installed_path(local.to_str()?,&image)||!signed_discord(&image)||!handle.alive(){return None;}
        Some(Self{handle,pid})
    }}
    pub fn live_for(&self,pid:u32)->bool{pid!=0&&pid==self.pid&&self.handle.alive()}
}
#[test]
fn exact_discord_app_and_phoenix_locations_only(){
    let local=r"C:\Users\Fixture\AppData\Local";
    for suffix in [r"Discord\app-1.0.9001\Discord.exe",r"Discord\phoenix-2.0.102170\Discord.exe",r"DiscordCanary\app-1.0.42\DiscordCanary.exe",r"DiscordPTB\phoenix-2.0.1\DiscordPTB.exe"]{
        assert!(installed_path(local,&format!(r"{local}\{suffix}")));}
    for suffix in [r"Discord\app-evil\Discord.exe",r"Discord\app-1.0\..\Discord.exe",r"Discord\app-1.0\DiscordCanary.exe",r"Downloads\app-1.0\Discord.exe",r"Discord\Discord.exe"]{
        assert!(!installed_path(local,&format!(r"{local}\{suffix}")));}
    assert!(!installed_path(local,r"C:\Other\Discord\app-1.0\Discord.exe"));
}
