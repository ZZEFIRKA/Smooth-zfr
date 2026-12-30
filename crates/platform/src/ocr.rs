//! An explicitly chosen, bounded local clipboard picture. Adapted from
//! fursonek/smooth v0.7.1 OCR (GPL-3.0); no vault migration or auto-copy.
use std::fs::{File,OpenOptions};
use std::io::Read;
use std::os::windows::{ffi::OsStringExt,fs::{MetadataExt,OpenOptionsExt},io::AsRawHandle};
use std::path::{Component,Path,PathBuf,Prefix};
use smooth_core::image_ocr::{self,Outcome,Target};
use windows::core::*;
use windows::Graphics::Imaging::{BitmapAlphaMode,BitmapPixelFormat,SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{self as fs, FILE_ATTRIBUTE_REPARSE_POINT,FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT,FILE_SHARE_READ,FILE_SHARE_WRITE};

fn local_name(path:&Path)->Option<String>{
    let mut parts=path.components();
    let Component::Prefix(prefix)=parts.next()? else{return None;};
    let drive=match prefix.kind(){Prefix::Disk(d)|Prefix::VerbatimDisk(d)=>d,_=>return None};
    if parts.next()!=Some(Component::RootDir){return None;}
    let mut text=format!("{}:\\",drive.to_ascii_uppercase() as char);
    for part in parts {
        let Component::Normal(part)=part else{return None;};let part=part.to_str()?;
        if part.is_empty()||part.ends_with(['.',' '])||part.contains([':','\\','/']) {return None;}
        if !text.ends_with('\\'){text.push('\\');}text.push_str(part);
    }
    Some(text)
}

fn exact_local_file(file:&File,path:&Path,directory:bool)->Option<()>{
    let meta=file.metadata().ok()?;
    if (if directory{!meta.is_dir()}else{!meta.is_file()})||meta.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT.0!=0 {return None;}
    let handle=HANDLE(file.as_raw_handle() as _);
    let mut info=fs::BY_HANDLE_FILE_INFORMATION::default();
    let mut name=vec![0u16;32768];
    let n=unsafe{
        fs::GetFileInformationByHandle(handle,&mut info).ok()?;
        fs::GetFinalPathNameByHandleW(handle,&mut name,Default::default()) as usize
    };
    if (!directory&&info.nNumberOfLinks!=1)||n==0||n>=name.len(){return None;}
    let found=PathBuf::from(std::ffi::OsString::from_wide(&name[..n]));
    (local_name(&found)?.eq_ignore_ascii_case(&local_name(path)?)).then_some(())
}

fn read_owned(root:&Path,target:&Target,authorized:&impl Fn()->bool)->Option<crate::image::Pixels>{
    if !authorized() || image_ocr::owned_hash(root,target.path())!=Some(target.hash) {return None;}
    let name=local_name(root)?;
    let drive=[name.as_bytes()[0] as u16,b':' as u16,b'\\' as u16,0];
    if unsafe{fs::GetDriveTypeW(PCWSTR(drive.as_ptr()))}!=3{return None;}
    // Open each ancestor in order, without following reparse points. Keep
    // delete-denying handles until the exact file bytes are consumed.
    let parents:Vec<_>=target.path().parent()?.ancestors().collect();
    let mut held=Vec::new();
    for parent in parents.into_iter().rev().filter(|p| p.is_absolute()){
        if !authorized(){return None;}
        let dir=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0|FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0|FILE_FLAG_OPEN_REPARSE_POINT.0).open(parent).ok()?;
        exact_local_file(&dir,parent,true)?;held.push(dir);
    }
    if !authorized(){return None;}
    let mut file=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(target.path()).ok()?;
    exact_local_file(&file,target.path(),false)?;
    if file.metadata().ok()?.len()!=target.bytes || target.bytes>image_ocr::MAX_BYTES{return None;}
    let mut bytes=Vec::with_capacity(target.bytes as usize);
    let mut chunk=[0u8;8192];
    loop{
        if !authorized(){return None;}
        let limit=chunk.len().min((target.bytes as usize).checked_sub(bytes.len())?.saturating_add(1));
        let n=file.read(&mut chunk[..limit]).ok()?;
        if n==0{break;}
        if bytes.len().checked_add(n)?>target.bytes as usize{return None;}
        bytes.extend_from_slice(&chunk[..n]);
    }
    if !authorized()||!image_ocr::matching_png(target,&bytes){return None;}
    let pixels=crate::image::decode_bounded(&bytes,image_ocr::MAX_PIXELS).ok()?;
    // The existing store addressed the decoded premultiplied pixels, not
    // the pathname. If a stale PNG or a differing external image occupies
    // the same name, do not recognize it. Encoders that cannot round-trip
    // transparent pixels exactly are deliberately unsupported.
    if !authorized()||pixels.w!=target.w||pixels.h!=target.h||
        smooth_core::stash::picture_hash(pixels.w,pixels.h,&pixels.bgra)!=Some(target.hash){return None;}
    drop(held);Some(pixels)
}

fn engine()->Result<OcrEngine>{
    // Use only an already-installed language from the user's Windows
    // profile; no language-pack installation or external provider.
    OcrEngine::TryCreateFromUserProfileLanguages()
}

/// No new files or network requests. Called on a COM-initialized worker,
/// after the UI selected one exact owned image and asked to recognize it.
pub fn recognize(root:&Path,target:&Target,authorized:impl Fn()->bool)->Outcome{
    let attempt=|| -> Option<Outcome> {
        if !authorized(){return None;}
        let engine=engine().ok()?;
        let limit=OcrEngine::MaxImageDimension().ok()?;
        if limit==0||target.w.max(target.h)>limit||!authorized(){return None;}
        let picture=read_owned(root,target,&authorized)?;
        let writer=DataWriter::new().ok()?;
        writer.WriteBytes(&picture.bgra).ok()?;
        let buffer=writer.DetachBuffer().ok()?;
        let bitmap=SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buffer,BitmapPixelFormat::Bgra8,
            picture.w as i32,picture.h as i32,BitmapAlphaMode::Premultiplied).ok()?;
        if !authorized(){return None;}
        let op=engine.RecognizeAsync(&bitmap).ok()?;
        let result=op.join().ok()?;
        if !authorized(){return None;}
        let mut text=String::new();
        for line in result.Lines().ok()? {
            if !authorized(){return None;}
            let line=line.Text().ok()?.to_string();
            if text.len().checked_add(line.len())?.checked_add(1)?>image_ocr::MAX_TEXT_BYTES {
                return Some(Outcome::TooLong);
            }
            if !text.is_empty(){text.push('\n');} text.push_str(&line);
        }
        authorized().then(||image_ocr::accepted_text(&text))
    };
    attempt().unwrap_or(Outcome::Unavailable)
}

#[cfg(test)]
mod tests{
    use super::*;
    use smooth_core::stash::{Picture,StashItem,StashKind};
    /// A synthetic encoded image, never the owner's clipboard or profile.
    #[test]
    fn exact_png_snapshot_on_local_disk_only() {
        use windows::Win32::System::Com::{CoInitializeEx,COINIT_MULTITHREADED};
        unsafe{let _=CoInitializeEx(None,COINIT_MULTITHREADED);}
        // A Windows runner may give TEMP as a DOS short-name alias (e.g.
        // RUNNER~1). Production deliberately refuses aliases. The controlled
        // fixture must first choose the exact canonical fixed-volume path;
        // never relax read_owned's path proof just to make this fixture pass.
        let temp=std::fs::canonicalize(std::env::temp_dir()).expect("canonical synthetic local temp");
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root=temp.join(format!("smooth-ocr-fixture-{}-{nonce}",std::process::id()));
        std::fs::create_dir(&root).expect("new synthetic OCR directory");
        assert_eq!(local_name(&root),local_name(&std::fs::canonicalize(&root).unwrap()),"synthetic canonical root spelling");
        let pixels=crate::image::Pixels{w:2,h:2,bgra:vec![0,20,255,255,255,20,0,255,80,40,120,255,70,80,10,255]};
        let hash=smooth_core::stash::picture_hash(2,2,&pixels.bgra).unwrap();
        let data=crate::image::png_bytes(&pixels,4096).unwrap();
        let p=smooth_core::stash::store_prepared_picture(&root,hash,"synthetic.png",&data).unwrap();
        let item=StashItem{id:1,at:1,pinned:false,kind:StashKind::Image(p.to_string_lossy().into()),picture:Some(Picture{w:2,h:2,bytes:data.len() as u64,shot:true})};
        let t=Target::from_item(&root,&item).expect("synthetic owned target");
        // Each separate stage uses only synthetic bytes and path identities;
        // assertion messages never report a real profile, file name or text.
        assert_eq!(image_ocr::owned_hash(&root,t.path()),Some(hash),"synthetic content-addressed path");
        let canonical=local_name(&root).expect("synthetic DOS disk path");
        let drive=[canonical.as_bytes()[0] as u16,b':' as u16,b'\\' as u16,0];
        assert_eq!(unsafe{fs::GetDriveTypeW(PCWSTR(drive.as_ptr()))},3,"synthetic fixed drive");
        assert!(image_ocr::matching_png(&t,&data),"synthetic bounded PNG envelope");
        let decoded=crate::image::decode_bounded(&data,image_ocr::MAX_PIXELS).expect("synthetic WIC decode");
        assert_eq!((decoded.w,decoded.h),(2,2),"synthetic WIC dimensions");
        assert_eq!(smooth_core::stash::picture_hash(decoded.w,decoded.h,&decoded.bgra),Some(hash),"synthetic opaque pixel hash");
        assert_eq!(decoded,pixels,"synthetic WIC lossless round trip");
        {
            // Mirror the production open flags, ordering and delete-denying
            // holds for diagnostics; the full untouched production function
            // is still exercised below, including its revocation checks.
            let parents:Vec<_>=t.path().parent().unwrap().ancestors().collect();
            let mut held=Vec::new();
            for (index,parent) in parents.into_iter().rev().filter(|p|p.is_absolute()).enumerate(){
                let dir=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0|FILE_SHARE_WRITE.0)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0|FILE_FLAG_OPEN_REPARSE_POINT.0).open(parent)
                    .unwrap_or_else(|e|panic!("synthetic ancestor open index {index}, error kind {:?}",e.kind()));
                assert!(exact_local_file(&dir,parent,true).is_some(),"synthetic ancestor identity index {index}");
                held.push(dir);
            }
            let mut f=OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(t.path()).expect("synthetic regular picture handle");
            assert!(exact_local_file(&f,t.path(),false).is_some(),"synthetic final canonical single-link identity");
            assert_eq!(f.metadata().unwrap().len(),t.bytes,"synthetic expected byte length");
            let mut held_bytes=Vec::new();f.read_to_end(&mut held_bytes).expect("synthetic bounded held bytes");
            assert_eq!(held_bytes,data,"synthetic held bytes equal exact prepared PNG");
            drop(f);drop(held);
        }
        assert_eq!(read_owned(&root,&t,&||true),Some(pixels),"complete exact production read of synthetic image");
        assert!(read_owned(&root,&t,&||false).is_none());
        let mut other=data;other[23]^=1;std::fs::write(&p,other).unwrap();
        assert!(read_owned(&root,&t,&||true).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
