//! Windows per-session scalar for verified desktop Spotify only. Never endpoint/master,
//! browser, multi-process session, Spotify Connect API or implicit mute/route actions.
use super::{enumerator, take};
#[path="audio_spotify_session_model.rs"] mod model;
use model::{Lease,scalar_percent};
use std::{collections::{HashMap,HashSet},path::PathBuf,time::Instant};
use windows::core::*;
use windows::Win32::{
    Foundation::*, Media::Audio::{*,Endpoints::IAudioMeterInformation},
    Security::{*,Cryptography::{CertGetNameStringW,CERT_NAME_SIMPLE_DISPLAY_TYPE},WinTrust::*},
    Storage::Packaging::Appx::GetPackageFamilyName,
    System::{Com::CLSCTX_ALL,Diagnostics::ToolHelp::*,Threading::*},
    UI::WindowsAndMessaging::*,
};
const PACKAGE:&str="SpotifyAB.SpotifyMusic_zpdnekdrzrea0";

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct SpotifySessionReading { pub ticket:u64, pub percent:u8, pub muted:bool }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum SpotifySessionError { Unavailable, Rejected, Readback }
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
fn roots()->Option<HashSet<u32>> {
    unsafe extern "system" fn collect(h:HWND,l:LPARAM)->BOOL {
        if unsafe{ IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h)>0 } {
            let mut pid=0; unsafe{GetWindowThreadProcessId(h,Some(&mut pid));}
            if pid!=0 { unsafe { (*(l.0 as *mut HashSet<u32>)).insert(pid); } }
        }
        true.into()
    }
    let mut out=HashSet::new();
    unsafe{EnumWindows(Some(collect),LPARAM(&mut out as *mut _ as isize)).ok()?;}
    Some(out)
}
fn process_tree()->Option<HashMap<u32,(u32,bool)>> {
    unsafe {
        let snapshot=Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0).ok()?);
        let mut p=PROCESSENTRY32W{dwSize:size_of::<PROCESSENTRY32W>() as u32,..Default::default()};
        Process32FirstW(snapshot.0,&mut p).ok()?;
        let mut out=HashMap::new();
        loop {
            if out.len()>=16_384 {return None;}
            out.insert(p.th32ProcessID,(p.th32ParentProcessID,crate::util::text(&p.szExeFile).eq_ignore_ascii_case("Spotify.exe")));
            if let Err(e)=Process32NextW(snapshot.0,&mut p) {
                if e.code()!=HRESULT::from_win32(ERROR_NO_MORE_FILES.0) {return None;}
                break;
            }
        }
        Some(out)
    }
}
fn belongs(pid:u32,root:&Process,user:&User,session:u32,tree:&HashMap<u32,(u32,bool)>)->Option<Process> {
    let owner=Process::open(pid,user,session)?;
    if owner.key.image!=root.key.image || owner.key.package!=root.key.package {return None;}
    if owner.key==root.key {return Some(owner);}
    let mut cur=Process::open(pid,user,session)?;
    // Every parent must still be a live process of the exact same signed/package image,
    // and its creation must precede its child's. No PID-only ancestry.
    for _ in 0..16 {
        let (parent,_) = *tree.get(&cur.key.pid)?;
        let p=Process::open(parent,user,session)?;
        if p.key.created>cur.key.created || p.key.image!=root.key.image || p.key.package!=root.key.package {return None;}
        if p.key==root.key {return Some(owner);}
        cur=p;
    }
    None
}
#[derive(Clone,PartialEq,Eq)]
struct Identity { root:ProcessKey, owner:ProcessKey, endpoint:String, instance:String }
struct Target {
    key:Identity, root:Process, owner:Process, device:IMMDevice, control:IAudioSessionControl2, volume:ISimpleAudioVolume, hidden:bool
}
fn pid(control:&IAudioSessionControl2)->Option<u32> {
    let mut pid=0;
    // AUDCLNT_S_NO_SINGLE_PROCESS is a *successful* HRESULT, but a shared audio
    // session must never be used even when GetProcessId provides its initial owner.
    let status=unsafe{(Interface::vtable(control).GetProcessId)(Interface::as_raw(control),&mut pid)};
    (status==HRESULT(0) && pid!=0).then_some(pid)
}
impl Target {
    fn current(&self)->bool {
        self.root.handle.alive() && self.owner.handle.alive() && unsafe{
            self.device.GetState().is_ok_and(|s|s==DEVICE_STATE_ACTIVE) &&
            self.control.GetState().is_ok_and(|s|s==AudioSessionStateActive||s==AudioSessionStateInactive) &&
            pid(&self.control)==Some(self.key.owner.pid) &&
            self.control.GetSessionInstanceIdentifier().ok().is_some_and(|s|take(s)==self.key.instance)
        }
    }
    fn audible_now(&self)->bool{
        unsafe{self.control.GetState().is_ok_and(|s|s==AudioSessionStateActive)&&
            self.control.cast::<IAudioMeterInformation>().ok().and_then(|m|m.GetPeakValue().ok()).is_some_and(|p|p.is_finite()&&p>0.0001&&p<=1.0)}
    }
    fn reading(&self,ticket:u64)->Option<(SpotifySessionReading,bool)> {
        if !self.current(){return None;}
        unsafe {
            let scalar=self.volume.GetMasterVolume().ok()?;
            Some((SpotifySessionReading{ticket,percent:scalar_percent(scalar)?,muted:self.volume.GetMute().ok()?.as_bool()},scalar==0.0))
        }
    }
}
#[derive(Default)]
pub struct SpotifySessionMixer { lease:Lease<Identity>, trusted:Option<ProcessKey> }
impl SpotifySessionMixer {
    pub fn clear(&mut self) { self.lease.clear(); }
    pub fn current_ticket(&self)->Option<u64>{self.lease.ticket()}
    fn target(&mut self)->Option<Target> {
        unsafe {
            let user=User::of(GetCurrentProcess())?;
            let session=user.session;
            let tree=process_tree()?;
            let mut candidates=Vec::new();
            for pid in roots()? {
                if !tree.get(&pid).is_some_and(|(_,spotify)|*spotify){continue;}
                // A different Spotify-like visible process is ambiguity, not permission.
                let p=Process::open(pid,&user,session)?;
                if !p.key.package && self.trusted.as_ref()!=Some(&p.key) {
                    if !signed_spotify(&p.key.image){return None;}
                    self.trusted=Some(p.key.clone());
                }
                candidates.push(p);
            }
            let hidden=candidates.is_empty();
            if hidden{
                // Only fresh previous proof can survive the same Spotify root
                // hiding its window. Never acquire a new hidden session.
                let old=self.lease.bound_key(Instant::now())?;
                let p=Process::open(old.root.pid,&user,session)?;
                if p.key!=old.root{return None;}
                if !p.key.package&&self.trusted.as_ref()!=Some(&p.key){return None;}
                candidates.push(p);
            }
            let [root]=candidates.as_slice() else{return None;};
            let e=enumerator().ok()?; let devices=e.EnumAudioEndpoints(eRender,DEVICE_STATE_ACTIVE).ok()?;
            let mut found:Option<Target>=None;
            let mut inactive:Option<Target>=None;
            let mut inactive_count=0usize;
            let count=devices.GetCount().ok()?; if count>128{return None;}
            for i in 0..count {
                let device=devices.Item(i).ok()?; let endpoint=take(device.GetId().ok()?);
                if endpoint.is_empty(){return None;}
                let manager:IAudioSessionManager2=device.Activate(CLSCTX_ALL,None).ok()?;
                let sessions=manager.GetSessionEnumerator().ok()?; let count=sessions.GetCount().ok()?; if count<0 || count>512{return None;}
                for j in 0..count {
                    let control=sessions.GetSession(j).ok()?.cast::<IAudioSessionControl2>().ok()?;
                    let state=control.GetState().ok()?;
                    if !matches!(state,AudioSessionStateActive|AudioSessionStateInactive) || control.IsSystemSoundsSession()==HRESULT(0){continue;}
                    let active=state==AudioSessionStateActive;
                    let mut raw_pid=0;
                    let result=(Interface::vtable(&control).GetProcessId)(Interface::as_raw(&control),&mut raw_pid);
                    if !tree.get(&raw_pid).is_some_and(|(_,spotify)|*spotify){continue;}
                    if active&&found.is_some(){return None;}
                    if !active{inactive_count+=1;}
                    // An unrelated inactive session must not hide a sole
                    // proved active one, but counts as ambiguity for idle continuation.
                    let candidate=(||{
                        if result!=HRESULT(0){return None;}
                        let owner=belongs(raw_pid,root,&user,session,&tree)?;
                        let instance=take(control.GetSessionInstanceIdentifier().ok()?);if instance.is_empty(){return None;}
                        let volume:ISimpleAudioVolume=control.cast().ok()?;
                        let checked=Process::open(root.key.pid,&user,session)?;
                        if checked.key!=root.key{return None;}
                        let root=checked;
                        Some(Target{key:Identity{root:root.key.clone(),owner:owner.key.clone(),endpoint:endpoint.clone(),instance},root,owner,device:device.clone(),control,volume,hidden})
                    })();
                    if active{found=Some(candidate?);}
                    else if let Some(target)=candidate.filter(|t|self.lease.matches_key(&t.key)){inactive=Some(target);}
                }
            }
            // Prefer a unique active session. Inactive is only a continuation
            // of the exact old ticket, not a way to acquire another target.
            found.or_else(||(inactive_count==1).then_some(inactive).flatten()).filter(|t|
                t.current()&&(!hidden||self.lease.bound_key(Instant::now())==Some(&t.key)))
        }
    }
    pub fn read(&mut self)->Option<SpotifySessionReading> {
        let Some(t)=self.target() else{self.clear();return None;};
        let Some((mut reading,exact_zero))=t.reading(0) else{self.clear();return None;};
        let audible=!t.hidden&&t.audible_now();
        reading.ticket=self.lease.observe(&[(t.key.clone(),audible,exact_zero)],Instant::now())?;
        Some(reading)
    }
    pub fn set(&mut self,ticket:u64,percent:u8,allowed:impl Fn()->bool)->std::result::Result<SpotifySessionReading,SpotifySessionError>{
        use SpotifySessionError::*;
        if percent>100 || !allowed(){return Err(Unavailable);}
        let Some(t)=self.target() else{self.clear();return Err(Unavailable);};
        let Some((_,exact_zero))=t.reading(ticket) else{self.clear();return Err(Unavailable);};
        if !self.lease.authorize(ticket,&[(t.key.clone(),false,exact_zero)],Instant::now()){return Err(Unavailable);}
        // Session only, never endpoint/master volume; don't change the mute bit.
        let outcome=model::write(percent,||t.current()&&allowed(),|level|unsafe{t.volume.SetMasterVolume(level,std::ptr::null()).is_ok()},||t.reading(ticket));
        let (reading,_)=match outcome{
            Ok(v)=>v,
            Err(e)=>{self.clear();return Err(match e{model::WriteError::Unavailable=>Unavailable,model::WriteError::Rejected=>Rejected,model::WriteError::Readback=>Readback});}
        };
        if allowed(){self.lease.confirmed_write(ticket,Instant::now());}else{self.clear();}
        Ok(reading)
    }
}
