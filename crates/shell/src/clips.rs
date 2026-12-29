//! What was copied: keeping it, choosing from it, putting it where the user was writing, and offering
//! a screenshot in the pill.
use crate::app::{file, App, Tick};
use crate::icons::BIG;
use crate::jobs::Capture;
use crate::overlay::Slot;
use crate::state::*;
use crate::surface::Place;
use crate::take::{self, Load};
use crate::ui::Ui;
use crate::views::{clips, topic};
use crate::win;
use smooth_compose::Bitmap;
use smooth_core::config::{Island, Lang};
use smooth_core::edit::TextBox;
use smooth_core::i18n::tr;
use smooth_core::rect;
use smooth_core::stash::{file_batch_cost, is_shot, Picture, Sort, StashKind};
use smooth_platform::image::Pixels;
use smooth_platform::{clipboard, keys, util, wins};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// On its way to where the user was writing.
pub struct Pasting {
    what: Option<StashKind>,
    to: isize,
    since: Instant,
    /// Since when that window has the keyboard.
    there: Option<Instant>,
}
/// On the pointer, on its way into another program.
pub struct Taking {
    id: u64,
    /// What hangs on the pointer, and how large.
    look: Rc<Bitmap>,
    pub size: (f32, f32),
    /// The picture itself, if it is one.
    face: Option<Rc<Bitmap>>,
    pub at: (i32, i32),
    when: Instant,
    /// How fast it goes to the right, in pixels a second, and how far it leans for that.
    speed: f32,
    lean: f32,
}
/// A picture that is about to fly into the pill, and from where.
pub struct Flight {
    pub picture: Rc<Bitmap>,
    pub at: (i32, i32),
    pub width: f32,
    /// It has not been seen yet.
    pub fresh: bool,
}
/// How long a screenshot stays after somebody looked at it, and after a drag that came to nothing.
const LINGER: Duration = Duration::from_millis(2500);
const AGAIN: Duration = Duration::from_secs(5);
/// The Snipping Tool tells about its screenshot too.
const SNIPPING: &str = "Microsoft.ScreenSketch_";
/// How many large pictures stay in memory while the list is open.
const LARGE: usize = 12;

/// Refuse the whole list; never silently substitute the surviving paths.
fn valid_file_output(paths: &[String]) -> bool {
    file_batch_cost(paths).is_some() && paths.iter().all(|p| std::path::Path::new(p).exists())
}

/// Generic notice; never include private paths. Keep established locale files
/// byte-identical while retaining the established translations; additional
/// languages use English for this fork-only notice until a translation exists.
fn file_batch_notice(lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => "Не удалось обработать весь список файлов: проверьте доступность файлов и лимиты.",
        Lang::Pl => "Nie można przetworzyć całej listy plików: sprawdź dostępność plików i limity.",
        Lang::Cs => "Celý seznam souborů nelze zpracovat: zkontrolujte dostupnost souborů a limity.",
        Lang::De => "Die gesamte Dateiliste konnte nicht verarbeitet werden. Prüfe Verfügbarkeit und Limits.",
        Lang::Es => "No se pudo procesar la lista completa de archivos. Comprueba su disponibilidad y los límites.",
        Lang::Fr => "Impossible de traiter toute la liste de fichiers. Vérifiez leur disponibilité et les limites.",
        Lang::It => "Impossibile elaborare l’intero elenco di file. Controlla la disponibilità e i limiti.",
        Lang::Hu => "A teljes fájllista nem dolgozható fel. Ellenőrizd a fájlok elérhetőségét és a korlátokat.",
        Lang::Pt => "Não foi possível processar toda a lista de arquivos. Verifique a disponibilidade e os limites.",
        Lang::Vi => "Không thể xử lý toàn bộ danh sách tệp. Hãy kiểm tra tính khả dụng và giới hạn.",
        Lang::Tr => "Dosya listesinin tamamı işlenemedi. Dosyaların erişilebilirliğini ve sınırları kontrol edin.",
        Lang::Ja => "ファイル一覧全体を処理できませんでした。ファイルの有無と上限を確認してください。",
        Lang::ZhCn => "无法处理完整文件列表。请检查文件是否可用及数量和大小限制。",
        Lang::ZhTw => "無法處理完整檔案清單。請檢查檔案是否可用及數量和大小限制。",
        Lang::Ko => "전체 파일 목록을 처리할 수 없습니다. 파일의 사용 가능 여부와 제한을 확인하세요.",
        _ => "Could not process the whole file list. Check file availability and limits.",
    }
}

/// An exact, already-visible stash link. The preview does not fetch or open
/// a URL, read the system clipboard or write the encoded matrix to disk.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct QrTarget {
    id: u64,
    url: Box<str>,
}
impl std::fmt::Debug for QrTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QrTarget").field("id", &self.id).finish_non_exhaustive()
    }
}
pub(crate) struct QrPreview {
    pub(crate) target: QrTarget,
    pub(crate) code: smooth_core::qr::Code,
}

fn qr_text(item: &smooth_core::stash::StashItem) -> Option<&str> {
    let url = item.link()?;
    // Do not encode queries, fragments, credentials or hidden controls.
    // A plain path can still be private: the visible detail always requires
    // deliberate action, and neither the URL nor its picture is published.
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split('/').next()?;
    let host = if let Some((host, port)) = authority.rsplit_once(':') {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().ok()? == 0 { return None; }
        host
    } else { authority };
    if host.len() > 253 || !host.strip_suffix('.').unwrap_or(host).split('.').all(|label|
        !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        || url.len() > 512 || !url.is_ascii() || url.contains(['?', '#', '\\'])
        || url.chars().any(|c| c.is_control())
    {
        return None;
    }
    Some(url)
}
impl QrTarget {
    pub(crate) fn for_item(item: &smooth_core::stash::StashItem) -> Option<Self> {
        (item.id != 0).then_some(())?;
        Some(Self { id: item.id, url: qr_text(item)?.into() })
    }
    fn current(&self, st: &State) -> bool {
        st.cfg.feeds.clipboard && st.clips.get(st.selected) == Some(&self.id)
            && st.stash.fresh(self.id, Instant::now()).and_then(qr_text) == Some(&*self.url)
    }
    pub(crate) fn active(&self, st: &State) -> bool {
        self.current(st) && st.clip_qr.as_ref().is_some_and(|p| p.target == *self)
    }
    pub(crate) fn available(&self, st: &State, show: bool) -> bool {
        self.current(st) && self.active(st) != show
    }
}
#[test]
fn qr_requires_visible_exact_ordinary_link_and_never_uses_code_offers() {
    use smooth_core::{config::Config, stash::StashItem};
    let text = |id, s: &str| StashItem { id, at: 1, pinned: false, kind: StashKind::Text(s.into()), picture: None };
    let a = text(1, "https://example.test/one");
    let b = text(2, "https://example.test/two");
    let key = QrTarget::for_item(&a).unwrap();
    let mut st = State::new(Config::default(), util::SystemLook {
        dark: true, transparency: false, animations: false, h24: true, language: Lang::En,
    });
    st.cfg.feeds.clipboard = true;
    st.stash.items = vec![a.clone(), b.clone()];
    st.clips = vec![1, 2];
    st.selected = 0;
    assert!(key.available(&st, true));
    st.clip_qr = Some(QrPreview { target: key.clone(), code: smooth_core::qr::code(&key.url).unwrap() });
    assert!(key.available(&st, false));
    assert!(!key.available(&st, true));
    st.selected = 1;
    assert!(!key.available(&st, true) && !key.active(&st));
    st.selected = 0;
    st.stash.items[0].kind = b.kind.clone();
    assert!(!key.available(&st, true) && !key.active(&st));
    st.stash.items[0] = a.clone();
    st.stash.items.push(a.clone());
    assert!(!key.available(&st, true) && !key.active(&st));
    st.stash.items.pop();
    st.cfg.feeds.clipboard = false;
    assert!(!key.active(&st));
    let code = StashItem { kind: StashKind::Code { code: "111111".into(), from: "fixture".into() }, ..a };
    assert!(QrTarget::for_item(&code).is_none());
    for bad in ["http://example.test", "https://user:pass@example.test/page", "https://example.test/?code=1",
        "https://example.test/#secret", "https:///empty", r"https://example.test\other",
        "https://example.test/\u{202e}bad", "file:///C:/Users/data"] {
        assert!(QrTarget::for_item(&text(3, bad)).is_none(), "{bad}");
    }
    assert!(QrTarget::for_item(&text(3, &format!("https://example.test/{}", "a".repeat(513)))).is_none());
    assert!(!format!("{key:?}").contains("example"));
}

impl App {
    /// Something was copied somewhere.
    pub fn copied(&mut self, capture: Capture) {
        // The worker has not written any files. Reject stale/disabled work
        // before asking its result to commit a prepared picture.
        if !self.st.cfg.feeds.clipboard || self.run.hands_off { return; }
        let Some(c) = self.to.clips.accept(capture) else { return };
        // An offered notification code must not be re-imported as a normal
        // persistent Text, including after the brief pill itself disappears.
        if let StashKind::Text(t) = &c.kind {
            if self.st.stash.contains_fresh_code(t, Instant::now()) { return; }
        }
        let shot = c.picture.is_some_and(|p| p.shot);
        // Its editor copies after every stroke. Only the last version is worth keeping.
        let front = wins::foreground();
        let editing = shot && self.st.wins.iter().any(|w| w.hwnd == front && is_shot(&w.exe, None));
        if let Some(old) = self.sketch.take().filter(|_| editing) {
            if self.st.stash.items.first().is_some_and(|i| i.id == old && !i.pinned && i.kind != c.kind) {
                let gone = self.st.stash.remove(old);
                self.forget_pictures(gone);
            }
        }
        if !self.keep_as(c.kind, c.picture) { return; }
        let Some(id) = self.st.stash.items.first().map(|i| i.id) else { return };
        if editing {
            self.sketch = Some(id);
        } else if let Some(p) = c.small.filter(|_| shot) {
            self.offer(id, p);
        }
    }
    pub fn keep(&mut self, k: StashKind) {
        // Only the explicit fresh-notification path may create a code offer.
        if !k.is_code() { self.keep_as(k, None); }
    }
    pub fn offer_code(&mut self, code: String, from: String, arrived: i64, native_note: bool, messenger: Option<&'static str>) -> Option<(u64, Instant)> {
        if !self.st.cfg.alerts.codes { return None; }
        let offer = self.st.stash.offer_notification_code_from(code, from, arrived, util::now(), Instant::now(), native_note, messenger)?;
        if self.st.clip_ocr.preview.as_ref().is_some_and(|p|matches!(&p.display,
            smooth_core::image_ocr::Display::Ready(smooth_core::image_ocr::Outcome::Text(text)) if Self::ocr_live_code(&self.st,text))){
            self.retire_clip_ocr();
        }
        self.code_list_changed();
        self.schedule_code_expiry();
        Some(offer)
    }
    fn code_list_changed(&mut self) {
        if self.panel() == Some(&What::Clips) { self.list_clips(); }
        self.dirty |= topic::LISTS;
    }
    fn schedule_code_expiry(&mut self) {
        self.cancel(Tick::StashCodes);
        if let Some(t) = self.st.stash.next_code_expiry() { self.at(Tick::StashCodes, t); }
    }
    pub fn expire_code_offers(&mut self) {
        if self.st.stash.expire_codes(Instant::now()) { self.code_list_changed(); }
        self.schedule_code_expiry();
    }
    pub fn clear_code_offers(&mut self) {
        self.st.code = None;
        if self.soft && self.panel() == Some(&What::Code) { self.close(false); }
        if self.st.stash.discard_codes() { self.code_list_changed(); }
        self.cancel(Tick::StashCodes);
        self.dirty |= topic::PILL;
    }
    /// Used by the notification-permission lifecycle on OS access revocation.
    /// Tray offers and ordinary remembered clipboard data are independent.
    pub fn clear_native_code_offers(&mut self) {
        if !self.st.stash.discard_native_codes() { return; }
        if self.st.code.as_ref().is_some_and(|c| self.st.stash.get(c.id).is_none()) {
            self.st.code = None;
            if self.soft && self.panel() == Some(&What::Code) { self.close(false); }
            self.dirty |= topic::PILL;
        }
        self.code_list_changed();
        self.schedule_code_expiry();
    }
    pub fn clear_restricted_messenger_codes(&mut self) {
        if !self.st.stash.discard_messenger_codes(&self.st.cfg.alerts.messengers) { return; }
        if self.st.code.as_ref().is_some_and(|c| self.st.stash.get(c.id).is_none()) {
            self.st.code = None;
            if self.soft && self.panel() == Some(&What::Code) { self.close(false); }
            self.dirty |= topic::PILL;
        }
        self.code_list_changed();
        self.schedule_code_expiry();
    }
    pub fn clear_deleted_code(&mut self, id: u64) {
        let on_pill = self.st.code.as_ref().is_some_and(|c| c.id == id);
        if on_pill {
            self.st.code = None;
            if self.soft && self.panel() == Some(&What::Code) { self.close(false); }
            self.dirty |= topic::PILL;
        }
    }
    pub fn copy_code(&self, digits: &str) -> bool {
        self.st.cfg.alerts.codes && (self.run.hands_off || clipboard::write_private_text(self.link_host(), digits))
    }
    fn file_batch_rejected(&mut self) {
        self.say(tr("That did not work"), file_batch_notice(smooth_core::i18n::language()));
    }
    fn keep_as(&mut self, k: StashKind, p: Option<Picture>) -> bool {
        match self.st.stash.try_push(k, util::now(), p) {
            Ok(gone) => { self.forget_pictures(gone); true }
            Err(_) => { self.file_batch_rejected(); false }
        }
    }
    /// The list has changed, and these pictures are no longer in it.
    pub fn forget_pictures(&mut self, gone: Vec<String>) {
        let ours = file("stash");
        for p in self.st.stash.cleanup_candidates(gone) {
            let path = std::path::Path::new(&p);
            if path.starts_with(&ours) {
                let mut icons = self.st.icons.borrow_mut();
                icons.remove(&format!("preview:{p}"));
                icons.remove(&format!("{BIG}{p}"));
                let _ = std::fs::remove_file(path);
                // Its folder goes with it; one that is not empty stays by itself.
                if let Some(dir) = path.parent().filter(|d| *d != ours) {
                    let _ = std::fs::remove_dir(dir);
                }
            }
        }
        if self.st.shot.is_some_and(|s| self.st.stash.get(s.id).is_none()) {
            self.drop_shot();
        }
        if self.panel() == Some(&What::Clips) {
            self.list_clips();
        }
        self.unsaved.stash = true;
        self.after(Tick::Save, 500);
        self.dirty |= topic::LISTS;
    }
    /// Large pictures come in one by one while somebody goes through the list.
    pub fn thin_out(&mut self) {
        let shot = self.st.shot.and_then(|s| Some(format!("{BIG}{}", self.st.stash.get(s.id)?.face()?)));
        let open = matches!(self.panel(), Some(What::Clips | What::Shot));
        let mut icons = self.st.icons.borrow_mut();
        let n = icons.keys().filter(|k| k.starts_with(BIG)).count();
        if !open && n > 0 || n > LARGE {
            icons.retain(|k, _| !k.starts_with(BIG) || shot.as_ref() == Some(k));
        }
    }

    // The list.

    pub(crate) fn retire_clip_ocr(&mut self) {
        if self.st.clip_ocr.retire(){self.dirty|=topic::CLIP_SELECTION;}
    }
    fn ocr_item_current(st:&State,target:&smooth_core::image_ocr::Target)->bool{
        st.cfg.feeds.clipboard && st.clips.get(st.selected)==Some(&target.id)
            && st.stash.fresh(target.id,Instant::now()).is_some_and(|i|target.matches(i))
    }
    fn ocr_live_code(st:&State,text:&str)->bool{
        st.stash.live_items(Instant::now()).into_iter().any(|i|matches!(&i.kind,
            StashKind::Code{code,..} if !code.is_empty() && text.contains(code)))
    }
    fn ocr_scene_current(&self,monitor:isize)->bool{
        self.local_anchor_inputs_current()&&!self.soft&&self.shown.menu.is_none()
            &&self.shown.panel.as_ref().is_some_and(|p|p.what==What::Clips&&p.monitor==monitor)
            && self.clipboard_preview_visible()
    }
    pub(crate) fn clip_ocr_action(&mut self,target:smooth_core::image_ocr::Target,cmd:smooth_core::image_ocr::Command,at:crate::acts::At){
        use smooth_core::image_ocr::{Command,Display,Outcome};
        if at.slot!=Slot::Sheet||!self.ocr_scene_current(at.monitor)||!Self::ocr_item_current(&self.st,&target){return;}
        let Some(surface)=self.screen(at.monitor).filter(|s|s.profile_inputs_ready())
            .and_then(|s|s.surface(at.slot)).filter(|surface|surface.what==What::Clips)else{return;};
        if !surface.page.order().into_iter().any(|place|{
            let (Some(spot),Some(r))=(surface.page.spot(place),surface.page.place(place))else{return false;};
            matches!(&spot.act,Act::StashOcr(t,c) if *t==target&&*c==cmd)
                &&(!matches!(place,Place::Body(_))||surface.page.in_view(r))
                &&r.offset(surface.rect.x,surface.rect.y)==at.from
        }){return;}
        match cmd {
            Command::Start(stamp)=>{
                let Some(ticket)=self.st.clip_ocr.begin(target.clone(),stamp)else{return;};
                crate::jobs::image_ocr(&self.link,target,ticket);self.dirty|=topic::CLIP_SELECTION;
            }
            Command::Hide(stamp) if self.st.clip_ocr.current(&target,stamp).is_some()=>self.retire_clip_ocr(),
            Command::Copy(stamp)=>{
                let Some(p)=self.st.clip_ocr.current(&target,stamp)else{return;};
                let Display::Ready(Outcome::Text(text))=&p.display else{return;};
                if Self::ocr_live_code(&self.st,text){self.retire_clip_ocr();return;}
                // Explicit copy only, using the existing private-history
                // and cloud-exclusion markers, never keeping or pasting it.
                if clipboard::write_private_text(self.link_host(),text){
                    self.retire_clip_ocr();self.say(tr("Copied"),"");
                }else{self.say(tr("That did not work"),"");}
            }
            _=>{}
        }
    }
    pub(crate) fn finish_clip_ocr(&mut self,id:u64,mut value:smooth_core::image_ocr::Outcome){
        use smooth_core::image_ocr::Outcome;
        let current=self.shown.panel.as_ref().is_some_and(|p|self.ocr_scene_current(p.monitor))
            &&self.st.clip_ocr.preview.as_ref().is_some_and(|p|Self::ocr_item_current(&self.st,&p.target));
        if !current{self.retire_clip_ocr();}
        if let Outcome::Text(text)=&value{
            if Self::ocr_live_code(&self.st,text){value=Outcome::Blocked;}
        }
        let accepted=self.st.clip_ocr.finish(id,value);
        // A retired worker finishing can re-enable a start button in a
        // new scene, without reintroducing its old contents.
        if accepted || self.panel()==Some(&What::Clips){self.dirty|=topic::CLIP_SELECTION;}
    }

    pub(crate) fn clip_qr(&mut self, target: QrTarget, show: bool) {
        if self.panel() != Some(&What::Clips) || self.run.hands_off || self.run.trial
            || self.soft || self.shown.menu.is_some() || !self.clipboard_preview_visible() || !target.available(&self.st, show) {
            return;
        }
        self.st.clip_qr = if show {
            smooth_core::qr::code(&target.url).map(|code| QrPreview { target, code })
        } else { None };
        self.dirty |= topic::CLIP_SELECTION;
    }

    /// Look up what the list shows, and stay with what was selected.
    pub fn list_clips(&mut self) {
        let st = &mut self.st;
        let on = st.clips.get(st.selected).copied();
        st.clips = st.stash.find(st.draft(Field::Clips), st.sort);
        let at = on.and_then(|o| st.clips.iter().position(|c| *c == o));
        st.selected = at.unwrap_or(st.selected.min(st.clips.len().saturating_sub(1)));
        if st.clip_qr.as_ref().is_some_and(|p| !p.target.current(st)) { st.clip_qr = None; }
        if on!=st.clips.get(st.selected).copied()||st.clip_ocr.preview.as_ref().is_some_and(|p|!Self::ocr_item_current(st,&p.target)){
            st.clip_ocr.retire();
        }
        self.dirty |= topic::LISTS;
    }
    pub fn open_clips(&mut self) {
        self.st.drafts.insert(Field::Clips, TextBox::default());
        self.st.set_now(util::now());
        self.sort_clips(Sort::All);
        self.set_field(Some(Field::Clips));
    }
    pub fn sort_clips(&mut self, s: Sort) {
        self.st.sort = s;
        self.first_clip();
    }
    /// Another list: begin at its top.
    pub fn first_clip(&mut self) {
        self.retire_clip_ocr();
        self.st.clip_qr = None;
        self.st.clips.clear();
        self.list_clips();
        self.st.selected = self.st.newest();
        self.reveal = true;
        self.dirty |= topic::VIEW;
    }
    /// The pointer has moved: what it is on is selected.
    pub fn point_clip(&mut self) {
        if self.panel() != Some(&What::Clips) || self.shown.menu.is_some() {
            return;
        }
        let Some((h, slot, Some(place @ Place::Body(_)))) = self.hover else { return };
        let Some(Act::Paste(id) | Act::StashCopy(id) | Act::StashSetPinned(id,_) | Act::StashDelete(id)) =
            self.screens.iter().find(|s| s.input == h).and_then(|s| s.spot(slot, place)).map(|(s, _)| s.act.clone()) else { return };
        if let Some(i) = self.st.clips.iter().position(|c| *c == id).filter(|i| *i != self.st.selected) {
            self.retire_clip_ocr();
            self.st.clip_qr = None;
            self.st.selected = i;
            self.dirty |= topic::CLIP_SELECTION;
        }
    }
    /// The keyboard in the list; `false` when the key means nothing there.
    pub fn clips_key(&mut self, k: VIRTUAL_KEY, ctrl: bool) -> bool {
        if self.panel() != Some(&What::Clips) || self.focus.is_some() || self.shown.menu.is_some() {
            return false;
        }
        let (n, at) = (self.st.clips.len(), self.st.selected);
        let grid = self.st.sort == Sort::Pictures;
        let row = if grid { clips::COLS } else { 1 };
        let last = n.saturating_sub(1);
        let on = self.st.clips.get(at).copied();
        let to = match k {
            VK_UP if at >= row => at - row,
            // The last row may be a short one.
            VK_DOWN if at / row < last / row => (at + row).min(last),
            VK_UP | VK_DOWN => at,
            VK_LEFT if grid => at.saturating_sub(1),
            VK_RIGHT if grid => (at + 1).min(last),
            VK_PRIOR => at.saturating_sub(row * clips::PAGE),
            VK_NEXT => (at + row * clips::PAGE).min(last),
            VK_HOME if ctrl => 0,
            VK_END if ctrl => last,
            VK_TAB if ctrl => {
                let i = Sort::ALL.iter().position(|s| *s == self.st.sort).unwrap_or(0);
                self.sort_clips(Sort::ALL[(i + 1) % Sort::ALL.len()]);
                return true;
            }
            _ => {
                let Some(id) = on else { return false };
                let text = self.st.drafts.get(&Field::Clips);
                if self.st.stash.fresh(id,Instant::now()).is_none(){return false;}
                let act = match k {
                    VK_RETURN => Act::StashCopy(id),
                    VK_P if ctrl=>return true,
                    // These belong to the text of the search as long as they can do something there.
                    VK_C if ctrl && text.is_none_or(|t| t.selected().is_empty()) => Act::StashCopy(id),
                    VK_DELETE if text.is_none_or(|t| t.selected().is_empty() && t.caret == t.len()) => Act::StashDelete(id),
                    _ => return false,
                };
                self.act(act, self.keyboard());
                return true;
            }
        };
        if to != self.st.selected { self.retire_clip_ocr();self.st.clip_qr = None; }
        self.st.selected = to;
        self.reveal = true;
        self.dirty |= topic::VIEW;
        true
    }

    // Using it.

    /// Put it on the clipboard, if it is still there.
    fn put(&mut self, k: &StashKind) -> bool {
        // Automatic checks leave the user's clipboard alone.
        if self.run.hands_off {
            return true;
        }
        let clip = match k {
            StashKind::Code { code, .. } => return self.copy_code(code),
            StashKind::Text(t) => Some(clipboard::Clip::Text(t.clone())),
            StashKind::Files(f) => {
                if !valid_file_output(f) {
                    self.file_batch_rejected();
                    return false;
                }
                let ok = clipboard::write(self.link_host(), &clipboard::Clip::Files(f.clone()));
                if !ok { self.file_batch_rejected(); }
                return ok;
            }
            StashKind::Image(p) => std::fs::read(p).ok().map(clipboard::Clip::Png),
        };
        match clip {
            Some(c) => clipboard::write(self.link_host(), &c),
            None => {
                self.say(tr("It is no longer there"), tr("The file was moved or deleted"));
                false
            }
        }
    }
    pub fn copy_item(&mut self, id: u64) {
        let Some(k) = self.st.stash.fresh(id, Instant::now()).map(|i| i.kind.clone()) else { return };
        if self.put(&k) {
            // Copying cannot extend a code's original lifetime.
            if !k.is_code() { self.keep(k); }
            self.close(true);
            self.say(tr("Copied"), "");
        }
    }
    /// Copy it, go back to the window the user was in, and press Ctrl+V there.
    pub fn paste(&mut self, id: u64) {
        let Some(k) = self.st.stash.fresh(id, Instant::now()).map(|i| i.kind.clone()) else { return };
        // Never synthesize paste of an authentication secret into the prior
        // foreground window. The person can explicitly paste the copied code.
        if k.is_code() { return self.copy_item(id); }
        let to = self.before();
        // Windows does not pass keys on to a program that may do more than we may.
        let blocked = to == 0 || !wins::exists(to) || wins::is_shell(wins::pid(util::hwnd(to))) || wins::elevated(wins::pid(util::hwnd(to))) && !wins::elevated(std::process::id());
        if blocked || self.run.hands_off {
            return self.copy_item(id);
        }
        // Moving up is for when nobody is looking any more.
        self.close(false);
        if !matches!(&k, StashKind::Files(_)) { self.keep(k.clone()); }
        self.pasting = Some(Pasting { what: Some(k), to, since: Instant::now(), there: None });
        self.later(Tick::Paste, 0);
    }
    /// The next step on the way. It waits for the keys that chose it to be released: an Enter that is
    /// still down would repeat in the other window, and in a chat that sends the message.
    pub fn go_on_pasting(&mut self) {
        let Some(mut p) = self.pasting.take() else { return };
        if let Some(k) = p.what.take() {
            if !self.put(&k) {
                return;
            }
            if matches!(&k, StashKind::Files(_)) { self.keep(k); }
            wins::activate(p.to);
        }
        if p.since.elapsed() > Duration::from_secs(3) || !wins::exists(p.to) {
            return self.say(tr("Copied"), tr("Ctrl+V puts it where you want it"));
        }
        if wins::foreground() != p.to {
            p.there = None;
        } else if !keys::busy() {
            // The window needs a moment to give the keyboard to the field that had it.
            if p.there.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(30) {
                return keys::paste();
            }
        }
        self.pasting = Some(p);
        self.after(Tick::Paste, 12);
    }

    // A screenshot on offer.

    fn offer(&mut self, id: u64, p: Pixels) {
        if !self.st.cfg.alerts.shots || self.game {
            return;
        }
        let Some(path) = self.st.stash.get(id).and_then(|i| i.face()).map(str::to_string) else { return };
        let now = Instant::now();
        if !self.shots.accept(id, now) {
            return;
        }
        self.stop_flight();
        let b = Bitmap::new(p.w, p.h, p.bgra);
        self.st.icons.borrow_mut().insert(format!("{BIG}{path}"), Some(b.clone()));
        if self.st.toast.as_ref().is_some_and(|t| t.note.aumid.starts_with(SNIPPING)) {
            self.st.toast = None;
        }
        // The old one makes room.
        if self.panel() == Some(&What::Shot) {
            self.close(false);
        }
        let away = !self.motion.flight().is_zero();
        let until = now + Duration::from_secs(self.st.cfg.alerts.seconds as u64) + self.motion.flight();
        self.st.shot = Some(Shot { id, until, away });
        self.flight = away.then(|| Flight { picture: b, at: self.pointer(), width: 230.0, fresh: true });
        self.dirty |= topic::PILL | topic::NOTES;
    }
    /// The pill knows where the picture goes, so off it flies.
    pub fn take_off(&mut self) {
        let Some(f) = self.flight.take() else { return };
        let m = util::monitor_at(f.at.0, f.at.1);
        let (st, motion) = (&self.st, self.motion);
        let time = self.screens.iter_mut().find(|s| s.m.id == m).and_then(|s| s.fly(st, motion, &f));
        // Switch from the moving picture to the thumbnail in the same compositor update.
        self.at(Tick::Land, Instant::now() + time.unwrap_or_default());
    }
    pub fn land(&mut self) {
        let Some(s) = self.st.shot.as_mut().filter(|s| s.away) else { return };
        s.away = false;
        self.stop_flight();
        self.dirty |= topic::PILL;
        // The image flies into its own reserved place; do not make the whole player bounce.
    }

    fn stop_flight(&mut self) {
        self.cancel(Tick::Land);
        self.flight = None;
        for screen in &mut self.screens {
            screen.end_flight();
        }
    }

    /// Its time is up, unless somebody is busy with it.
    pub fn shot_expires(&mut self) {
        let now = Instant::now();
        let Some(s) = self.st.shot.filter(|s| s.until <= now) else { return };
        let looking = self.panel() == Some(&What::Shot) || self.taking.is_some() || matches!(self.hover, Some((_, Slot::Bar(Island::Pill), _)));
        if looking {
            self.st.shot = Some(Shot { until: now + LINGER, ..s });
        } else {
            self.drop_shot();
        }
    }
    pub fn drop_shot(&mut self) {
        if self.st.shot.take().is_some() {
            self.stop_flight();
            if self.panel() == Some(&What::Shot) {
                self.close(false);
            }
            self.dirty |= topic::PILL | topic::NOTES;
            self.thin_out();
        }
    }
    /// Is this the Snipping Tool telling what the pill already shows?
    pub fn told_by_shot(&self, aumid: &str) -> bool {
        aumid.starts_with(SNIPPING) && self.shots.recent(Instant::now())
    }
    pub fn draw_on(&mut self, path: String) {
        self.expect();
        self.close(false);
        self.drop_shot();
        crate::jobs::edit_picture(&self.link, path);
    }

    // Dragging it into another program.

    pub fn take_out(&mut self, id: u64, scale: f32) {
        let Some(item) = self.st.stash.fresh(id, Instant::now()).cloned() else { return };
        let load = match &item.kind {
            StashKind::Code { .. } => return,
            StashKind::Text(t) => Load::Text(t.clone()),
            StashKind::Files(f) => {
                // Existence checks for a drag belong to its worker, not UI.
                if !self.run.hands_off && file_batch_cost(f).is_none() {
                    self.file_batch_rejected();
                    return;
                }
                Load::Files(f.clone())
            }
            StashKind::Image(p) => Load::Files(vec![p.clone()]),
        };
        // What hangs on the pointer: the picture, or a scrap with the text or the name on it.
        let face = item.face().and_then(|p| [BIG, "preview:"].iter().find_map(|k| self.st.icons.borrow().get(&format!("{k}{p}")).cloned().flatten()));
        let (w, h) = match &face {
            Some(b) => {
                let k = (200.0 / b.w as f32).min(150.0 / b.h as f32).min(1.0);
                ((b.w as f32 * k).max(24.0), (b.h as f32 * k).max(24.0))
            }
            None => ((self.gfx.shared.measure(&clips::title(&item,self.st.cfg.alerts.mask_codes), 13.0, 400, None).0 + 62.0).clamp(90.0, 280.0), 44.0),
        };
        let (pw, ph) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
        let (st, monitor) = (&self.st, self.st.monitor);
        let drawn = self.gfx.offscreen(pw, ph, scale, |p| {
            let a = p.area();
            match &face {
                Some(b) => {
                    p.image(b, a, 12.0, 1.0);
                    p.stroke(a, 12.0, 1.0, st.pal.line);
                }
                None => {
                    let mut ui = Ui::new(p, st, crate::ui::Ctx { apps: 0, monitor, w, h });
                    let c = ui.c;
                    ui.p.fill(a, 13.0, if c.dark { smooth_core::color::rgb(0x26262b) } else { smooth_core::color::rgb(0xf6f6f8) });
                    let mut r = a.inset(7.0, 7.0);
                    clips::tile(&ui, &item, r.cut_left(30.0), 9.0);
                    r.cut_left(9.0);
                    ui.text(&clips::title(&item,self.st.cfg.alerts.mask_codes), rect(r.x, r.y, r.w, r.h), 13.0, 400, c.text);
                    ui.out = Default::default();
                }
            }
        });
        let Ok(bgra) = drawn else { return };
        win::capture(None);
        // Back to the program the user came from, which is often where it goes.
        self.close(true);
        // It is on the pointer now, and no longer in the pill.
        if let Some(s) = self.st.shot.as_mut().filter(|s| s.id == id) {
            s.away = true;
            self.stop_flight();
            self.dirty |= topic::PILL;
        }
        self.taking = Some(Taking { id, look: Bitmap::new(pw, ph, bgra), size: (w, h), face, at: self.pointer(), when: Instant::now(), speed: 0.0, lean: 0.0 });
        self.aside();
        self.hang();
        if self.run.hands_off || !take::start(&self.link, load) {
            self.taken(false);
        }
    }
    /// The pointer goes somewhere with it.
    pub fn drag_on(&mut self) {
        let (at, calm) = (self.pointer(), self.motion.flight().is_zero());
        let Some(t) = self.taking.as_mut().filter(|t| t.at != at) else { return };
        let secs = t.when.elapsed().as_secs_f32().max(0.001);
        // Smoothed over some 50 ms, because single steps of a mouse say little.
        t.speed += ((at.0 - t.at.0) as f32 / secs - t.speed) * (secs / 0.05).min(1.0);
        let lean = if calm { 0.0 } else { (t.speed * -0.006).clamp(-10.0, 10.0) };
        // Small differences are not worth a new start of the spring.
        if (lean - t.lean).abs() > 1.0 {
            t.lean = lean;
        }
        let other = util::monitor_at(at.0, at.1) != util::monitor_at(t.at.0, t.at.1);
        (t.at, t.when) = (at, Instant::now());
        self.later(Tick::Level, 70);
        if other {
            self.aside();
        }
        self.hang();
    }
    /// The pointer has stopped.
    pub fn level(&mut self) {
        if let Some(t) = &mut self.taking {
            (t.speed, t.lean) = (0.0, 0.0);
            self.hang();
        }
    }
    fn hang(&mut self) {
        let Some(t) = &self.taking else { return };
        for s in &mut self.screens {
            let _ = s.hold(self.motion, &t.look, t.size, t.at, t.lean);
        }
    }
    /// It was let go of, over a program that took it or not.
    pub fn taken(&mut self, yes: bool) {
        let Some(t) = self.taking.take() else { return };
        self.cancel(Tick::Level);
        let shot = self.st.shot.filter(|s| s.id == t.id);
        // A screenshot nobody wanted returns to the pill.
        let back = t.face.filter(|_| shot.is_some() && !yes && !self.motion.flight().is_zero());
        for s in &mut self.screens {
            s.let_go(self.motion, back.is_none());
        }
        if let Some(s) = shot {
            if yes {
                self.drop_shot();
            } else {
                self.st.shot = Some(Shot { until: Instant::now() + AGAIN, away: back.is_some(), ..s });
                self.flight = back.map(|picture| Flight { picture, at: self.pointer(), width: t.size.0, fresh: false });
                self.dirty |= topic::PILL | topic::NOTES;
            }
        }
        self.aside();
    }
}
