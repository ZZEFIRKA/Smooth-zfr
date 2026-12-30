//! Strict literal DOS path for a measured process image. No normalization
//! of ambiguous separators, DOS devices, ADS or Win32 namespace aliases.
pub(super) fn local_image(path:&str)->bool{
    let b=path.as_bytes();
    if b.len()<8||b.len()>1024||path.encode_utf16().count()>=260||!b[0].is_ascii_alphabetic()||&b[1..3]!=b":\\"{return false;}
    let mut parts=path[3..].split('\\').peekable();
    let mut depth=0;
    while let Some(p)=parts.next(){
        depth+=1;
        if depth>64||p.is_empty()||p.ends_with(['.',' '])||p.starts_with(' ')||p.contains(".{")||
            p.chars().any(|c|c.is_control()||matches!(c,'/'|':'|'"'|'<'|'>'|'|'|'?'|'*')){return false;}
        let stem=p.split('.').next().unwrap_or("").trim_end_matches(' ').to_ascii_uppercase();
        if matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$")
            || ["COM","LPT"].into_iter().any(|prefix|stem.strip_prefix(prefix)
                .is_some_and(|tail| matches!(tail,"0"|"1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"|"¹"|"²"|"³"))){return false;}
        if parts.peek().is_none(){
            return depth>=2 && p.rsplit_once('.').is_some_and(|(name,ext)|!name.is_empty()&&ext.eq_ignore_ascii_case("exe"));
        }
    }
    false
}
pub(super) fn same_sample(pid:u32,birth:u64,path:&str, observed:(u32,u64,&str))->bool{
    pid>4&&birth!=0&&(pid,birth,path)==observed
}
#[test]
fn rejects_namespace_aliases_and_non_literal_windows_paths(){
    for s in [r"C:\Apps\app.exe",r"d:\Program Files\Мой процесс.EXE"] {assert!(local_image(s));}
    for s in [r"C:\app.exe",r"C:\A\..\x.exe",r"C:\A\.\x.exe",r"C:\A\\x.exe",
        r"C:\A.\x.exe",r"C:\A \x.exe",r"C:\A\x.exe:evil",r"C:\A\x.dll",r"C:\A\COM¹.exe",
        r"C:\A\CON .exe",r"C:\A\NUL\x.exe",r"C:Apps\app.exe",r"C:\A/x.exe",r"\\server\share\app.exe",
        r"\\?\C:\A\app.exe",r"\\.\C:\A\app.exe",r"C:\A\x.exe ",r"C:\A\*.exe"]{assert!(!local_image(s),"{s}");}
}
#[test]
fn stale_pid_birth_or_path_cannot_substitute_an_image(){
    let p=r"C:\A\x.exe";
    assert!(same_sample(5,2,p,(5,2,p)));
    assert!(!same_sample(5,2,p,(5,3,p)));
    assert!(!same_sample(5,2,p,(6,2,p)));
    assert!(!same_sample(5,2,p,(5,2,r"C:\B\x.exe")));
    assert!(!same_sample(5,0,p,(5,0,p)));
}
