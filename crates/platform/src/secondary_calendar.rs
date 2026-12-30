//! Optional read-only labels from Windows ICU. Microsoft documents the
//! combined System32 icu.dll since Win10 1903; dynamic loading permits older
//! or incomplete systems to retain the original Gregorian-only grid.
//! Exact ICU calendar type is checked before any label can be shown.
//! API references: https://learn.microsoft.com/en-us/windows/win32/intl/international-components-for-unicode--icu-
//! https://unicode-org.github.io/icu-docs/apidoc/released/icu4c/udat_8h.html
//! https://unicode-org.github.io/icu-docs/apidoc/released/icu4c/ucal_8h.html
use smooth_core::{date::Date,secondary_calendar::{self,DayLabel,SecondaryCalendar}};
use std::{cell::RefCell,ffi::{c_void,CStr,CString},rc::Rc,sync::OnceLock};
use windows::core::{s,w};
use windows::Win32::{Foundation::FreeLibrary,System::LibraryLoader::{GetProcAddress,LoadLibraryExW,LOAD_LIBRARY_SEARCH_SYSTEM32}};

type Handle=*mut c_void;
type Open=unsafe extern "C" fn(i32,i32,*const i8,*const u16,i32,*const u16,i32,*mut i32)->Handle;
type Format=unsafe extern "C" fn(*const c_void,f64,*mut u16,i32,*mut c_void,*mut i32)->i32;
type GetCalendar=unsafe extern "C" fn(*const c_void)->*const c_void;
type GetType=unsafe extern "C" fn(*const c_void,*mut i32)->*const i8;
type Close=unsafe extern "C" fn(Handle);
struct Icu{open:Open,format:Format,get_calendar:GetCalendar,get_type:GetType,close:Close}
fn icu()->Option<&'static Icu>{
    static ICU:OnceLock<Option<Icu>>=OnceLock::new();
    ICU.get_or_init(||unsafe{
        let module=LoadLibraryExW(w!("icu.dll"),None,LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        type Any=unsafe extern "system" fn()->isize;
        let api=(||Some(Icu{
            open:std::mem::transmute::<Any,Open>(GetProcAddress(module,s!("udat_open"))?),
            format:std::mem::transmute::<Any,Format>(GetProcAddress(module,s!("udat_format"))?),
            get_calendar:std::mem::transmute::<Any,GetCalendar>(GetProcAddress(module,s!("udat_getCalendar"))?),
            get_type:std::mem::transmute::<Any,GetType>(GetProcAddress(module,s!("ucal_getType"))?),
            close:std::mem::transmute::<Any,Close>(GetProcAddress(module,s!("udat_close"))?),
        }))();
        if api.is_none(){let _=FreeLibrary(module);}
        // Successful module reference stays for the process lifetime, making
        // these static function pointers valid; every formatter is closed.
        api
    }).as_ref()
}
struct Formatter(&'static Icu,Handle);
impl Formatter{
    fn new(mode:SecondaryCalendar,tag:&str)->Option<Self>{
        // Validate the fixed calendar and explicit language before any DLL access.
        let locale=CString::new(mode.locale(tag)?).ok()?;
        let api=icu()?;
        let zone:Vec<u16>="UTC".encode_utf16().collect();
        let pattern:Vec<u16>=secondary_calendar::PATTERN.encode_utf16().collect();
        let mut status=0;
        const PATTERN:i32=-2; // UDAT_PATTERN, independent of OS user style.
        let handle=unsafe{(api.open)(PATTERN,PATTERN,locale.as_ptr(),zone.as_ptr(),zone.len() as i32,pattern.as_ptr(),pattern.len() as i32,&mut status)};
        if handle.is_null(){return None;}
        let formatter=Self(api,handle);
        if status>0{return None;}
        let calendar=unsafe{(api.get_calendar)(handle)};
        if calendar.is_null(){return None;}
        status=0;
        let actual=unsafe{(api.get_type)(calendar,&mut status)};
        if actual.is_null()||status>0{return None;}
        let actual=unsafe{CStr::from_ptr(actual)}.to_str().ok()?;
        mode.accepts(actual).then_some(formatter)
    }
    fn day(&self,day:Date)->Option<DayLabel>{
        let noon=secondary_calendar::utc_noon_ms(day)?;
        let (mut text,mut status)=([0u16;128],0);
        let n=unsafe{(self.0.format)(self.1,noon,text.as_mut_ptr(),text.len() as i32,std::ptr::null_mut(),&mut status)};
        if status>0||n<=0{return None;}
        let raw=String::from_utf16(text.get(..usize::try_from(n).ok()?)?).ok()?;
        DayLabel::read(&raw)
    }
}
impl Drop for Formatter{fn drop(&mut self){unsafe{(self.0.close)(self.1);}}}

/// Bounded by one visible grid and exact chosen language/calendar/date range.
/// No worker/timer/feed, profile or current-time access, and no default read.
struct Cached{mode:SecondaryCalendar,tag:&'static str,first:Date,count:usize,labels:Option<Rc<Vec<DayLabel>>>}
pub fn labels(mode:SecondaryCalendar,tag:&'static str,first:Date,count:usize)->Option<Rc<Vec<DayLabel>>>{
    if mode.is_default(){return None;}
    thread_local!(static LAST:RefCell<Option<Cached>>=const{RefCell::new(None)});
    if let Some(found)=LAST.with_borrow(|slot|slot.as_ref().filter(|c|c.mode==mode&&c.tag==tag&&c.first==first&&c.count==count).map(|c|c.labels.clone())){return found;}
    let mut formatter=None;
    // convert_grid proves the complete bounded Gregorian range before the
    // first callback. A failed/missing or malformed label hides all of them.
    let result=secondary_calendar::convert_grid(mode,first,count,|d|{
        if formatter.is_none(){formatter=Some(Formatter::new(mode,tag)?);}
        formatter.as_ref()?.day(d)
    }).map(Rc::new);
    LAST.with_borrow_mut(|slot|*slot=Some(Cached{mode,tag,first,count,labels:result.clone()}));
    result
}

/// Bounded actual month projection; use the existing exact System32 ICU
/// formatter, never the system default or a hard-coded calendar conversion.
struct CachedMonth{
    mode:SecondaryCalendar,tag:&'static str,day:Date,monday:bool,
    grid:Option<Rc<secondary_calendar::MonthGrid>>,
}
pub fn month(mode:SecondaryCalendar,tag:&'static str,day:Date,monday:bool)->Option<Rc<secondary_calendar::MonthGrid>>{
    if mode.is_default(){return None;}
    thread_local!(static LAST:RefCell<Option<CachedMonth>>=const{RefCell::new(None)});
    if let Some(found)=LAST.with_borrow(|slot|slot.as_ref().filter(|c|
        c.mode==mode&&c.tag==tag&&c.monday==monday
        &&c.grid.as_ref().map_or(c.day==day,|g|g.contains(day))).map(|c|c.grid.clone())) {return found;}
    let mut formatter=None;
    let grid=secondary_calendar::project_month(mode,day,monday,|d|{
        if formatter.is_none(){formatter=Some(Formatter::new(mode,tag)?);}
        formatter.as_ref()?.day(d)
    }).map(Rc::new);
    LAST.with_borrow_mut(|slot|*slot=Some(CachedMonth{mode,tag,day,monday,grid:grid.clone()}));
    grid
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn system_icu_projects_actual_persian_hebrew_leap_and_umm_al_qura_months() {
        use SecondaryCalendar::*;
        for tag in ["en-US","ru-RU","pl-PL"] {
            for (mode,day,first,next) in [
                (Persian,Date::new(2025,3,21),Date::new(2025,3,21),Some(Date::new(2025,4,21))),
                (Hebrew,Date::new(2024,3,24),Date::new(2024,3,11),None),
                (Islamic,Date::new(2025,3,1),Date::new(2025,3,1),Some(Date::new(2025,3,30))),
            ] {
                let grid=month(mode,tag,day,true).expect("exact System32 ICU alternate month");
                assert!(grid.contains(day));
                assert_eq!(grid.cells().iter().find(|c|c.in_month).map(|c|c.date),Some(first));
                assert_eq!(grid.first().weekday(),0);
                assert!(grid.cells().windows(2).all(|p|p[0].date.add(1)==p[1].date));
                assert!(Rc::ptr_eq(&month(mode,tag,day.add(1),true).unwrap(),&grid));
                if let Some(next)=next{
                    assert_eq!(grid.adjacent(day,true),Some(next));
                }
                if mode==Hebrew&&tag=="en-US"{assert!(grid.title().contains("Adar II"));}
            }
        }
        assert!(month(Off,"en-US",Date::new(2025,3,21),true).is_none());
        assert!(month(Islamic,"en-US",Date::new(2050,12,31),true).is_none());
    }

    #[test]
    fn system_icu_exact_calendar_types_and_known_civil_dates(){
        use SecondaryCalendar::*;
        // Known modern dates from the upstream 0.7.1 fixture and independent
        // ICU reference samples. Don't require a particular CLDR spelling of
        // an abbreviated month or a particular user's OS calendar setting.
        for (of,known) in [
            (Persian,[(2025,3,20,"30","1403"),(2025,3,21,"1","1404"),(2026,5,14,"24","1405")]),
            (Hebrew,[(2024,10,3,"1","5785"),(2024,4,23,"15","5784"),(2026,5,14,"27","5786")]),
            (Islamic,[(2025,3,1,"1","1446"),(2025,3,30,"1","1446"),(2026,5,14,"27","1447")]),
        ]{
            for tag in ["en-US","ru-RU","pl-PL"]{
                let format=Formatter::new(of,tag).expect("Win10 22H2/11 System32 ICU exact calendar support");
                for (y,m,d,number,year) in known{
                    let label=format.day(Date::new(y,m,d)).expect("complete valid civil label");
                    assert_eq!(label.number,number,"{of:?} {tag} {y}-{m}-{d}");
                    assert!(label.full.ends_with(year),"{of:?} {tag} {}",label.full);
                }
            }
        }
        let leap=Formatter::new(Hebrew,"en-US").unwrap().day(Date::new(2024,3,24)).unwrap();
        assert_eq!(leap.number,"14");assert!(leap.full.contains("Adar II"),"{}",leap.full);
        assert!(Formatter::new(Off,"en-US").is_none());
        let first=Date::new(2026,5,11);
        let a=labels(Persian,"en-US",first,7).unwrap();let b=labels(Persian,"en-US",first,7).unwrap();assert!(Rc::ptr_eq(&a,&b));
        let c=labels(Hebrew,"en-US",first,7).unwrap();assert!(!Rc::ptr_eq(&c,&a));
        assert!(labels(Off,"en-US",first,7).is_none());assert!(labels(Islamic,"en-US",Date::new(2050,12,31),7).is_none());
    }
}
