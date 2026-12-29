//! Fixed Windows tools for the opt-in local Win+X menu. No arbitrary path,
//! executable name, argument, shell verb, elevated helper or user input.
use std::path::PathBuf;
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW,GetSystemWindowsDirectoryW};

#[derive(Clone,Copy,Debug,Eq,PartialEq)]
#[repr(u8)]
pub enum Tool { Apps, Power, About, Network, Devices, Disks, Events, Tasks, Explorer, PowerShell }
impl Tool {
    pub const ALL:[Self;10]=[Self::Apps,Self::Power,Self::About,Self::Network,Self::Devices,Self::Disks,Self::Events,Self::Tasks,Self::Explorer,Self::PowerShell];
    pub fn label(self)->&'static str { match self {
        Self::Apps=>"Installed apps",Self::Power=>"Power and sleep",Self::About=>"About this PC",Self::Network=>"Network and internet",
        Self::Devices=>"Device Manager",Self::Disks=>"Disk Management",Self::Events=>"Event Viewer",Self::Tasks=>"Task Manager",
        Self::Explorer=>"File Explorer",Self::PowerShell=>"Windows PowerShell",
    } }
    fn command(self)->Command { match self {
        Self::Apps=>Command::Settings("ms-settings:appsfeatures"),Self::Power=>Command::Settings("ms-settings:powersleep"),
        Self::About=>Command::Settings("ms-settings:about"),Self::Network=>Command::Settings("ms-settings:network"),
        Self::Devices=>Command::Mmc("devmgmt.msc"),Self::Disks=>Command::Mmc("diskmgmt.msc"),Self::Events=>Command::Mmc("eventvwr.msc"),
        Self::Tasks=>Command::System("Taskmgr.exe"),Self::Explorer=>Command::Windows("explorer.exe"),
        Self::PowerShell=>Command::System(r"WindowsPowerShell\v1.0\powershell.exe"),
    } }
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
enum Command { Settings(&'static str), System(&'static str), Windows(&'static str), Mmc(&'static str) }
fn directory(windows:bool)->Option<PathBuf>{
    let mut buffer=[0u16;32768];
    let n=unsafe{if windows{GetSystemWindowsDirectoryW(Some(&mut buffer))}else{GetSystemDirectoryW(Some(&mut buffer))}} as usize;
    if n==0||n>=buffer.len(){return None;}
    let path=PathBuf::from(String::from_utf16(&buffer[..n]).ok()?);
    path.is_absolute().then_some(path)
}
fn file(windows:bool,name:&str)->Option<String>{
    let path=directory(windows)?.join(name);
    path.is_file().then(||path.to_str().map(str::to_owned)).flatten()
}
fn launch(tool:Tool)->Option<(String,String)>{
    let command=tool.command();
    Some(match command {
        Command::Settings(uri)=>(uri.into(),String::new()),
        Command::System(name)=>(file(false,name)?,String::new()),
        Command::Windows(name)=>(file(true,name)?,String::new()),
        Command::Mmc(name)=>{
            let document=file(false,name)?;
            // Fixed console file in the actual system directory, never a
            // document association or an untrusted search-path executable.
            (file(false,"mmc.exe")?,format!("\"{document}\""))
        }
    })
}
/// Windows components not present on this installation are not menu items.
pub fn available(tool:Tool)->bool {
    // Avoid filesystem probing on every hover/keyboard/UIA repaint. A later
    // launch still independently resolves and checks the native component.
    static AVAILABLE:std::sync::OnceLock<[bool;10]>=std::sync::OnceLock::new();
    AVAILABLE.get_or_init(||Tool::ALL.map(|tool|launch(tool).is_some()))[tool as usize]
}
/// An explicit selection in the normal medium UI uses Windows' ordinary open
/// verb. The OS may ask for consent itself. Never request elevation here.
pub fn open(tool:Tool)->bool{
    if !crate::elevated_input::medium_process(){return false;}
    let Some((exe,args))=launch(tool)else{return false;};
    crate::util::run(&exe,&args,false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn allowlist_uses_only_fixed_windows_components(){
        assert_eq!(Tool::ALL.len(),10);
        assert_eq!(Tool::Devices.command(),Command::Mmc("devmgmt.msc"));
        assert_eq!(Tool::Disks.command(),Command::Mmc("diskmgmt.msc"));
        assert_eq!(Tool::Events.command(),Command::Mmc("eventvwr.msc"));
        assert_eq!(Tool::Tasks.command(),Command::System("Taskmgr.exe"));
        assert_eq!(Tool::Explorer.command(),Command::Windows("explorer.exe"));
        assert_eq!(Tool::PowerShell.command(),Command::System(r"WindowsPowerShell\v1.0\powershell.exe"));
        for tool in &Tool::ALL[..4]{assert!(matches!(tool.command(),Command::Settings(uri) if uri.starts_with("ms-settings:")&&!uri.contains(['?','&','\"',' '])));}
    }
}
