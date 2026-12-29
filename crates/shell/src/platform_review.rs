//! A platform review executable may render one synthetic Start image in a
//! freshly created scratch directory. It cannot open a real user profile,
//! take ownership of the shell or invoke installer/update commands.
use smooth_core::release::FLAVOR;
use std::path::{Path,PathBuf};
use std::fs::{File,OpenOptions};
use std::os::windows::{fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle,ffi::OsStringExt};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{self, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS,FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,FILE_SHARE_WRITE};

fn native_machines()->Option<(u16,u16)>{
    use windows::Win32::System::{SystemInformation::{IMAGE_FILE_MACHINE,IMAGE_FILE_MACHINE_UNKNOWN},
        Threading::{GetCurrentProcess,IsWow64Process2}};
    let mut process=IMAGE_FILE_MACHINE_UNKNOWN;
    let mut native=IMAGE_FILE_MACHINE::default();
    unsafe{IsWow64Process2(GetCurrentProcess(),&mut process,Some(&mut native)).ok()?;}
    Some((process.0,native.0))
}
pub(super) fn standard_native_x64()->bool{
    native_machines().is_some_and(|(process,native)|FLAVOR.native_standard_arch(process,native))
}
fn matching_native_os()->bool{
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let key=r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build=smooth_platform::util::reg_text(HKEY_LOCAL_MACHINE,key,"CurrentBuildNumber")
        .and_then(|v|v.parse::<u32>().ok()).unwrap_or(0);
    let client=smooth_platform::util::reg_text(HKEY_LOCAL_MACHINE,key,"InstallationType").as_deref()==Some("Client");
    native_machines().is_some_and(|(process,native)|FLAVOR.native_review_os(build,client,process,native))
}
fn absent(path:&Path)->bool{
    std::fs::symlink_metadata(path).is_err_and(|e|e.kind()==std::io::ErrorKind::NotFound)
}
fn scratch_name(path:&Path)->bool{
    path.file_name().and_then(|s|s.to_str()).and_then(|s|s.strip_prefix("smooth-platform-"))
        .is_some_and(|token|token.len()==32&&token.bytes().all(|b|b.is_ascii_hexdigit()))
}
fn local_drive(path:&Path)->Option<[u16;4]>{
    use std::path::{Component,Prefix};
    let mut parts=path.components();
    let Component::Prefix(prefix)=parts.next()? else{return None};
    let (Prefix::Disk(drive)|Prefix::VerbatimDisk(drive))=prefix.kind() else{return None};
    if parts.next()!=Some(Component::RootDir)||!drive.is_ascii_alphabetic(){return None;}
    if !parts.all(|part|matches!(part,Component::Normal(_))){return None;}
    Some([u16::from(drive),b':' as u16,b'\\' as u16,0])
}
fn fixed_directory_tree(path:&Path)->bool{
    let Some(drive)=local_drive(path) else{return false};
    if unsafe{FileSystem::GetDriveTypeW(windows::core::PCWSTR(drive.as_ptr()))}!=3{return false;}
    // Reject a redirected ancestor before querying any child (including a
    // remote target behind a junction). The retained handles below then
    // prove the canonical fixed-volume names before creating the output.
    let ancestors:Vec<_>=path.ancestors().filter(|p|p.is_absolute()).collect();
    ancestors.iter().rev().all(|p|std::fs::symlink_metadata(p).is_ok_and(|m|
        m.is_dir()&&m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0==0))
}
fn canonical_paths(profile:&Path,output:&Path,temp:&Path)->Option<(PathBuf,PathBuf)>{
    if local_drive(profile).is_none()||local_drive(output).is_none()||!fixed_directory_tree(temp){return None;}
    let scratch=profile.parent()?;
    if !scratch_name(scratch)||profile!=scratch.join("profile")||output!=scratch.join("start.png"){return None;}
    if !fixed_directory_tree(scratch)||!absent(profile)||!absent(output){return None;}
    let real_scratch=std::fs::canonicalize(scratch).ok()?;
    let real_temp=std::fs::canonicalize(temp).ok()?;
    (fixed_directory_tree(&real_temp)&&fixed_directory_tree(&real_scratch)&&
        real_scratch.parent()==Some(real_temp.as_path())&&scratch_name(&real_scratch)).then_some((real_temp,real_scratch))
}

#[derive(PartialEq,Eq)]
struct HeldPath { name:PathBuf,volume:u32,high:u32,low:u32 }
fn held(file:&File,directory:bool)->Option<HeldPath>{
    let meta=file.metadata().ok()?;
    if (if directory{!meta.is_dir()}else{!meta.is_file()})||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0{return None;}
    let handle=HANDLE(file.as_raw_handle() as _);
    let mut info=BY_HANDLE_FILE_INFORMATION::default();
    let mut name=vec![0u16;32768];
    let len=unsafe{
        FileSystem::GetFileInformationByHandle(handle,&mut info).ok()?;
        FileSystem::GetFinalPathNameByHandleW(handle,&mut name,Default::default()) as usize
    };
    if len==0||len>=name.len()||(!directory&&info.nNumberOfLinks!=1){return None;}
    Some(HeldPath{name:PathBuf::from(std::ffi::OsString::from_wide(&name[..len])),volume:info.dwVolumeSerialNumber,
        high:info.nFileIndexHigh,low:info.nFileIndexLow})
}
fn open_directory(path:&Path,shared_write:bool)->Option<File>{
    let share=FILE_SHARE_READ.0|if shared_write{FILE_SHARE_WRITE.0}else{0};
    OpenOptions::new().read(true).share_mode(share)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0|FILE_FLAG_OPEN_REPARSE_POINT.0).open(path).ok()
}

/// Retain the canonical directory objects and the newly created exclusive
/// output until the in-memory PNG has been written. Never hand WIC a user
/// pathname to reopen or truncate. No existing file can become this writer.
pub(super) struct ReviewOutput {
    _temp:File,
    _scratch:File,
    pub(super) file:File,
}
fn reserve_output(profile:&Path,output:&Path,temp:&Path)->Option<ReviewOutput>{
    let (real_temp,real_scratch)=canonical_paths(profile,output,temp)?;
    // The global temp directory can still service other operations; only
    // delete/rename sharing is withheld. The fresh scratch also denies writes.
    let temp=open_directory(&real_temp,true)?;
    let temp_proof=held(&temp,true)?;
    if temp_proof.name!=real_temp{return None;}
    let scratch=open_directory(&real_scratch,false)?;
    let scratch_proof=held(&scratch,true)?;
    if scratch_proof.name!=real_scratch||scratch_proof.volume!=temp_proof.volume
        ||scratch_proof.name.parent()!=Some(temp_proof.name.as_path())||held(&temp,true).as_ref()!=Some(&temp_proof){return None;}
    let path=real_scratch.join("start.png");
    if !absent(&real_scratch.join("profile")){return None;}
    let file=OpenOptions::new().read(true).write(true).create_new(true).share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(&path).ok()?;
    let file_proof=held(&file,false)?;
    if file_proof.name!=path||file_proof.volume!=scratch_proof.volume
        ||held(&scratch,true).as_ref()!=Some(&scratch_proof)||held(&temp,true).as_ref()!=Some(&temp_proof){return None;}
    Some(ReviewOutput{_temp:temp,_scratch:scratch,file})
}
pub(super) fn synthetic_output(args:&[String])->Option<ReviewOutput>{
    if !FLAVOR.diagnostic_render(args,std::env::var("SMOOTH_TEST").as_deref()==Ok("1"))||!matching_native_os(){return None;}
    let profile=std::env::var_os("SMOOTH_HOME").map(PathBuf::from)?;
    reserve_output(&profile,Path::new(args.get(2)?),&std::env::temp_dir())
}
#[test]
fn smoke_only_accepts_absolute_disk_names(){
    for path in [r"C:\Temp",r"\\?\D:\Temp"]{assert!(local_drive(Path::new(path)).is_some());}
    for path in [r"C:Temp",r"\\server\share\Temp",r"\\?\UNC\server\share",r"\\.\C:\Temp",r"\Temp"]{
        assert!(local_drive(Path::new(path)).is_none(),"{path}");
    }
}
#[test]
fn smoke_paths_reject_other_profiles_existing_files_and_reused_output(){
    use std::io::Write;
    let temp=std::env::temp_dir();
    let root=temp.join(format!("smooth-platform-{:032x}",u128::from(std::process::id())<<64|u128::from(smooth_platform::util::now() as u64)));
    std::fs::create_dir(&root).expect("fresh synthetic review directory");
    let profile=root.join("profile");let output=root.join("start.png");
    assert!(canonical_paths(&profile,&output,&temp).is_some());
    assert!(reserve_output(&root.join("other-profile"),&output,&temp).is_none());
    assert!(reserve_output(&profile,&temp.join("start.png"),&temp).is_none());
    std::fs::write(&output,b"existing").unwrap();
    assert!(reserve_output(&profile,&output,&temp).is_none());
    assert_eq!(std::fs::read(&output).unwrap(),b"existing");
    std::fs::remove_file(&output).unwrap();
    std::fs::create_dir(&profile).unwrap();
    assert!(reserve_output(&profile,&output,&temp).is_none());
    std::fs::remove_dir(&profile).unwrap();
    let mut fresh=reserve_output(&profile,&output,&temp).expect("held canonical scratch and exclusive create-new output");
    assert!(reserve_output(&profile,&output,&temp).is_none());
    assert!(std::fs::rename(&root,root.with_extension("moved")).is_err());
    assert!(std::fs::OpenOptions::new().write(true).open(&output).is_err());
    fresh.file.write_all(b"synthetic new output").unwrap();
    drop(fresh);
    assert_eq!(std::fs::read(&output).unwrap(),b"synthetic new output");
    std::fs::remove_file(&output).unwrap();std::fs::remove_dir(&root).unwrap();
}
