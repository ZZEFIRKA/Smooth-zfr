//! Policy for explicitly recognizing one owned clipboard picture. No system
//! clipboard access, file reads, recognizer, settings, or history here.
use crate::stash::{Picture, StashItem, StashKind};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

pub const MAX_EDGE: u32 = 4096;
pub const MAX_PIXELS: u64 = 12 * 1024 * 1024;
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_TEXT_BYTES: usize = 4096;
pub const MAX_TEXT_CHARS: usize = 1200;

fn content_id(s: &str) -> Option<u64> {
    (s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .then(|| u64::from_str_radix(s, 16).ok()).flatten()
}

/// The only admitted forms are the capture store's hash directory and its
/// old single-file equivalent. A copied file-list is never authorization.
pub fn owned_hash(root: &Path, path: &Path) -> Option<u64> {
    if !root.is_absolute() || !path.is_absolute() { return None; }
    let parts: Vec<_> = path.strip_prefix(root).ok()?.components().collect();
    let normal = |c: &Component<'_>| matches!(c, Component::Normal(_));
    if !parts.iter().all(normal) { return None; }
    let name = path.file_name()?.to_str()?;
    if !name.ends_with(".png") || name.contains([':', '/', '\\', '<', '>', '|', '?', '*', '"'])
        || name.chars().any(char::is_control) { return None; }
    match parts.as_slice() {
        [_] => content_id(name.strip_suffix(".png")?),
        [Component::Normal(dir), _] => content_id(dir.to_str()?),
        _ => None,
    }
}

fn bounded_picture(p: Picture) -> bool {
    (1..=MAX_BYTES).contains(&p.bytes)
        && (1..=MAX_EDGE).contains(&p.w) && (1..=MAX_EDGE).contains(&p.h)
        && u64::from(p.w)*u64::from(p.h) <= MAX_PIXELS
}

#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub id: u64,
    pub at: i64,
    path: PathBuf,
    pub w: u32,
    pub h: u32,
    pub bytes: u64,
    pub hash: u64,
    shot: bool,
}
impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OcrTarget").field("id", &self.id).finish_non_exhaustive()
    }
}
impl Target {
    pub fn from_item(root: &Path, item: &StashItem) -> Option<Self> {
        let StashKind::Image(path) = &item.kind else { return None; };
        let p = item.picture.filter(|p| bounded_picture(*p))?;
        let path = PathBuf::from(path);
        let hash = owned_hash(root, &path)?;
        (item.id != 0).then_some(Self {id:item.id,at:item.at,path,w:p.w,h:p.h,bytes:p.bytes,hash,shot:p.shot})
    }
    pub fn path(&self) -> &Path { &self.path }
    pub fn matches(&self, item: &StashItem) -> bool {
        item.id == self.id && item.at == self.at
            && matches!(&item.kind, StashKind::Image(p) if Path::new(p)==self.path)
            && item.picture == Some(Picture {w:self.w,h:self.h,bytes:self.bytes,shot:self.shot})
    }
}

/// Check the bounded PNG envelope before any native decoder allocation.
pub fn matching_png(target:&Target, data:&[u8]) -> bool {
    if data.len() as u64 != target.bytes || data.len() < 33 || data.len() as u64 > MAX_BYTES
        || data.get(..8) != Some(b"\x89PNG\r\n\x1a\n") || data.get(8..16) != Some(b"\0\0\0\rIHDR") { return false; }
    let w=u32::from_be_bytes(data[16..20].try_into().unwrap());
    let h=u32::from_be_bytes(data[20..24].try_into().unwrap());
    w==target.w && h==target.h && bounded_picture(Picture{w,h,bytes:target.bytes,shot:target.shot})
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Command { Start(u64), Hide(u64), Copy(u64) }

/// No recognized data is part of action identity or diagnostic text.
pub enum Outcome { Empty, Blocked, TooLong, Unavailable, Text(String) }
impl std::fmt::Debug for Outcome {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.write_str(match self {
            Self::Empty=>"Empty",Self::Blocked=>"Blocked",Self::TooLong=>"TooLong",
            Self::Unavailable=>"Unavailable",Self::Text(_)=>"Text(..)"
        })
    }
}

/// Conservative, additional OCR privacy policy: the legacy notification
/// code classifier plus bare short codes, grouped digits and secret labels.
/// A detection failure can never justify automatic copy or history.
pub fn accepted_text(raw: &str) -> Outcome {
    if raw.len() > MAX_TEXT_BYTES || raw.chars().count() > MAX_TEXT_CHARS { return Outcome::TooLong; }
    if raw.chars().any(|c| (c.is_control() && !matches!(c,'\n'|'\r'|'\t'))
        || matches!(c,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{2069}'|'\u{feff}')) {
        return Outcome::Blocked;
    }
    let text=raw.replace("\r\n","\n").replace(['\r','\t']," ").trim().to_owned();
    if text.is_empty(){return Outcome::Empty;}
    let normalized=crate::quickadd::narrow(&text);
    let low=normalized.to_lowercase().replace(['\n','\t']," ");
    let sensitive=["password","passphrase","one-time","one time","verification code","security code","login code",
        "sign-in code","authenticator","otp","2fa","private key","api key","access token","secret key","recovery code",
        "seed phrase","код подтверждения","одноразовый код","код входа","пароль","приватный ключ","секретный ключ",
        "kod weryfikacyjny","kod jednorazowy","hasło","klucz prywatny","验证码","登录码","密码","一次性密码","認証コード",
        "ワンタイムコード","パスワード","인증번호","인증코드","비밀번호"];
    if sensitive.iter().any(|h|low.contains(h)) || crate::codes::find(&normalized).is_some() {return Outcome::Blocked;}
    let code_like=|s:&str|{
        let n=s.chars().count();
        ((4..=8).contains(&n) && s.chars().all(char::is_numeric))
            || ((6..=8).contains(&n) && s.chars().all(|c|c.is_ascii_alphanumeric())
                && s.chars().any(|c|c.is_ascii_digit()) && s.chars().any(|c|c.is_ascii_alphabetic()))
    };
    if normalized.split(|c:char|!c.is_alphanumeric()).any(code_like)
        || normalized.split(|c:char| !(c.is_numeric() || c.is_whitespace() || c=='-')).any(|part|{
            let digits=part.chars().filter(|c|c.is_numeric()).count();
            (4..=8).contains(&digits)
        }) {return Outcome::Blocked;}
    Outcome::Text(text)
}

pub enum Display { Pending, Ready(Outcome) }
pub struct Preview { pub target: Target, pub stamp: u64, pub display: Display }
#[derive(Clone)]
pub struct Ticket { id:u64, generation:Arc<AtomicU64> }
impl Ticket {
    pub fn id(&self)->u64{self.id}
    pub fn current(&self)->bool{self.generation.load(Ordering::Acquire)==self.id}
}

/// One in-flight worker, a revocable scene epoch and an exact selected item.
/// Leaving and returning to the same selection never revives its old result.
#[derive(Default)]
pub struct Session {
    generation:Arc<AtomicU64>,
    active:Option<u64>,
    pub preview:Option<Preview>,
}
impl Session {
    pub fn stamp(&self)->u64{self.generation.load(Ordering::Acquire)}
    pub fn available(&self)->bool{self.active.is_none()&&self.preview.is_none()}
    pub fn retire(&mut self)->bool{
        self.generation.fetch_add(1,Ordering::AcqRel);
        self.preview.take().is_some()
    }
    pub fn begin(&mut self,target:Target,stamp:u64)->Option<Ticket>{
        if self.stamp()!=stamp || !self.available(){return None;}
        let id=self.generation.fetch_add(1,Ordering::AcqRel).wrapping_add(1);
        self.active=Some(id);
        self.preview=Some(Preview{target,stamp:id,display:Display::Pending});
        Some(Ticket{id,generation:self.generation.clone()})
    }
    pub fn finish(&mut self,id:u64,value:Outcome)->bool{
        if self.active!=Some(id){return false;}
        self.active=None;
        if self.stamp()!=id{return false;}
        let Some(p)=self.preview.as_mut().filter(|p|p.stamp==id)else{return false;};
        if !matches!(p.display,Display::Pending){return false;}
        p.display=Display::Ready(value);true
    }
    pub fn current(&self,target:&Target,stamp:u64)->Option<&Preview>{
        self.preview.as_ref().filter(|p|p.stamp==stamp&&self.stamp()==stamp&&p.target==*target)
    }

    pub fn permits(&self,target:&Target,command:Command)->bool{
        match command{
            Command::Start(stamp)=>self.available()&&self.stamp()==stamp,
            Command::Hide(stamp)=>self.current(target,stamp).is_some(),
            Command::Copy(stamp)=>self.current(target,stamp)
                .is_some_and(|p|matches!(&p.display,Display::Ready(Outcome::Text(_)))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn root()->PathBuf {std::env::temp_dir().join("synthetic-stash")}
    fn item()->StashItem {
        StashItem{id:1,at:1,pinned:false,kind:StashKind::Image(root().join("0123456789abcdef").join("synthetic.png").to_string_lossy().into()),picture:Some(Picture{w:16,h:16,bytes:33,shot:true})}
    }
    #[test]
    fn exact_owned_image_only() {
        let root=root();let i=item();let t=Target::from_item(&root,&i).unwrap();
        assert_eq!(t.hash,0x0123456789abcdef);assert!(t.matches(&i));
        let mut f=i.clone();f.kind=StashKind::Files(vec![t.path().to_string_lossy().into_owned()]);
        assert!(Target::from_item(&root,&f).is_none());
        let mut f=i.clone(); f.kind=StashKind::Image(root.join("0123456789abcdef.png").to_string_lossy().into());
        assert!(Target::from_item(&root,&f).is_some());
        for path in [root.join("garbage.png"),root.join("0123456789abcdef").join("..").join("bad.png"),root.join("0123456789abcdef").join("any.png:alternate"),root.parent().unwrap().join("0123456789abcdef.png")] {
            assert!(owned_hash(&root,&path).is_none(),"{path:?}");
        }
        let mut f=i.clone();f.picture.as_mut().unwrap().w=MAX_EDGE+1;
        assert!(Target::from_item(&root,&f).is_none()); assert!(!t.matches(&f));
        assert!(!format!("{t:?}").contains("synthetic"));
        let mut png=vec![0;33];png[..16].copy_from_slice(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
        png[16..20].copy_from_slice(&16u32.to_be_bytes());png[20..24].copy_from_slice(&16u32.to_be_bytes());
        assert!(matching_png(&t,&png));png[23]=17;assert!(!matching_png(&t,&png));
    }
    #[test]
    fn otp_and_secret_never_become_ocr_text() {
        for text in ["Your verification code is 482913", "482913", "482 913", "４８２９１３", "٤٨٢٩١٣", "RXQ7AP", "Пароль: synthetic", "Код подтверждения: 2026", "my private key", "zero\u{202e}width"] {
            assert!(matches!(accepted_text(text),Outcome::Blocked),"{text}");
        }
        for text in ["Guard\nDPS\nHealing", "This picture shows a cat.", "Первая строка\nВторая строка"] {
            assert!(matches!(accepted_text(text),Outcome::Text(_)),"{text}");
        }
        assert!(matches!(accepted_text(&"x".repeat(MAX_TEXT_CHARS+1)),Outcome::TooLong));
        assert!(matches!(accepted_text("  "),Outcome::Empty));
        assert!(!format!("{:?}",accepted_text("ordinary private material")).contains("private material"));
    }
    #[test]
    fn stale_scene_never_receives_or_copies_a_late_result() {
        let t=Target::from_item(&root(),&item()).unwrap();let mut s=Session::default();
        let start=s.stamp();assert!(s.permits(&t,Command::Start(start)));
        let old=s.begin(t.clone(),start).unwrap();assert!(old.current());
        assert!(!s.permits(&t,Command::Copy(old.id())));assert!(s.permits(&t,Command::Hide(old.id())));
        assert!(s.retire());assert!(!old.current());assert!(s.begin(t.clone(),s.stamp()).is_none());
        assert!(!s.finish(old.id(),Outcome::Text("old".into())));assert!(s.preview.is_none());
        assert!(s.begin(t.clone(),start).is_none());
        let now=s.begin(t.clone(),s.stamp()).unwrap();
        assert!(!s.finish(old.id(),Outcome::Text("stale".into())));
        assert!(s.finish(now.id(),Outcome::Text("current".into())));
        assert!(s.current(&t,now.id()).is_some());assert!(s.current(&t,old.id()).is_none());
        assert!(s.permits(&t,Command::Copy(now.id())));assert!(!s.permits(&t,Command::Copy(old.id())));
        assert!(matches!(&s.current(&t,now.id()).unwrap().display,Display::Ready(Outcome::Text(v)) if v=="current"));
        assert!(s.retire());assert!(s.current(&t,now.id()).is_none());
    }
}
