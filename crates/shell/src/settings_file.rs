//! User-chosen portable settings file. Native dialogs run on an isolated
//! STA; returned paths are never retained in state, logs, or the bundle.
use crate::jobs::{Link,Msg};
use smooth_core::settings_bundle::{Bundle,Changes,Preview,Selection,MAX_BYTES};
use smooth_core::config::Config;
use std::fs::{File,OpenOptions};
use std::io::Write;
use std::os::windows::{fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle};
use std::path::{Path,PathBuf};
use windows::core::{w,HRESULT,HSTRING,Interface};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::{*,Common::COMDLG_FILTERSPEC};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Op{Export,Choose,ResetAppearance,ToggleAppearance,ToggleLayout,TogglePreferences,Review,Apply,Discard,Undo}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Command{pub op:Op,pub stamp:u64}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Notice{Saved,Read,Invalid,Exists,Failed,Changed,Applied,NotSaved}
pub enum Request{Import,Export(Vec<u8>)}
pub enum Outcome{Imported(Bundle),Exported,Cancelled,Invalid,Exists,Failed}

/// All ephemeral. The file selection itself grants no permission to change
/// settings. A dismissed Settings page may retain only the unreviewed safe
/// draft; a new explicit review is required for a different scene/revision.
pub struct State{
    stamp:u64,
    revision:u64,
    pending:Option<u64>,
    pub loaded:Option<Bundle>,
    pub resetting:bool,
    selection:Selection,
    preview:Option<Preview>,
    undo:Option<Preview>,
    pub notice:Option<Notice>,
}
impl Default for State{
    fn default()->Self{Self{stamp:1,revision:1,pending:None,loaded:None,resetting:false,selection:Selection::ALL,preview:None,undo:None,notice:None}}
}
impl State{
    fn bump(&mut self){self.stamp=self.stamp.saturating_add(1);}
    pub fn revision(&self)->u64{self.revision}
    pub fn choosing(&self)->bool{self.pending.is_some()}
    pub fn command(&self,op:Op)->Command{Command{op,stamp:self.stamp}}
    pub fn available(&self,c:Command)->bool{
        c.stamp==self.stamp&&c.stamp!=u64::MAX&&self.revision!=u64::MAX&&self.pending.is_none()&&
            match c.op{
                Op::Export|Op::Choose|Op::ResetAppearance=>true,
                Op::ToggleAppearance|Op::ToggleLayout|Op::TogglePreferences=>{
                    !self.resetting&&self.loaded.as_ref().is_some_and(|b|Self::includes(b.selection(),c.op))
                }
                Op::Review=>self.loaded.is_some()&&self.preview.is_none()&&Self::some_selected(self.selection),
                Op::Apply=>self.preview.as_ref().is_some_and(|p|!p.changes().empty()),
                Op::Discard=>self.loaded.is_some()||self.preview.is_some(),
                Op::Undo=>self.undo.is_some(),
            }
    }
    pub fn configuration_changed(&mut self){
        self.revision=self.revision.saturating_add(1);
        self.retire_view();
    }
    pub fn retire_view(&mut self){
        self.bump();
        self.preview=None;self.undo=None;
    }
    pub fn begin(&mut self,cmd:Command)->Option<u64>{
        if !self.available(cmd)||!matches!(cmd.op,Op::Export|Op::Choose){return None;}
        self.bump();
        if self.stamp==u64::MAX{return None;}
        if cmd.op==Op::Choose {
            // The new explicit selection must not leave the previous file
            // armed if the dialog is cancelled or the new file is invalid.
            self.loaded=None;self.preview=None;self.undo=None;
            self.resetting=false;self.selection=Selection::ALL;
        }
        self.pending=Some(self.stamp);
        self.notice=None;
        Some(self.stamp)
    }
    pub fn picked(&mut self,ticket:u64,outcome:Outcome)->bool{
        if self.pending!=Some(ticket){return false;}
        self.pending=None;self.bump();
        self.notice=match outcome{
            Outcome::Imported(bundle)=>{
                self.resetting=false;self.selection=bundle.selection();self.loaded=Some(bundle);self.preview=None;Some(Notice::Read)
            }
            Outcome::Exported=>Some(Notice::Saved),
            Outcome::Cancelled=>None,
            Outcome::Invalid=>Some(Notice::Invalid),
            Outcome::Exists=>Some(Notice::Exists),
            Outcome::Failed=>Some(Notice::Failed),
        };
        true
    }
    fn includes(s:Selection,op:Op)->bool{match op{
        Op::ToggleAppearance=>s.appearance,Op::ToggleLayout=>s.layout,
        Op::TogglePreferences=>s.preferences,_=>false,
    }}
    fn some_selected(s:Selection)->bool{s.appearance||s.layout||s.preferences}
    pub fn selected_group(&self,op:Op)->Option<bool>{
        if self.resetting{return None;}
        self.loaded.as_ref().filter(|b|Self::includes(b.selection(),op))
            .map(|_|Self::includes(self.selection,op))
    }
    pub fn toggle_group(&mut self,cmd:Command){
        if !self.available(cmd){return;}
        let bit=match cmd.op{
            Op::ToggleAppearance=>&mut self.selection.appearance,
            Op::ToggleLayout=>&mut self.selection.layout,
            Op::TogglePreferences=>&mut self.selection.preferences,
            _=>return,
        };
        *bit=!*bit;self.preview=None;self.notice=None;self.bump();
    }
    /// Explicit Appearance Reset opens a *preview* of only the canonical
    /// SZ2 visual palette/effects. It is not a profile reset, theme deletion,
    /// or an imported file, and it cannot change the active font or geometry.
    pub fn preview_defaults(&mut self,cmd:Command,c:&Config){
        if !self.available(cmd)||cmd.op!=Op::ResetAppearance{return;}
        self.resetting=true;self.preview=None;self.undo=None;
        self.selection=Selection{appearance:true,layout:false,preferences:false};
        self.loaded=Bundle::capture(&Config::default(),self.selection).ok();
        self.preview=self.loaded.as_ref().and_then(|b|b.preview(c,self.revision).ok());
        self.notice=if self.preview.is_some(){None}else{Some(Notice::Invalid)};
        self.bump();
    }
    pub fn review(&mut self,cmd:Command,c:&Config){
        if !self.available(cmd)||cmd.op!=Op::Review{return;}
        self.preview=self.loaded.as_ref().and_then(|b|b.only(self.selection).ok())
            .and_then(|b|b.preview(c,self.revision).ok());
        self.notice=if self.preview.is_some(){None}else{Some(Notice::Invalid)};
        self.bump();
    }
    pub fn changes(&self)->Option<Changes>{self.preview.as_ref().map(Preview::changes)}
    pub fn omitted(&self)->usize{self.preview.as_ref().map_or(0,Preview::ignored_widgets)}
    pub fn undo_available(&self)->bool{self.undo.is_some()}
    pub fn discard(&mut self,cmd:Command){
        if self.available(cmd)&&cmd.op==Op::Discard{self.loaded=None;self.resetting=false;self.preview=None;self.notice=None;self.bump();}
    }
    pub fn take_plan(&mut self,cmd:Command)->Option<Preview>{
        if !self.available(cmd){return None;}
        let plan=match cmd.op{Op::Apply=>self.preview.take(),Op::Undo=>self.undo.take(),_=>None};
        if plan.is_some(){self.bump();}
        plan
    }
    pub fn finish_apply(&mut self,plan:Preview,c:&Config,saved:bool,undo:bool){
        self.loaded=None;self.resetting=false;self.preview=None;self.undo=None;self.bump();
        if saved{
            self.notice=Some(Notice::Applied);
            if !undo{self.undo=plan.inverse(c,self.revision);}
        }else{self.notice=Some(Notice::NotSaved);}
    }
    pub fn fail(&mut self,notice:Notice){self.notice=Some(notice);self.bump();}
}
pub fn export(c:&Config)->Option<Vec<u8>>{Bundle::capture(c,Selection::ALL).ok()?.encode().ok()}

/// Strict lexical policy before any filesystem call; rejects UNC, device
/// aliases, ADS, path traversal and ambiguous Win32 trailing characters.
fn local_json(raw:&str)->bool{
    let b=raw.as_bytes();
    if b.len()<8||raw.encode_utf16().count()>4096||!b[0].is_ascii_alphabetic()||b[1]!=b':'||b[2]!=b'\\'{return false;}
    let parts:Vec<_>=raw[3..].split('\\').collect();
    if parts.len()>128{return false;}
    let component=|name:&str|{
        let stem=name.split('.').next().unwrap_or("").trim_matches(' ').to_ascii_uppercase();
        let forbidden=matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CLOCK$"|"CONIN$"|"CONOUT$")
            ||["COM","LPT"].into_iter().any(|prefix|stem.strip_prefix(prefix).is_some_and(|s|
                s.chars().count()==1&&s.chars().next().is_some_and(|c|c.is_ascii_digit()||matches!(c,'¹'|'²'|'³'))));
        !name.is_empty()&&!name.ends_with(['.',' '])&&!forbidden
            &&!name.chars().any(|c|c.is_control()||matches!(c,'/'|':'|'*'|'?'|'"'|'<'|'>'|'|'))
    };
    parts.iter().all(|p|component(p))&&parts.last().is_some_and(|p|p.rsplit_once('.').is_some_and(|(stem,ext)|!stem.is_empty()&&ext.eq_ignore_ascii_case("json")))
}
fn exact_handle(f:&File,expected:&Path,directory:bool)->bool{
    let Ok(meta)=f.metadata()else{return false;};
    if meta.is_dir()!=directory||!directory&&!meta.is_file()||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0{return false;}
    unsafe{
        let h=HANDLE(f.as_raw_handle());
        if GetFileType(h)!=FILE_TYPE_DISK{return false;}
        let mut path=vec![0u16;32768];
        let n=GetFinalPathNameByHandleW(h,&mut path,GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0|VOLUME_NAME_DOS.0)) as usize;
        if n==0||n>=path.len(){return false;}
        let Ok(resolved)=String::from_utf16(&path[..n])else{return false;};
        let resolved=resolved.strip_prefix("\\\\?\\").unwrap_or(&resolved);
        expected.to_str().is_some_and(|name|name.eq_ignore_ascii_case(resolved))
    }
}
/// Hold ordinary fixed-drive ancestor directories without write/delete sharing
/// while the chosen file is opened/read/created. Never dereference a junction
/// or substitute a different path after the user chose it.
fn parents(raw:&str)->Option<Vec<File>>{
    if !local_json(raw){return None;}
    let root=&raw[..3];
    if unsafe{GetDriveTypeW(&HSTRING::from(root))}!=3{return None;}
    let mut name=PathBuf::from(root);
    let mut guards=vec![];
    let open=|name:&Path|{
        let f=OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0|FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(name).ok()?;
        exact_handle(&f,name,true).then_some(f)
    };
    // A drive letter may itself be a substituted directory; verify the
    // resolved root before creating/opening anything under it.
    guards.push(open(&name)?);
    let ancestors:Vec<_>=raw[3..].split('\\').collect();
    for piece in &ancestors[..ancestors.len()-1]{
        name.push(piece);
        guards.push(open(&name)?);
    }
    Some(guards)
}
fn selected(raw:&str,request:Request)->Outcome{
    let Some(_parents)=parents(raw)else{return Outcome::Invalid;};
    let path=Path::new(raw);
    match request{
        Request::Import=>{
            let Ok(file)=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)else{return Outcome::Failed;};
            if !exact_handle(&file,path,false){return Outcome::Invalid;}
            Bundle::decode_reader(file).map_or(Outcome::Invalid,Outcome::Imported)
        }
        Request::Export(bytes)=>{
            // A new user-selected filename only; never replace any existing
            // profile, symlink, backup, unrelated document or prior export.
            if bytes.len()>MAX_BYTES{return Outcome::Invalid;}
            let mut file=match OpenOptions::new().write(true).create_new(true).share_mode(FILE_SHARE_READ.0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path){
                Ok(f)=>f,Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>return Outcome::Exists,
                Err(_)=>return Outcome::Failed,
            };
            if !exact_handle(&file,path,false){return Outcome::Invalid;}
            if file.write_all(&bytes).and_then(|_|file.sync_all()).is_err(){return Outcome::Failed;}
            Outcome::Exported
        }
    }
}
pub fn choose(link:&Link,owner:isize,ticket:u64,request:Request){
    let send=link.clone();
    if std::thread::Builder::new().name("Portable settings file".into()).spawn(move||{
        let chosen=dialog(owner,&request);
        let outcome=match chosen{Ok(Some(path))=>selected(&path,request),Ok(None)=>Outcome::Cancelled,Err(_)=>Outcome::Failed};
        send.send(Msg::PortableSettingsPicked(ticket,outcome));
    }).is_err(){link.send(Msg::PortableSettingsPicked(ticket,Outcome::Failed));}
}
fn dialog(owner:isize,request:&Request)->windows::core::Result<Option<String>>{
    unsafe{
        CoInitializeEx(None,COINIT_APARTMENTTHREADED|COINIT_DISABLE_OLE1DDE).ok()?;
        struct Apartment;
        impl Drop for Apartment{fn drop(&mut self){unsafe{CoUninitialize();}}}
        let _apartment=Apartment;
        let owner=crate::headsetcontrol::picker_owner(owner)
            .ok_or_else(||windows::core::Error::from_hresult(HRESULT::from_win32(1400)))?;
        let importing=matches!(request,Request::Import);
        let d:IFileDialog=if importing{
            let d:IFileOpenDialog=CoCreateInstance(&FileOpenDialog,None,CLSCTX_INPROC_SERVER)?;
            d.cast()?
        }else{
            let d:IFileSaveDialog=CoCreateInstance(&FileSaveDialog,None,CLSCTX_INPROC_SERVER)?;
            d.SetDefaultExtension(w!("json"))?;
            d.SetFileName(w!("Smooth-zfr-settings.json"))?;
            d.cast()?
        };
        let mut flags=d.GetOptions()?|FOS_FORCEFILESYSTEM|FOS_PATHMUSTEXIST|FOS_NOCHANGEDIR|FOS_NODEREFERENCELINKS|FOS_DONTADDTORECENT;
        if importing{flags|=FOS_FILEMUSTEXIST;}
        // The user cannot grant overwrite through a second shell dialog:
        // the program's create-new policy is unconditional.
        if !importing{flags.0&=!FOS_OVERWRITEPROMPT.0;}
        d.SetOptions(flags)?;
        d.SetTitle(&HSTRING::from(smooth_core::i18n::tr(if importing{"Choose portable settings file"}else{"Save portable settings as a new file"})))?;
        d.SetFileTypes(&[COMDLG_FILTERSPEC{pszName:w!("Smooth-zfr settings (.json)"),pszSpec:w!("*.json")}])?;
        if let Err(e)=d.Show(Some(owner)){
            if e.code()==HRESULT::from_win32(1223){return Ok(None);}
            return Err(e);
        }
        Ok(Some(smooth_platform::util::take(d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?)))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn lexical_file_policy_rejects_remote_aliases_devices_and_ads(){
        for raw in [r"C:\Users\ZFR\my layout.json",r"D:\Локальные настройки.json"]{assert!(local_json(raw),"{raw}");}
        for raw in [r"\\server\share\bundle.json",r"\\?\C:\bundle.json",r"Z:bundle.json",
            r"C:\a\..\bundle.json",r"C:\bundle.json:secret",r"C:\NUL.json",r"C:\NUL .json",r"C:\COM1.json",r"C:\LPT¹.json",
            r"C:\a.\bundle.json",r"C:\a \bundle.json",r"C:\bundle.exe",r"C:/bundle.json",
            "C:\\bad\nbundle.json"]{assert!(!local_json(raw),"{raw}");}
    }
    #[test]
    fn selected_file_never_applies_and_old_callback_or_view_cannot_reuse_a_preview(){
        let mut state=State::default();
        let c=Config::default();
        let mut imported=c.clone();imported.general.clock_seconds=true;
        let bytes=Bundle::capture(&imported,Selection::ALL).unwrap();
        let command=state.command(Op::Choose);
        let ticket=state.begin(command).unwrap();
        assert!(!state.available(command));
        state.retire_view();
        assert!(state.picked(ticket,Outcome::Imported(bytes.clone())));
        assert!(state.changes().is_none());
        assert!(!state.picked(ticket,Outcome::Imported(bytes)));
        state.review(state.command(Op::Review),&c);
        assert!(state.changes().is_some());
        let old=state.command(Op::Apply);
        state.retire_view();
        assert!(!state.available(old));assert!(state.loaded.is_some()&&state.changes().is_none());
        state.review(state.command(Op::Review),&c);
        let old=state.command(Op::Apply);state.configuration_changed();
        assert!(!state.available(old));
    }
    #[test]
    fn new_file_choice_retires_old_preview_and_selection_requires_review_again(){
        let mut state=State::default();let c=Config::default();
        let mut changed=c.clone();changed.general.clock_seconds=!c.general.clock_seconds;
        let bundle=Bundle::capture(&changed,Selection::ALL).unwrap();
        let ticket=state.begin(state.command(Op::Choose)).unwrap();
        assert!(state.picked(ticket,Outcome::Imported(bundle)));
        state.review(state.command(Op::Review),&c);
        let old=state.command(Op::Apply);assert!(state.available(old));
        state.toggle_group(state.command(Op::TogglePreferences));
        assert!(!state.available(old));assert!(state.changes().is_none());
        state.review(state.command(Op::Review),&c);
        assert!(state.changes().unwrap().empty());
        let ticket=state.begin(state.command(Op::Choose)).unwrap();
        assert!(state.picked(ticket,Outcome::Invalid));
        assert!(state.loaded.is_none());assert!(state.changes().is_none());
        assert!(!state.available(state.command(Op::Review)));
    }
    #[test]
    fn authorized_preview_and_saved_result_have_exact_single_undo(){
        let original=Config::default();let mut changed=original.clone();
        changed.general.clock_seconds=!original.general.clock_seconds;
        let bundle=Bundle::capture(&changed,Selection::ALL).unwrap();
        let mut state=State::default();
        let ticket=state.begin(state.command(Op::Choose)).unwrap();
        state.picked(ticket,Outcome::Imported(bundle));
        state.review(state.command(Op::Review),&original);
        let mut live=original.clone();
        let revision=state.revision();
        let plan=state.take_plan(state.command(Op::Apply)).unwrap();
        assert!(plan.apply(&mut live,revision));assert_eq!(live,changed);
        state.configuration_changed();
        state.finish_apply(plan,&live,true,false);
        assert!(state.undo_available());
        let revision=state.revision();
        let plan=state.take_plan(state.command(Op::Undo)).unwrap();
        assert!(plan.apply(&mut live,revision));assert_eq!(live,original);
        state.configuration_changed();
        state.finish_apply(plan,&live,true,true);
        assert!(!state.undo_available());
    }

    #[test]
    fn default_appearance_preview_never_resets_font_layout_or_other_preferences(){
        let mut original=Config::default();
        smooth_core::config::Appearance::preset(5).apply(&mut original);
        original.look.font="local font".into();original.bar.edge_offset=12;
        original.bar.start_pins=Some(vec!["private start pin".into()]);
        original.general.clock_seconds=true;
        let mut live=original.clone();let mut state=State::default();
        state.preview_defaults(state.command(Op::ResetAppearance),&live);
        assert_eq!(live,original);assert!(state.resetting);
        let changes=state.changes().unwrap();
        assert!(changes.appearance.is_some());
        assert!(changes.layout.is_none());assert!(changes.preferences.is_none());
        let revision=state.revision();
        let plan=state.take_plan(state.command(Op::Apply)).unwrap();
        assert!(plan.apply(&mut live,revision));
        assert_eq!(live.look.font,original.look.font);
        assert_eq!(live.bar.edge_offset,original.bar.edge_offset);
        assert_eq!(live.bar.start_pins,original.bar.start_pins);
        assert_eq!(live.general,original.general);
        state.configuration_changed();
        state.finish_apply(plan,&live,true,false);
        let revision=state.revision();
        assert!(state.take_plan(state.command(Op::Undo)).unwrap().apply(&mut live,revision));
        assert_eq!(live,original);
    }

}
