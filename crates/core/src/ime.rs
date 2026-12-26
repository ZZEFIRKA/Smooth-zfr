//! Transient inline composition for an ordinary text field. There are no native
//! calls here: the shell must supply an exact, currently focused, rendered
//! field lease and revoke it before changing focus, surface or field.
//! A preview never alters a committed draft, selection, search or persistence.
use crate::edit::TextBox;
use std::ops::Range;

pub const MAX_CHARS: usize = 2000;
pub const MAX_UTF16_UNITS: usize = 2 * MAX_CHARS;

/// Validate both returned native byte counts before slicing an allocation.
/// Each count must describe a complete, bounded UTF-16 code-unit sequence;
/// a native read may return fewer bytes but never more than were allocated.
pub fn read_len(required_bytes: i32, received_bytes: i32) -> Option<usize> {
    let required = usize::try_from(required_bytes).ok()?;
    let received = usize::try_from(received_bytes).ok()?;
    (required <= MAX_UTF16_UNITS * 2 && required % 2 == 0
        && received <= required && received % 2 == 0).then_some(received / 2)
}

/// The caller must allowlist ordinary, rendered text fields. Passwords and
/// credential/token fields retain the native path and never create a lease.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Privacy { Ordinary, Sensitive }

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    input: isize,
    serial: u64,
    field: u32,
}
impl Scope {
    pub fn new(input: isize, serial: u64, field: u32, privacy: Privacy) -> Option<Self> {
        (input != 0 && serial != 0 && privacy == Privacy::Ordinary)
            .then_some(Self { input, serial, field })
    }
}

/// Do not interpolate a malformed surrogate or cursor into the presentation.
/// Both preedit and final result are one line, with no control characters.
fn decode(units: &[u16]) -> Option<String> {
    if units.len() > MAX_UTF16_UNITS { return None; }
    let text = String::from_utf16(units).ok()?;
    (text.chars().count() <= MAX_CHARS && !text.chars().any(char::is_control)).then_some(text)
}
fn cursor_at(text: &str, position: i32) -> Option<usize> {
    let pos = usize::try_from(position).ok()?;
    let mut units = 0;
    for (i, c) in text.chars().enumerate() {
        if pos == units { return Some(i); }
        units += c.len_utf16();
        if pos < units { return None; } // never split a surrogate pair
    }
    (pos == units).then(|| text.chars().count())
}

struct Preedit { text: String, cursor: usize }
struct Active {
    scope: Scope,
    // Snapshot only an allowlisted ordinary draft; this exact spelling and
    // both caret ends must still match at the time of every update/commit.
    baseline: TextBox,
    preedit: Option<Preedit>,
}

/// Presentation only. Do not feed this to accessibility names, searches,
/// clipboard, persisted settings, or trace/debug output.
pub struct Display {
    pub text: String,
    pub caret: usize,
    pub marked: Range<usize>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Commit {
    Ignored,
    Accepted { changed: bool },
}

/// One-shot per-composition serial, not one per HWND. Serial numbers must be
/// monotonically increasing process-wide. The native caller must issue a new
/// serial for another composition (including a new segment after a result).
/// No Debug or Clone for a model, session, preview or display containing text.
#[derive(Default)]
pub struct Model {
    latest: u64,
    active: Option<Active>,
}
impl Model {
    pub fn begin(&mut self, scope: Scope, draft: &TextBox) -> bool {
        if scope.serial <= self.latest { return false; }
        self.latest = scope.serial;
        self.active = None;
        let n = draft.len();
        if n > MAX_CHARS || draft.caret > n || draft.anchor > n { return false; }
        self.active = Some(Active { scope, baseline: draft.clone(), preedit: None });
        true
    }
    /// Validate before handling a field event or preparing a display frame.
    /// Observing a change of the active draft is a loss of proof, even if a
    /// subsequent edit restores the exact original spelling and selection.
    /// A late event for a different scope cannot retire the current session.
    pub fn validate(&mut self, scope: Scope, draft: &TextBox) -> bool {
        let Some(s) = self.active.as_ref().filter(|s| s.scope == scope) else { return false; };
        if &s.baseline != draft {
            self.active = None;
            return false;
        }
        true
    }
    pub fn composing(&mut self, scope: Scope, draft: &TextBox) -> bool {
        self.validate(scope, draft)
    }
    /// Stop the exact old session, never a later session in another field.
    pub fn end(&mut self, scope: Scope) {
        if self.active.as_ref().is_some_and(|s| s.scope == scope) {
            self.active = None;
        }
    }
    /// On loss of any proof, retire the entire lease. Do not reuse the serial.
    pub fn revoke(&mut self) { self.active = None; }

    pub fn update(&mut self, scope: Scope, draft: &TextBox, units: &[u16], cursor: i32) -> bool {
        if !self.validate(scope, draft) { return false; }
        let Some(text) = decode(units) else { self.active = None; return false; };
        let Some(cursor) = cursor_at(&text, cursor) else { self.active = None; return false; };
        let (a,b) = draft.selection();
        let room = MAX_CHARS - (draft.len() - (b-a));
        let text: String = text.chars().take(room).collect();
        let cursor = cursor.min(text.chars().count());
        let Some(s) = self.active.as_mut() else { return false; };
        s.preedit = (!text.is_empty()).then_some(Preedit { text, cursor });
        true
    }

    /// Prepare a transient display once before the immutable render pass.
    /// The caller draws only this returned value; never cache the preedit or
    /// the composite display in a shared measurement or persisted draft.
    pub fn display(&mut self, scope: Scope, draft: &TextBox) -> Option<Display> {
        if !self.validate(scope, draft) { return None; }
        let p = self.active.as_ref()?.preedit.as_ref()?;
        let (a,b) = draft.selection();
        let n = p.text.chars().count();
        let tail: String = draft.text.chars().skip(b).collect();
        Some(Display { text: draft.before(a) + &p.text + &tail,
            caret: a+p.cursor, marked: a..a+n })
    }

    pub fn commit(&mut self, scope: Scope, draft: &mut TextBox, units: &[u16]) -> Commit {
        if !self.active.as_ref().is_some_and(|s|s.scope == scope) { return Commit::Ignored; }
        // Consume before validating: a duplicate or stale result can never
        // insert again, including after a malformed result or cancellation.
        let s = self.active.take().unwrap();
        if s.baseline != *draft { return Commit::Ignored; }
        let Some(text) = decode(units) else { return Commit::Ignored; };
        // Empty native results are cancellation, not deletion of selection.
        if !text.is_empty() { draft.insert(&text); }
        Commit::Accepted { changed: draft.text != s.baseline.text }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scope(input: isize, serial:u64, field:u32) -> Scope {
        Scope::new(input,serial,field,Privacy::Ordinary).unwrap()
    }
    fn u(s:&str)->Vec<u16>{s.encode_utf16().collect()}

    #[test]
    fn preedit_visually_replaces_selection_but_cancel_keeps_original() {
        let mut t = TextBox::new("明天😀看牙");
        t.place(2,false);
        t.place(3,true);
        let before=t.clone();
        let key=scope(8,1,1);
        let mut m=Model::default();
        assert!(m.begin(key,&t));
        assert!(m.update(key,&t,&u("xia'wu"),3));
        let d=m.display(key,&t).unwrap();
        assert_eq!((d.text.as_str(),d.caret,d.marked),("明天xia'wu看牙",5,2..8));
        assert_eq!(t,before);
        m.end(key);
        assert!(m.display(key,&t).is_none());
        assert_eq!(m.commit(key,&mut t,&u("下午")),Commit::Ignored);
        assert_eq!(t,before);
    }

    #[test]
    fn valid_result_replaces_once_and_drops_transient_preview() {
        let mut t=TextBox::new("hello world");
        t.place(6,false);t.place(11,true);
        let key=scope(8,1,1);
        let mut m=Model::default();
        assert!(m.begin(key,&t));
        assert!(m.update(key,&t,&u("shi'jie"),3));
        assert_eq!(m.display(key,&t).unwrap().text,"hello shi'jie");
        assert_eq!(t.text,"hello world");
        assert_eq!(m.commit(key,&mut t,&u("世界")),Commit::Accepted{changed:true});
        assert_eq!((t.text.as_str(),t.caret,t.anchor),("hello 世界",8,8));
        assert!(m.display(key,&t).is_none());
        assert_eq!(m.commit(key,&mut t,&u("世界")),Commit::Ignored);
        assert!(!m.begin(key,&t));
        let next=scope(8,2,1);
        assert!(m.begin(next,&t));
        assert_eq!(m.commit(next,&mut t,&[]),Commit::Accepted{changed:false});
    }

    #[test]
    fn exact_scope_and_draft_reject_late_or_unrelated_results() {
        let mut t=TextBox::new("one");
        let mut m=Model::default();
        let old=scope(8,1,0);let now=scope(9,2,1);
        assert!(m.begin(old,&t));assert!(m.begin(now,&t));
        for other in [old,scope(8,2,1),scope(9,2,2)] {
            assert!(!m.update(other,&t,&u("x"),1));
            assert_eq!(m.commit(other,&mut t,&u("x")),Commit::Ignored);
            m.end(other);
        }
        assert!(m.composing(now,&t));assert!(!m.begin(old,&t));
        t.place(1,false);
        assert_eq!(m.commit(now,&mut t,&u("x")),Commit::Ignored);
        assert_eq!(t.text,"one");
        let third=scope(9,3,1);assert!(m.begin(third,&t));m.revoke();
        assert!(!m.begin(third,&t));
        assert_eq!(m.commit(third,&mut t,&u("x")),Commit::Ignored);
        assert!(Scope::new(0,4,0,Privacy::Ordinary).is_none());
        assert!(Scope::new(9,0,0,Privacy::Ordinary).is_none());
        assert!(Scope::new(9,4,2,Privacy::Sensitive).is_none());
    }

    #[test]
    fn observed_draft_change_retires_serial_even_if_original_returns() {
        let original=TextBox::new("one");
        for (review,serial) in [(0,1),(1,2),(2,3)] {
            let mut t=original.clone();
            let key=scope(8,serial,1);
            let mut m=Model::default();
            assert!(m.begin(key,&t));
            assert!(m.update(key,&t,&u("中"),1));
            // An unrelated queued event may be carrying an arbitrary draft.
            let foreign=scope(9,serial,1);
            t.place(1,false);
            assert!(!m.validate(foreign,&t));
            assert!(m.display(foreign,&t).is_none());
            t=original.clone();
            assert!(m.composing(key,&t));
            assert!(m.display(key,&t).is_some());
            // The currently scoped draft changed (text or selection). Once
            // this is observed, a later exact restoration cannot revive it.
            t.place(1,false);
            if review == 0 { assert!(!m.composing(key,&t)); }
            else if review == 1 { assert!(m.display(key,&t).is_none()); }
            else { assert!(!m.validate(key,&t)); }
            t=original.clone();
            assert!(!m.composing(key,&t));
            assert!(m.display(key,&t).is_none());
            assert!(!m.begin(key,&t));
            assert_eq!(m.commit(key,&mut t,&u("中")),Commit::Ignored);
            assert_eq!(t,original);
        }
    }

    #[test]
    fn malformed_native_buffers_and_utf16_cursor_fail_closed() {
        for (required,received) in [(-1,0),(2,-1),(3,2),(4,3),(2,4),(8002,2)] {
            assert_eq!(read_len(required,received),None);
        }
        assert_eq!(read_len(8,4),Some(2));
        let t=TextBox::new("a");
        let key=scope(1,1,1);
        let mut m=Model::default();assert!(m.begin(key,&t));
        let value=u("中😀字");
        assert!(m.update(key,&t,&value,3));
        let d=m.display(key,&t).unwrap();assert_eq!((d.text.as_str(),d.caret),("a中😀字",3));
        assert!(!m.update(key,&t,&value,2)); // cursor inside surrogate
        assert!(m.display(key,&t).is_none());
        for (n,units,pos) in [(2,vec![0xd800],1),(3,vec![65],-1),(4,vec![65],2),
            (5,vec![10],1),(6,vec![65;MAX_UTF16_UNITS+1],0),(7,vec![65;MAX_CHARS+1],0)] {
            let k=scope(1,n,1);assert!(m.begin(k,&t));assert!(!m.update(k,&t,&units,pos));
            assert!(m.display(k,&t).is_none());
        }
    }

    #[test]
    fn preview_and_commit_share_the_existing_two_thousand_character_limit() {
        let mut t=TextBox::new(&"a".repeat(MAX_CHARS-1));
        let key=scope(23,1,1);
        let mut m=Model::default();assert!(m.begin(key,&t));
        let u=u("😀中");
        assert!(m.update(key,&t,&u,3));
        let d=m.display(key,&t).unwrap();
        assert_eq!(d.text.chars().count(),MAX_CHARS);
        assert!(d.text.ends_with('😀'));
        assert_eq!(d.caret,MAX_CHARS);
        assert_eq!(m.commit(key,&mut t,&u),Commit::Accepted{changed:true});
        assert_eq!(t.text,d.text);
    }
}
