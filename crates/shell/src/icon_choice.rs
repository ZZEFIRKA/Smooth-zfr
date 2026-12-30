//! Only the existing explicitly chosen app-icon surfaces use this resolver.
//! No new loader, URL, polling, filesystem probe or identity guessing.
fn drive_absolute(path:&str)->bool{
    let path=path.strip_prefix(r"\\?\").unwrap_or(path);let s=path.as_bytes();
    s.len()>3&&s[0].is_ascii_alphabetic()&&s[1]==b':'&&s[2]==b'\\'&&!path[3..].contains(':')
}
/// The FileOpenDialog's existing drive-absolute image file choices. Invalid
/// or nonlocal/special settings remain saved, but never start another fetch.
pub(crate) fn chosen_local_key(path:&str)->bool{
    path.len()<=32768&&!path.chars().any(char::is_control)&&drive_absolute(path)&&
        path.rsplit_once('.').is_some_and(|(_,ext)|["png","jpg","jpeg","ico","webp","bmp"].iter().any(|e|ext.eq_ignore_ascii_case(e)))
}
fn reserved_prefix(id:&str,prefix:&str)->bool{id.get(..prefix.len()).is_some_and(|v|v.eq_ignore_ascii_case(prefix))}
/// A selected-path failure is not authority to load an arbitrary internal
/// artwork/face/preview/cache key or external URL in the app's place.
fn native_app_key(id:&str)->bool{
    !id.is_empty()&&id.len()<=32768&&!id.chars().any(char::is_control)&&!id.contains("://")&&
        (!id.starts_with("\\\\")||drive_absolute(id))&&
        !["face:","account-photo:","big:","browser-icon:","spotify-current-art:","preview:","wall:","tray:","http:","https:","file:"].iter().any(|p|reserved_prefix(id,p))
}
/// Use the same exact native app id, not a path-derived letter or another
/// app with a similar name. A successful chosen icon avoids any own lookup.
/// The caller still uses the original State::icon authorization/cache/worker.
pub(crate) fn app_icon_with_choice<T>(id:&str,chosen:Option<&str>,mut resolve:impl FnMut(&str)->Option<T>)->Option<T>{
    let Some(path)=chosen else{return resolve(id);};
    if !native_app_key(id){return None;}
    if chosen_local_key(path){
        if let Some(icon)=resolve(path){return Some(icon);}
        if path==id{return None;}
    }
    resolve(id)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn original_exact_id_is_only_fallback_after_missing_choice(){
        let id="fixture.app!Launcher";let chosen=r"C:\Pictures\custom.PNG";let mut calls=vec![];
        let value=app_icon_with_choice(id,Some(chosen),|k|{calls.push(k.to_owned());(k==id).then_some(1)});
        assert_eq!(value,Some(1));assert_eq!(calls,[chosen,id]);
        calls.clear();let value=app_icon_with_choice(id,Some(chosen),|k|{calls.push(k.to_owned());Some(2)});
        assert_eq!(value,Some(2));assert_eq!(calls,[chosen]);
        calls.clear();let value=app_icon_with_choice(id,None,|k|{calls.push(k.to_owned());Some(3)});
        assert_eq!(value,Some(3));assert_eq!(calls,[id]);
    }
    #[test]
    fn invalid_choice_or_non_app_cache_key_does_not_expand_reads(){
        let chosen=r"C:\Pictures\custom.png";let id="fixture";let mut calls=vec![];
        for bad in ["https://i.scdn.co/image/a","face:private","wall:private","spotify-current-art:x",r"\\server\share\pic.png",r"C:\pictures\pic.exe",r"C:\pictures\p:alternate.png"]{
            calls.clear();assert_eq!(app_icon_with_choice(id,Some(bad),|k|{calls.push(k.to_owned());Some(1)}),Some(1));assert_eq!(calls,[id]);
        }
        for bad_id in ["https://i.scdn.co/image/a","FACE:private","spotify-current-art:x","tray:2",r"\\server\share\launcher.lnk"]{
            calls.clear();assert_eq!(app_icon_with_choice(bad_id,Some(chosen),|k|{calls.push(k.to_owned());Some(1)}),None);assert!(calls.is_empty());
        }
    }
    #[test]
    fn ordinary_unicode_extended_path_and_same_key_lookup(){
        assert!(chosen_local_key(r"C:\Картинки\иконка.ico"));assert!(chosen_local_key(r"\\?\C:\Pictures\photo.JpEg"));
        assert!(!chosen_local_key(r"relative.png"));assert!(!chosen_local_key("C:\\bad\n.png"));
        let id=r"D:\Pic\same.png";let mut calls=vec![];
        assert_eq!(app_icon_with_choice::<()>(id,Some(id),|k|{calls.push(k.to_owned());None}),None);assert_eq!(calls,[id]);
    }
}
