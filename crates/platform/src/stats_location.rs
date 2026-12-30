//! Open the exact parent of one measured executable, only after an explicit
//! current metric row command. No executable launch, scanning, or elevation.
use std::{fs::{File,OpenOptions},os::windows::{fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle},path::Path};
use windows::core::*;
use windows::Win32::{Foundation::*,Security::*,Storage::FileSystem::*,System::Threading::*,
    UI::Shell::{Common::ITEMIDLIST,ILCreateFromPathW,ILFree,SHGetPathFromIDListW,SHOpenFolderAndSelectItems}};
#[path="stats_location_model.rs"] mod model;

#[derive(Clone,PartialEq,Eq)]
pub struct ProcessLocation{pid:u32,birth:u64,path:String}
impl std::fmt::Debug for ProcessLocation{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("ProcessLocation(..)")}
}
impl ProcessLocation{
    pub(super) fn observed(pid:u32,birth:u64,path:&str)->Option<Self>{
        (pid>4&&birth!=0&&model::local_image(path)).then(||Self{pid,birth,path:path.to_owned()})
    }
}
struct Handle(HANDLE);
impl Drop for Handle{fn drop(&mut self){unsafe{let _=CloseHandle(self.0);}}}
struct Owner{words:Vec<usize>,session:u32}
impl Owner{
    fn read(process:HANDLE)->Option<Self>{unsafe{
        let mut h=HANDLE::default();OpenProcessToken(process,TOKEN_QUERY,&mut h).ok()?;let token=Handle(h);
        let mut bytes=0u32;let _=GetTokenInformation(token.0,TokenUser,None,0,&mut bytes);
        if !(size_of::<TOKEN_USER>() as u32..=16384).contains(&bytes){return None;}
        let mut words=vec![0usize;(bytes as usize).div_ceil(size_of::<usize>())];
        let mut received=0u32;
        GetTokenInformation(token.0,TokenUser,Some(words.as_mut_ptr().cast()),bytes,&mut received).ok()?;
        if !(size_of::<TOKEN_USER>()as u32..=bytes).contains(&received){return None;}
        let mut session=0u32; let mut n=0u32;
        GetTokenInformation(token.0,TokenSessionId,Some((&mut session as *mut u32).cast()),size_of::<u32>()as u32,&mut n).ok()?;
        if n!=size_of::<u32>()as u32||session==0{return None;}
        let owner=Self{words,session};
        let start=owner.words.as_ptr() as usize;
        let sid=owner.sid().0 as usize;
        let end=start.checked_add(received as usize)?;
        // A SID has an eight-byte prefix and up to 15 DWORD subauthorities.
        if sid<start.checked_add(size_of::<TOKEN_USER>())?||sid.checked_add(8)?>end{return None;}
        let count=*(owner.sid().0.cast::<u8>().add(1)) as usize;
        (count<=15&&sid.checked_add(8+count*4)?<=end&&IsValidSid(owner.sid()).as_bool()).then_some(owner)
    }}
    fn sid(&self)->PSID{unsafe{(*self.words.as_ptr().cast::<TOKEN_USER>()).User.Sid}}
}
fn same_owner(p:HANDLE)->bool{
    let (Some(a),Some(b))=(Owner::read(unsafe{GetCurrentProcess()}),Owner::read(p))else{return false;};
    a.session==b.session&&unsafe{EqualSid(a.sid(),b.sid()).is_ok()}
}
fn current(p:HANDLE,target:&ProcessLocation)->Option<()>{unsafe{
    if WaitForSingleObject(p,0)!=WAIT_TIMEOUT{return None;}
    let (mut birth,mut exit,mut kernel,mut user)=Default::default();
    GetProcessTimes(p,&mut birth,&mut exit,&mut kernel,&mut user).ok()?;
    let born=(u64::from(birth.dwHighDateTime)<<32)|u64::from(birth.dwLowDateTime);
    let mut name=[0u16;1024];let mut len=name.len() as u32;
    QueryFullProcessImageNameW(p,PROCESS_NAME_WIN32,PWSTR(name.as_mut_ptr()),&mut len).ok()?;
    let image=String::from_utf16(name.get(..len as usize)?).ok()?;
    (model::same_sample(target.pid,target.birth,&target.path,(GetProcessId(p),born,&image))
        &&WaitForSingleObject(p,0)==WAIT_TIMEOUT).then_some(())
}}
fn exact_file(f:&File,path:&Path,dir:bool)->Option<()>{
    let m=f.metadata().ok()?;
    if m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0 || if dir{!m.is_dir()}else{!m.is_file()}{return None;}
    let h=HANDLE(f.as_raw_handle()as _);
    // Compare the actual normalized handle path, not a second path lookup.
    let mut name=[0u16;264];
    let len=unsafe{GetFinalPathNameByHandleW(h,&mut name,Default::default())}as usize;
    if len==0||len>=name.len(){return None;}
    let actual=String::from_utf16(&name[..len]).ok()?;
    if actual.strip_prefix(r"\\?\")?!=path.to_str()?{return None;}
    if !dir{
        let mut info=BY_HANDLE_FILE_INFORMATION::default();
        unsafe{GetFileInformationByHandle(h,&mut info).ok()?;}
        if info.nNumberOfLinks!=1{return None;}
    }
    Some(())
}
fn hold(path:&Path,dir:bool)->Option<File>{
    let f=OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0).share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0|if dir{FILE_FLAG_BACKUP_SEMANTICS.0}else{0}).open(path).ok()?;
    exact_file(&f,path,dir)?;Some(f)
}
struct Item(*const ITEMIDLIST);
impl Drop for Item{fn drop(&mut self){unsafe{ILFree(Some(self.0));}}}
impl Item{
    fn exact_image(path:&str)->Option<Self>{unsafe{
        let item=ILCreateFromPathW(&HSTRING::from(path));
        if item.is_null(){return None;}
        let item=Self(item);
        let mut name=[0u16;260];
        if !SHGetPathFromIDListW(item.0,&mut name).as_bool(){return None;}
        let end=name.iter().position(|&n|n==0)?;
        (String::from_utf16(&name[..end]).ok()?==path).then_some(item)
    }}
}
/// Called only on an explicit STA worker. Authorize the same native view and
/// held primary process twice, before metadata and the sole folder dispatch.
pub fn open_location(target:&ProcessLocation,authorized:impl Fn()->bool)->bool{
    (||->Option<bool>{
        if !authorized()||!crate::elevated_input::medium_process()||!model::local_image(&target.path){return None;}
        let p=Handle(unsafe{OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION|PROCESS_SYNCHRONIZE,false,target.pid).ok()?});
        if !same_owner(p.0)||!authorized(){return None;}
        current(p.0,target)?;
        let root=[u16::from(target.path.as_bytes()[0]),b':' as u16,b'\\' as u16,0];
        if unsafe{GetDriveTypeW(PCWSTR(root.as_ptr()))}!=3{return None;}
        let path=Path::new(&target.path);let parent=path.parent()?;
        let mut folders=parent.ancestors().filter(|p|p.is_absolute()).collect::<Vec<_>>();folders.reverse();
        let mut held=Vec::new();
        for dir in folders {if !authorized(){return None;}held.push((dir,hold(dir,true)?));}
        if held.is_empty()||!authorized(){return None;}
        let image=hold(path,false)?;
        if !authorized(){return None;}
        let item=Item::exact_image(&target.path)?;
        for (dir,file) in &held{if !authorized(){return None;}exact_file(file,dir,true)?;}
        exact_file(&image,path,false)?;
        if !authorized()||!crate::elevated_input::medium_process()||!same_owner(p.0){return None;}
        current(p.0,target)?;
        if !authorized(){return None;}
        // Zero relative selections with a fully qualified file-system item
        // opens its verified parent in Explorer and selects that item. No
        // executable invocation, argument string or generic shell verb.
        // https://learn.microsoft.com/windows/win32/api/shlobj_core/nf-shlobj_core-shopenfolderandselectitems
        Some(unsafe{SHOpenFolderAndSelectItems(item.0,None,0).is_ok()})
    })().unwrap_or(false)
}
