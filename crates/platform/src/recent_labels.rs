//! A user explicitly requested one exact installed AUMID's Recent list.
//! Use the documented read-only Shell interface; never resolve paths, links,
//! read CustomDestinations, launch files, or change Windows tracking policy.
use crate::util::{reg_u32,take};
use smooth_core::recent_labels::{self,Read,Target};
use windows::core::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::Shell::{Common::IObjectArray,*};

/// Windows explicitly requires all application MRU displays to honor
/// REST_NORECENTDOCSHISTORY, even if the user's Start_TrackDocs is enabled.
/// Honor the separate Recent-menu ban, and any smaller administrator cap.
pub fn tracking_limit()->Option<usize>{
    let tracking=reg_u32(HKEY_CURRENT_USER,r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced","Start_TrackDocs");
    unsafe{recent_labels::label_limit(tracking,SHRestricted(REST_NORECENTDOCSHISTORY),
        SHRestricted(REST_NORECENTDOCSMENU),SHRestricted(REST_MaxRecentDocs))}
}
pub fn read(target:&Target,still_requested:impl Fn()->bool)->Read{
    if !still_requested(){return Read::Unavailable;}
    let Some(initial_limit)=tracking_limit()else{return Read::Disabled;};
    let labels=||->Result<Read>{unsafe{
        let list:IApplicationDocumentLists=CoCreateInstance(&ApplicationDocumentLists,None,CLSCTX_INPROC_SERVER)?;
        if !still_requested(){return Ok(Read::Unavailable);}
        list.SetAppID(&HSTRING::from(target.aumid()))?;
        if !still_requested(){return Ok(Read::Unavailable);}
        let Some(before_list)=tracking_limit()else{return Ok(Read::Disabled);};
        let mut limit=initial_limit.min(before_list);
        let all:IObjectArray=list.GetList(ADLT_RECENT,limit as u32)?;
        let Some(after_list)=tracking_limit()else{return Ok(Read::Disabled);};
        limit=limit.min(after_list);
        let mut names=vec![];
        for i in 0..all.GetCount()?.min(limit as u32){
            if !still_requested(){return Ok(Read::Unavailable);}
            let Some(current)=tracking_limit()else{return Ok(Read::Disabled);};
            limit=limit.min(current);if i>=limit as u32{break;}
            // An untrusted custom Shell link can contain target/argument
            // commands. Don't ask it for either; it is not an allowed row.
            if all.GetAt::<IShellLinkW>(i).is_ok(){continue;}
            if !still_requested(){return Ok(Read::Unavailable);}
            if let Ok(name)=all.GetAt::<IShellItem>(i).and_then(|item|item.GetDisplayName(SIGDN_NORMALDISPLAY)){
                let raw=take(name);
                if let Some(name)=recent_labels::label(&raw){names.push(name);}
            }
        }
        Ok(Read::labels(names).restricted(Some(limit)))
    }};
    let result=labels();
    if !still_requested(){return Read::Unavailable;}
    result.unwrap_or(Read::Unavailable).restricted(tracking_limit())
}
