//! Wi-Fi connection attempts must never replace/delete a saved Windows profile.
//! New credentials are used in an exact temporary connection; only its confirmed
//! successful association may add a per-user profile with overwrite disabled.
use super::{Wifi,scan_model::{self,Freshness,Notice,ScanTransport}};
use std::sync::{atomic::{AtomicBool,Ordering},mpsc::{Receiver,SyncSender,sync_channel,RecvTimeoutError}};
use std::time::Duration;
use std::ffi::c_void;
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Signature {
    raw: Vec<u8>,
    secure: bool,
    auth: DOT11_AUTH_ALGORITHM,
    cipher: DOT11_CIPHER_ALGORITHM,
    bss: DOT11_BSS_TYPE,
}
#[derive(Clone, Debug)]
struct Candidate {
    view: Wifi,
    signature: Signature,
    connectable: bool,
}
#[path = "net_wifi_security.rs"]
mod security_model;
use security_model::NewSecurity;
/// No Debug or Clone for a credential. Lifetime is bounded by the current attempt.
/// Volatile wipe of this owned UTF-8 String; OS/API or allocator copies outside our
/// ownership cannot be promised wiped. Never log, persist or fetch saved passwords.
struct Secret(String);
impl Drop for Secret {
    fn drop(&mut self) {
        unsafe {
            for byte in self.0.as_mut_vec() {
                std::ptr::write_volatile(byte, 0);
            }
        }
    }
}
pub(super) fn discard_password(password:Option<String>){drop(password.map(Secret));}
struct ProfileXml(String);
impl Drop for ProfileXml {
    fn drop(&mut self) {
        unsafe {
            for byte in self.0.as_mut_vec() {
                std::ptr::write_volatile(byte, 0);
            }
        }
    }
}
struct WideXml(Vec<u16>);
impl WideXml {
    fn new(s: &ProfileXml) -> Self {
        Self(s.0.encode_utf16().chain(std::iter::once(0)).collect())
    }
    fn ptr(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }
}
impl Drop for WideXml {
    fn drop(&mut self) {
        for c in &mut self.0 {
            unsafe {
                std::ptr::write_volatile(c, 0);
            }
        }
    }
}
enum Mode {
    Saved,
    Temporary { security: NewSecurity, password: Option<Secret> },
}
struct Intent {
    interface: GUID,
    display: String,
    signature: Signature,
    profile: String,
    mode: Mode,
}
#[derive(Clone, Debug)]
struct Association {
    interface: GUID,
    signature: Signature,
    profile: String,
    temporary: bool,
}
impl Intent {
    fn matches(&self, a: &Association) -> bool {
        if self.interface != a.interface || self.profile != a.profile || self.signature.raw != a.signature.raw {
            return false;
        }
        match &self.mode {
            // A new temporary profile's measured security must exactly match
            // its intended request before we may add it to Windows profiles.
            Mode::Temporary { .. } => a.temporary && self.signature == a.signature,
            // A saved profile is already approved/negotiated by Windows. Only
            // its success status may accept a compatible AES cipher. It never
            // becomes eligible for saving; auth/security/BSS must still match.
            Mode::Saved => {
                !a.temporary
                    && self.signature.secure == a.signature.secure
                    && self.signature.auth == a.signature.auth
                    && self.signature.bss == a.signature.bss
                    && (self.signature.cipher == a.signature.cipher || (self.signature.secure && aes_cipher(self.signature.cipher) && aes_cipher(a.signature.cipher)))
            }
        }
    }
    fn temporary_xml(&self, name: &str) -> Option<ProfileXml> {
        let Mode::Temporary { security, password } = &self.mode else { return None };
        profile_xml(name, &self.signature.raw, *security, password.as_ref().map(|p| p.0.as_str()))
    }
}
fn label(raw: &[u8]) -> Option<String> {
    // Refuse hidden/invalid-byte/control labels rather than conflate two networks
    // through a lossy name. SSID identity in all requests is the actual raw bytes.
    let name = std::str::from_utf8(raw).ok()?;
    (!name.is_empty() && raw.len() <= 32 && !name.chars().any(char::is_control)).then(|| name.to_owned())
}
fn aes_cipher(cipher: DOT11_CIPHER_ALGORITHM) -> bool {
    matches!(cipher, DOT11_CIPHER_ALGO_CCMP | DOT11_CIPHER_ALGO_CCMP_256 | DOT11_CIPHER_ALGO_GCMP | DOT11_CIPHER_ALGO_GCMP_256)
}
fn security(s: &Signature) -> Option<NewSecurity> {
    if s.bss != dot11_BSS_type_infrastructure {
        return None;
    }
    match (s.secure, s.auth, s.cipher) {
        (false, DOT11_AUTH_ALGO_80211_OPEN, DOT11_CIPHER_ALGO_NONE) => Some(NewSecurity::Open),
        (true, DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_CCMP) => Some(NewSecurity::Wpa2),
        (true, DOT11_AUTH_ALGO_WPA3_SAE, DOT11_CIPHER_ALGO_CCMP) => Some(NewSecurity::Wpa3),
        _ => None, // existing exact Windows profiles work; do not invent a new unsupported security type.
    }
}
fn choose(interface: GUID, candidates: &[Candidate], ssid: &str, password: Option<Secret>, nonce: &str) -> Option<Intent> {
    let mut rows = candidates.iter().filter(|c| c.view.ssid == ssid);
    let first = rows.next()?;
    // The shell sends only a display name. Do not guess which identically named
    // security/SSID or saved profile the user meant when the inventory disagrees.
    if first.signature.bss != dot11_BSS_type_infrastructure {
        return None;
    }
    let mut saved: Option<&str> = None;
    let mut connectable = false;
    for row in std::iter::once(first).chain(rows) {
        if row.signature != first.signature {
            return None;
        }
        connectable |= row.connectable;
        if row.view.known {
            if row.view.profile.is_empty() {
                return None;
            }
            if saved.is_some_and(|p| p != row.view.profile) {
                return None;
            }
            saved = Some(&row.view.profile);
        }
    }
    if !connectable {
        return None;
    }
    let mode = if let Some(password) = password {
        let security = security(&first.signature)?;
        security.credentials(&password.0)?;
        Mode::Temporary { security, password: Some(password) }
    } else if saved.is_some() {
        Mode::Saved
    } else if security(&first.signature) == Some(NewSecurity::Open) {
        Mode::Temporary { security: NewSecurity::Open, password: None }
    } else {
        return None;
    };
    let profile = match &mode {
        Mode::Saved => saved?.to_owned(),
        Mode::Temporary { .. } => {
            if nonce.len() != 32 || !nonce.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            // A unique temp name correlates observed connection to this exact
            // attempt; never reuse the normal SSID/saved name for correlation.
            format!("{ssid} (Smooth {nonce})")
        }
    };
    Some(Intent { interface, display: ssid.into(), signature: first.signature.clone(), profile, mode })
}
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}
fn profile_xml(name: &str, raw: &[u8], security: NewSecurity, password: Option<&str>) -> Option<ProfileXml> {
    if name.is_empty() || name.encode_utf16().count() >= 256 || name.chars().any(char::is_control) || raw.is_empty() || raw.len() > 32 {
        return None;
    }
    let (auth, enc, mode, key) = match (security, password) {
        (NewSecurity::Open, None) => ("open", "none", "manual", ProfileXml(String::new())),
        (NewSecurity::Wpa2 | NewSecurity::Wpa3, Some(p)) => {
            let (auth, key_type) = security.credentials(p)?;
            let escaped = Secret(xml_escape(p));
            (auth, "AES", "auto", ProfileXml(format!("<sharedKey><keyType>{key_type}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", escaped.0)))
        }
        _ => return None,
    };
    let bytes: String = raw.iter().map(|b| format!("{b:02X}")).collect();
    let name = xml_escape(name);
    Some(ProfileXml(format!("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{name}</name><SSIDConfig><SSID><hex>{bytes}</hex></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>{mode}</connectionMode><MSM><security><authEncryption><authentication>{auth}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption>{}</security></MSM></WLANProfile>",key.0)))
}
/// Persist the intended exact XML once. The callback exposes only add-new, never
/// overwrite/delete. Name collision gets one alternate unique-name add attempt.
fn persist_new(intent: &Intent, mut add: impl FnMut(&ProfileXml) -> u32) -> bool {
    let Some(xml) = intent.temporary_xml(&intent.display) else {
        return false;
    };
    match add(&xml) {
        0 => true,
        code if code == ERROR_ALREADY_EXISTS.0 => intent.temporary_xml(&intent.profile).is_some_and(|xml| add(&xml) == ERROR_SUCCESS.0),
        _ => false,
    }
}
fn nonce() -> Option<String> {
    let mut b = [0u8; 16];
    unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_ok().then(|| b.iter().map(|n| format!("{n:02x}")).collect())
}

trait Transport {
    fn interface(&self) -> GUID;
    fn candidates(&self) -> Result<Vec<Candidate>, u32>;
    fn connect(&self, intent: &Intent) -> bool;
    fn current(&self) -> Option<Association>;
    // Only called for the exact current successful *temporary* intent. No
    // replacement/saved-password read/delete command exists in this interface.
    fn persist(&self, intent: &Intent);
}
struct Pending {
    generation: u64,
    intent: Intent,
}
#[derive(Default)]
pub(super) struct Flow {
    generation: u64,
    pending: Option<Pending>,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Poll {
    Stale,
    Waiting,
    Connected,
    Failed(String),
}
impl Flow {
    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }
    fn begin_with<T: Transport>(&mut self, t: Option<&T>, ssid: &str, password: Option<String>, nonce: &str) -> Option<u64> {
        self.cancel();
        let generation = self.generation.checked_add(1)?;
        self.generation = generation;
        let password = password.map(Secret);
        let t = t?;
        let rows = t.candidates().ok()?;
        let intent = choose(t.interface(), &rows, ssid, password, nonce)?;
        if !t.connect(&intent) {
            return None;
        }
        self.pending = Some(Pending { generation, intent });
        Some(generation)
    }
    pub(super) fn begin(&mut self, t: Option<&Wlan>, ssid: &str, password: Option<String>) -> Option<u64> {
        // A failed RNG is allowed only for an existing exact profile; no new
        // temporary profile can be synthesized without a unique nonce.
        self.begin_with(t, ssid, password, &nonce().unwrap_or_default())
    }
    pub(super) fn interface(&self, generation: u64) -> Option<GUID> {
        self.pending.as_ref().filter(|p| p.generation == generation).map(|p| p.intent.interface)
    }
    fn poll_with<T: Transport>(&mut self, generation: u64, last: bool, t: Option<&T>) -> Poll {
        let Some(p) = self.pending.as_ref().filter(|p| p.generation == generation) else {
            return Poll::Stale;
        };
        if let Some(t) = t.filter(|t| t.interface() == p.intent.interface) {
            if t.current().is_some_and(|a| p.intent.matches(&a)) {
                let p = self.pending.take().unwrap();
                // Only one confirmed saving attempt. An external interface switch
                // after confirmation cannot alter the exact XML we submit.
                if matches!(&p.intent.mode, Mode::Temporary { .. }) {
                    t.persist(&p.intent);
                }
                return Poll::Connected;
            }
        }
        if last {
            let p = self.pending.take().unwrap();
            Poll::Failed(p.intent.display)
        } else {
            Poll::Waiting
        }
    }
    pub(super) fn poll(&mut self, generation: u64, last: bool, t: Option<&Wlan>) -> Poll {
        self.poll_with(generation, last, t)
    }
}

struct WlanMemory(*mut c_void);
impl Drop for WlanMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WlanFreeMemory(self.0);
            }
        }
    }
}
pub(super) struct Wlan {
    handle: HANDLE,
    pub(super) interface: GUID,
}
impl Wlan {
    pub(super) fn open(preferred: Option<GUID>) -> Option<Self> {
        unsafe {
            let (mut v, mut h) = (0, HANDLE::default());
            if WlanOpenHandle(2, None, &mut v, &mut h) != 0 {
                return None;
            }
            let mut w = Self { handle: h, interface: GUID::default() };
            let mut ptr = std::ptr::null_mut();
            if WlanEnumInterfaces(h, None, &mut ptr) != 0 || ptr.is_null() {
                return None;
            }
            let _memory = WlanMemory(ptr.cast());
            let count = (*ptr).dwNumberOfItems as usize;
            if count == 0 || count > 256 {
                return None;
            }
            let rows = std::slice::from_raw_parts((*ptr).InterfaceInfo.as_ptr(), count);
            let selected = if let Some(id) = preferred { rows.iter().find(|r| r.InterfaceGuid == id)? } else { rows.iter().find(|r| r.isState == wlan_interface_state_connected).unwrap_or(&rows[0]) };
            w.interface = selected.InterfaceGuid;
            Some(w)
        }
    }
    pub(super) fn scan(&self) -> Result<(), u32> {
        let code = unsafe { WlanScan(self.handle, &self.interface, None, None, None) };
        if code == ERROR_SUCCESS.0 {
            Ok(())
        } else {
            Err(code)
        }
    }
    pub(super) fn list(&self) -> Result<Vec<Wifi>, u32> {
        self.candidates().map(views)
    }
    pub(super) fn disconnect(&self,ssid:&str)->bool {
        // A queued click on a previously connected row should not disconnect
        // a different current association on the same verified adapter.
        self.current().is_some_and(|a|a.interface==self.interface && label(&a.signature.raw).as_deref()==Some(ssid))
            && unsafe {WlanDisconnect(self.handle,&self.interface,None)}==ERROR_SUCCESS.0
    }
    fn close(&mut self)->bool {
        let handle=std::mem::take(&mut self.handle);
        handle.is_invalid() || unsafe {WlanCloseHandle(handle,None)}==ERROR_SUCCESS.0
    }
    fn save_new(&self, xml: &ProfileXml) -> u32 {
        let xml = WideXml::new(xml);
        let mut why = 0;
        // Fixed per-user and false overwrite; no profile deletion API at all.
        unsafe { WlanSetProfile(self.handle, &self.interface, WLAN_PROFILE_USER, xml.ptr(), PCWSTR::null(), false, None, &mut why) }
    }
}
impl Drop for Wlan {
    fn drop(&mut self) {let _=self.close();}
}

struct ScanContext {
    interface:GUID,
    armed:AtomicBool,
    tx:SyncSender<Notice>,
}
/// The callback reads only the event type and interface GUID, never pData,
/// SSIDs or connection/credential information. It cannot block or call WLAN.
unsafe extern "system" fn scan_callback(data:*mut L2_NOTIFICATION_DATA,context:*mut c_void){
    let (Some(data),Some(ctx))=(unsafe{data.as_ref()},unsafe{(context as *const ScanContext).as_ref()}) else{return;};
    if let Some(notice)=scan_model::scan_notice(ctx.armed.load(Ordering::Acquire),data.NotificationSource==WLAN_NOTIFICATION_SOURCE_ACM,
        &ctx.interface,&data.InterfaceGuid,data.NotificationCode,wlan_notification_acm_scan_complete.0 as u32,
        wlan_notification_acm_scan_fail.0 as u32,ERROR_GEN_FAILURE.0){
        let _=ctx.tx.try_send(notice);
    }
}
/// Dedicated session retains the callback context and WLAN handle for the
/// entire wait/list operation. Drop unregisters/closes outside the callback;
/// Windows waits for callbacks to finish before releasing either registration.
struct ScanSession {wlan:Wlan,context:Option<Box<ScanContext>>,rx:Receiver<Notice>}
impl ScanSession {
    fn open(wlan:Wlan)->Result<Self,u32>{
        let (tx,rx)=sync_channel(1);
        let interface=wlan.interface;
        let context=Box::new(ScanContext{interface,armed:AtomicBool::new(false),tx});
        let session=Self{wlan,context:Some(context),rx};
        let pointer=session.context.as_deref().unwrap() as *const ScanContext;
        let code=unsafe {WlanRegisterNotification(session.wlan.handle,WLAN_NOTIFICATION_SOURCE_ACM,false,Some(scan_callback),Some(pointer.cast()),None,None)};
        if code!=ERROR_SUCCESS.0{return Err(code);}
        Ok(session)
    }
}
impl ScanTransport for ScanSession{
    type Rows=Vec<Wifi>;
    fn start(&mut self)->Result<(),u32>{
        let context=self.context.as_deref().ok_or(ERROR_INVALID_DATA.0)?;
        context.armed.store(true,Ordering::Release);
        let result=self.wlan.scan();
        if result.is_err(){context.armed.store(false,Ordering::Release);}
        result
    }
    fn wait(&mut self,limit:Duration)->Notice{
        let notice=match self.rx.recv_timeout(limit){Ok(n)=>n,Err(RecvTimeoutError::Timeout)=>Notice::TimedOut,Err(RecvTimeoutError::Disconnected)=>Notice::Failed(ERROR_GEN_FAILURE.0)};
        if let Some(ctx)=self.context.as_deref(){ctx.armed.store(false,Ordering::Release);}
        notice
    }
    fn list(&mut self)->Result<Self::Rows,u32>{self.wlan.list()}
}
impl Drop for ScanSession{
    fn drop(&mut self){
        if let Some(ctx)=self.context.as_deref(){ctx.armed.store(false,Ordering::Release);}
        let unregistered=unsafe{WlanRegisterNotification(self.wlan.handle,WLAN_NOTIFICATION_SOURCE_NONE,false,None,None,None,None)}==ERROR_SUCCESS.0;
        let closed=self.wlan.close();
        // Both APIs failing is not evidence the callback has finished. Prefer
        // a tiny inert context leak to a dangling pointer in OS callbacks.
        if !unregistered && !closed {if let Some(ctx)=self.context.take(){let _=Box::leak(ctx);}}
    }
}
/// Called solely by a bounded background scan worker. A known previous
/// adapter is opened exactly; no implicit switch to another after removal.
pub(super) fn scan_snapshot(preferred:Option<GUID>)->Option<Result<(GUID,Vec<Wifi>,Freshness),u32>>{
    let wlan=Wlan::open(preferred)?;let interface=wlan.interface;
    Some(ScanSession::open(wlan).and_then(|mut session|scan_model::collect(&mut session)).map(|(rows,freshness)|(interface,rows,freshness)))
}
fn views(rows: Vec<Candidate>) -> Vec<Wifi> {
    let mut out: Vec<Wifi> = vec![];
    for row in rows {
        let w = row.view;
        match out.iter_mut().find(|o| o.ssid == w.ssid) {
            Some(o) => {
                o.signal = o.signal.max(w.signal);
                o.known |= w.known;
                o.secure |= w.secure;
                o.connected |= w.connected;
                if o.profile.is_empty() {
                    o.profile = w.profile;
                }
            }
            None => out.push(w),
        }
    }
    out.sort_by_key(|w| (!w.connected, !w.known, std::cmp::Reverse(w.signal)));
    out
}
impl Transport for Wlan {
    fn interface(&self) -> GUID {
        self.interface
    }
    fn candidates(&self) -> Result<Vec<Candidate>, u32> {
        unsafe {
            let mut ptr = std::ptr::null_mut();
            let r = WlanGetAvailableNetworkList(self.handle, &self.interface, 0, None, &mut ptr);
            if r != 0 || ptr.is_null() {
                return Err(r);
            }
            let _memory = WlanMemory(ptr.cast());
            let count = (*ptr).dwNumberOfItems as usize;
            if count > 4096 {
                return Err(ERROR_INVALID_DATA.0);
            }
            let mut out = vec![];
            for n in std::slice::from_raw_parts((*ptr).Network.as_ptr(), count) {
                let len = n.dot11Ssid.uSSIDLength as usize;
                if len == 0 || len > 32 {
                    continue;
                }
                let raw = n.dot11Ssid.ucSSID[..len].to_vec();
                let Some(ssid) = label(&raw) else {
                    continue;
                };
                let secure = n.bSecurityEnabled.as_bool();
                out.push(Candidate {
                    view: Wifi { ssid, signal: n.wlanSignalQuality.min(100), secure, known: n.dwFlags & 2 != 0, connected: n.dwFlags & 1 != 0, profile: crate::util::text(&n.strProfileName) },
                    signature: Signature { raw, secure, auth: n.dot11DefaultAuthAlgorithm, cipher: n.dot11DefaultCipherAlgorithm, bss: n.dot11BssType },
                    connectable: n.bNetworkConnectable.as_bool(),
                });
            }
            Ok(out)
        }
    }
    fn connect(&self, intent: &Intent) -> bool {
        if intent.interface != self.interface {
            return false;
        }
        let mut raw = DOT11_SSID::default();
        raw.uSSIDLength = intent.signature.raw.len() as u32;
        raw.ucSSID[..intent.signature.raw.len()].copy_from_slice(&intent.signature.raw);
        let mode = match &intent.mode {
            Mode::Saved => wlan_connection_mode_profile,
            Mode::Temporary { .. } => wlan_connection_mode_temporary_profile,
        };
        let name = HSTRING::from(&intent.profile);
        let xml = intent.temporary_xml(&intent.profile).map(|xml| WideXml::new(&xml));
        if mode == wlan_connection_mode_temporary_profile && xml.is_none() {
            return false;
        }
        let profile = xml.as_ref().map_or(PCWSTR(name.as_ptr()), WideXml::ptr);
        let c = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: mode, strProfile: profile, pDot11Ssid: &mut raw, dot11BssType: dot11_BSS_type_infrastructure, ..Default::default() };
        (unsafe { WlanConnect(self.handle, &self.interface, &c, None) }) == ERROR_SUCCESS.0
    }
    fn current(&self) -> Option<Association> {
        unsafe {
            let mut len = 0;
            let mut ptr = std::ptr::null_mut();
            let code = WlanQueryInterface(self.handle, &self.interface, wlan_intf_opcode_current_connection, None, &mut len, &mut ptr, None);
            if code != 0 || ptr.is_null() {
                return None;
            }
            let _memory = WlanMemory(ptr);
            if len < (std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() as u32) {
                return None;
            }
            let a = &*ptr.cast::<WLAN_CONNECTION_ATTRIBUTES>();
            if a.isState != wlan_interface_state_connected {
                return None;
            }
            let assoc = &a.wlanAssociationAttributes;
            let sec = &a.wlanSecurityAttributes;
            let n = assoc.dot11Ssid.uSSIDLength as usize;
            if n == 0 || n > 32 {
                return None;
            }
            Some(Association {
                interface: self.interface,
                profile: crate::util::text(&a.strProfileName),
                temporary: a.wlanConnectionMode == wlan_connection_mode_temporary_profile,
                signature: Signature {
                    raw: assoc.dot11Ssid.ucSSID[..n].to_vec(),
                    secure: sec.bSecurityEnabled.as_bool(),
                    auth: sec.dot11AuthAlgorithm,
                    cipher: sec.dot11CipherAlgorithm,
                    bss: assoc.dot11BssType,
                },
            })
        }
    }
    fn persist(&self, intent: &Intent) {
        if intent.interface != self.interface || !matches!(&intent.mode, Mode::Temporary { .. }) {
            return;
        }
        // Preserve Windows' friendly profile name when available. If name is
        // already occupied (including another older profile), add the unique
        // successfully connected profile under its own name, never overwrite.
        let _ = persist_new(intent, |xml| self.save_new(xml));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    const TOKEN: &str = "0123456789abcdef0123456789abcdef";
    fn candidate(name: &str, secure: bool, known: Option<&str>) -> Candidate {
        let (auth, cipher) = if secure { (DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_CCMP) } else { (DOT11_AUTH_ALGO_80211_OPEN, DOT11_CIPHER_ALGO_NONE) };
        Candidate {
            view: Wifi { ssid: name.into(), secure, known: known.is_some(), profile: known.unwrap_or_default().into(), ..Default::default() },
            signature: Signature { raw: name.as_bytes().to_vec(), secure, auth, cipher, bss: dot11_BSS_type_infrastructure },
            connectable: true,
        }
    }
    struct Fake {
        id: GUID,
        rows: Vec<Candidate>,
        accepted: Cell<bool>,
        current: RefCell<Option<Association>>,
        commands: RefCell<Vec<(&'static str, String)>>,
    }
    impl Fake {
        fn new(id: u128, rows: Vec<Candidate>) -> Self {
            Self { id: GUID::from_u128(id), rows, accepted: Cell::new(true), current: RefCell::new(None), commands: RefCell::new(vec![]) }
        }
    }
    impl Transport for Fake {
        fn interface(&self) -> GUID {
            self.id
        }
        fn candidates(&self) -> Result<Vec<Candidate>, u32> {
            Ok(self.rows.clone())
        }
        fn connect(&self, p: &Intent) -> bool {
            self.commands.borrow_mut().push((if matches!(&p.mode, Mode::Saved) { "saved" } else { "temporary" }, p.profile.clone()));
            self.accepted.get()
        }
        fn current(&self) -> Option<Association> {
            self.current.borrow().clone()
        }
        fn persist(&self, p: &Intent) {
            self.commands.borrow_mut().push(("persist-new", p.profile.clone()));
        }
    }
    fn association(f: &Flow) -> Association {
        let p = &f.pending.as_ref().unwrap().intent;
        Association { interface: p.interface, signature: p.signature.clone(), profile: p.profile.clone(), temporary: matches!(&p.mode, Mode::Temporary { .. }) }
    }
    fn sae(name: &str, known: Option<&str>) -> Candidate {
        let mut row = candidate(name, true, known);
        row.signature.auth = DOT11_AUTH_ALGO_WPA3_SAE;
        row
    }
    #[test]
    fn sae_temporary_association_cannot_downgrade_or_reuse_saved_profile() {
        let row = sae("Network", Some("old saved"));
        let t = Fake::new(1, vec![row.clone()]);
        let mut f = Flow::default();
        let g = f.begin_with(Some(&t), "Network", Some("fixture-pass".into()), TOKEN).unwrap();
        let intent = &f.pending.as_ref().unwrap().intent;
        assert!(matches!(intent.mode, Mode::Temporary { security: NewSecurity::Wpa3, .. }));
        let xml = intent.temporary_xml(&intent.profile).unwrap();
        assert!(xml.0.contains("<authentication>WPA3SAE</authentication>") && xml.0.contains("<encryption>AES</encryption>")
            && xml.0.contains("<keyType>passPhrase</keyType>") && !xml.0.contains("transitionMode") && !xml.0.contains("WPA2PSK"));
        let exact = association(&f);
        for bad in [
            Association { signature: Signature { auth: DOT11_AUTH_ALGO_RSNA_PSK, ..exact.signature.clone() }, ..exact.clone() },
            Association { signature: Signature { cipher: DOT11_CIPHER_ALGO_GCMP, ..exact.signature.clone() }, ..exact.clone() },
            Association { interface: GUID::from_u128(2), ..exact.clone() },
            Association { profile: "old saved".into(), ..exact.clone() },
        ] {
            *t.current.borrow_mut() = Some(bad);
            assert_eq!(f.poll_with(g, false, Some(&t)), Poll::Waiting);
            assert!(t.commands.borrow().iter().all(|c| c.0 != "persist-new"));
        }
        *t.current.borrow_mut() = Some(exact);
        assert_eq!(f.poll_with(g, false, Some(&t)), Poll::Connected);
        assert_eq!(t.commands.borrow().iter().map(|c| c.0).collect::<Vec<_>>(), ["temporary", "persist-new"]);
        // Existing Windows saved profile remains a separate read-only choice.
        let saved = f.begin_with(Some(&t), "Network", None, TOKEN).unwrap();
        *t.current.borrow_mut() = Some(association(&f));
        assert_eq!(f.poll_with(saved, false, Some(&t)), Poll::Connected);
        assert_eq!(t.commands.borrow().last().unwrap().0, "saved");
    }
    #[test]
    fn sae_security_and_password_are_never_guessed() {
        let row = sae("Network", None);
        let t = Fake::new(1, vec![row.clone()]);
        let mut f = Flow::default();
        assert!(f.begin_with(Some(&t), "Network", Some("a".repeat(64)), TOKEN).is_none());
        assert!(f.begin_with(Some(&t), "Network", None, TOKEN).is_none());
        // WPA2/WPA3 transition ambiguity still requires an exact single signature;
        // no choosing the strongest/weakest or guessing from the display SSID.
        let mixed = Fake::new(1, vec![row.clone(), candidate("Network", true, None)]);
        assert!(f.begin_with(Some(&mixed), "Network", Some("fixture-pass".into()), TOKEN).is_none());
        for (auth,cipher) in [(DOT11_AUTH_ALGO_WPA3_SAE, DOT11_CIPHER_ALGO_TKIP), (DOT11_AUTH_ALGO_WPA3_SAE, DOT11_CIPHER_ALGO_GCMP),
            (DOT11_AUTH_ALGO_WPA_PSK, DOT11_CIPHER_ALGO_CCMP), (DOT11_AUTH_ALGO_RSNA, DOT11_CIPHER_ALGO_CCMP), (DOT11_AUTH_ALGO_WPA3_ENT, DOT11_CIPHER_ALGO_CCMP)] {
            let mut unsupported = row.clone();
            unsupported.signature.auth = auth;
            unsupported.signature.cipher = cipher;
            let unsupported = Fake::new(1, vec![unsupported]);
            assert!(f.begin_with(Some(&unsupported), "Network", Some("fixture-pass".into()), TOKEN).is_none());
            assert!(unsupported.commands.borrow().is_empty());
        }
        assert!(t.commands.borrow().is_empty() && mixed.commands.borrow().is_empty());
    }

    #[test]
    fn failure_never_saves_and_old_checks_cannot_touch_new_attempt() {
        let t = Fake::new(1, vec![candidate("Network", true, Some("old saved")), candidate("Other", true, None)]);
        let mut f = Flow::default();
        let old = f.begin_with(Some(&t), "Network", Some("fixture-pass".into()), TOKEN).unwrap();
        assert_eq!(f.poll_with(old, false, Some(&t)), Poll::Waiting);
        let new = f.begin_with(Some(&t), "Other", Some("fixture-pass".into()), "1123456789abcdef0123456789abcdef").unwrap();
        *t.current.borrow_mut() = Some(association(&f));
        assert_eq!(f.poll_with(old, true, Some(&t)), Poll::Stale);
        assert_eq!(f.poll_with(new, false, Some(&t)), Poll::Connected);
        assert_eq!(f.poll_with(new, true, Some(&t)), Poll::Stale);
        assert_eq!(t.commands.borrow().iter().map(|c| c.0).collect::<Vec<_>>(), ["temporary", "temporary", "persist-new"]);
        let fail = f.begin_with(Some(&t), "Network", Some("fixture-pass".into()), TOKEN).unwrap();
        assert_eq!(f.poll_with(fail, true, Some(&t)), Poll::Failed("Network".into()));
        assert_eq!(t.commands.borrow().iter().filter(|c| c.0 == "persist-new").count(), 1);
    }
    #[test]
    fn confirmed_exact_temporary_identity_is_required_for_saving() {
        let t = Fake::new(1, vec![candidate("Network", true, None)]);
        let mut f = Flow::default();
        let g = f.begin_with(Some(&t), "Network", Some("fixture-pass".into()), TOKEN).unwrap();
        let exact = association(&f);
        for bad in [
            Association { interface: GUID::from_u128(2), ..exact.clone() },
            Association { profile: "unrelated profile".into(), ..exact.clone() },
            Association { temporary: false, ..exact.clone() },
            Association { signature: Signature { raw: b"wrong".to_vec(), ..exact.signature.clone() }, ..exact.clone() },
            Association { signature: Signature { auth: DOT11_AUTH_ALGO_80211_OPEN, ..exact.signature.clone() }, ..exact.clone() },
        ] {
            *t.current.borrow_mut() = Some(bad);
            assert_eq!(f.poll_with(g, false, Some(&t)), Poll::Waiting);
        }
        let other = Fake::new(2, vec![]);
        *other.current.borrow_mut() = Some(exact.clone());
        assert_eq!(f.poll_with(g, false, Some(&other)), Poll::Waiting);
        assert_eq!(t.commands.borrow().len(), 1);
        *t.current.borrow_mut() = Some(exact);
        assert_eq!(f.poll_with(g, false, Some(&t)), Poll::Connected);
        assert_eq!(t.commands.borrow().len(), 2);
    }
    #[test]
    fn saved_and_cancelled_attempts_never_persist() {
        let t = Fake::new(1, vec![candidate("Network", true, Some("old saved"))]);
        let mut f = Flow::default();
        let g = f.begin_with(Some(&t), "Network", None, TOKEN).unwrap();
        *t.current.borrow_mut() = Some(association(&f));
        assert_eq!(f.poll_with(g, true, Some(&t)), Poll::Connected);
        assert_eq!(*t.commands.borrow(), [("saved", "old saved".into())]);
        let g = f.begin_with(Some(&t), "Network", Some("fixture-pass".into()), TOKEN).unwrap();
        f.cancel();
        assert_eq!(f.poll_with(g, true, Some(&t)), Poll::Stale);
        t.accepted.set(false);
        assert!(f.begin_with(Some(&t), "Network", Some("fixture-pass".into()), TOKEN).is_none());
        assert!(t.commands.borrow().iter().all(|c| c.0 != "persist-new"));
    }
    #[test]
    fn saved_profile_compatible_aes_negotiation_is_success_without_saving() {
        let t = Fake::new(1, vec![candidate("Network", true, Some("old saved"))]);
        let mut f = Flow::default();
        let saved = f.begin_with(Some(&t), "Network", None, TOKEN).unwrap();
        let exact = association(&f);
        // Neither a security downgrade nor a different temporary profile can
        // confirm the saved intent, even when the requested name/SSID match.
        for bad in [
            Association { signature: Signature { cipher: DOT11_CIPHER_ALGO_TKIP, ..exact.signature.clone() }, ..exact.clone() },
            Association { signature: Signature { auth: DOT11_AUTH_ALGO_80211_OPEN, ..exact.signature.clone() }, ..exact.clone() },
            Association { temporary: true, ..exact.clone() },
        ] {
            *t.current.borrow_mut() = Some(bad);
            assert_eq!(f.poll_with(saved, false, Some(&t)), Poll::Waiting);
        }
        // Windows selected another valid AES variant of the saved connection.
        *t.current.borrow_mut() = Some(Association { signature: Signature { cipher: DOT11_CIPHER_ALGO_GCMP, ..exact.signature.clone() }, ..exact });
        assert_eq!(f.poll_with(saved, false, Some(&t)), Poll::Connected);
        assert_eq!(*t.commands.borrow(), [("saved", "old saved".into())]);
        let temp = f.begin_with(Some(&t), "Network", Some("fixture-pass".into()), TOKEN).unwrap();
        let exact = association(&f);
        *t.current.borrow_mut() = Some(Association { signature: Signature { cipher: DOT11_CIPHER_ALGO_GCMP, ..exact.signature.clone() }, ..exact });
        assert_eq!(f.poll_with(temp, false, Some(&t)), Poll::Waiting);
        assert!(t.commands.borrow().iter().all(|c| c.0 != "persist-new"));
    }
    #[test]
    fn security_collision_and_invalid_credentials_refuse_to_guess() {
        let secure = candidate("Network", true, None);
        let open = candidate("Network", false, None);
        let t = Fake::new(1, vec![secure.clone(), open]);
        let mut f = Flow::default();
        assert!(f.begin_with(Some(&t), "Network", Some("fixture-pass".into()), TOKEN).is_none());
        assert!(t.commands.borrow().is_empty());
        let t = Fake::new(1, vec![secure]);
        for password in ["", "short", "🦊🦊🦊🦊"] {
            assert!(f.begin_with(Some(&t), "Network", Some(password.into()), TOKEN).is_none());
        }
        assert!(f.begin_with(Some(&t), "Network", None, TOKEN).is_none());
        assert!(t.commands.borrow().is_empty());
        let t = Fake::new(1, vec![candidate("Network", true, Some("saved one")), candidate("Network", true, Some("saved two"))]);
        assert!(f.begin_with(Some(&t), "Network", None, TOKEN).is_none());
    }
    #[test]
    fn new_profile_collision_only_adds_unique_intended_profile() {
        let intent = choose(GUID::from_u128(1), &[candidate("Network", true, Some("old saved"))], "Network", Some(Secret("fixture-pass".into())), TOKEN).unwrap();
        let mut names = Vec::new();
        assert!(persist_new(&intent, |xml| {
            assert!(xml.0.contains("<hex>4E6574776F726B</hex>"));
            let name = xml.0.split_once("<name>").unwrap().1.split_once("</name>").unwrap().0.to_owned();
            names.push(name);
            if names.len() == 1 {
                ERROR_ALREADY_EXISTS.0
            } else {
                ERROR_SUCCESS.0
            }
        }));
        assert_eq!(names, ["Network".to_owned(), intent.profile.clone()]);
        let mut calls = 0;
        assert!(!persist_new(&intent, |_| {
            calls += 1;
            ERROR_ACCESS_DENIED.0
        }));
        assert_eq!(calls, 1);
        let known = choose(GUID::from_u128(1), &[candidate("Network", true, Some("old saved"))], "Network", None, TOKEN).unwrap();
        assert!(!persist_new(&known, |_| panic!("must never save an existing profile")));
    }
    #[test]
    fn exact_ssid_bytes_and_xml_escaping() {
        let name = "a<b>&\"c";
        let xml = profile_xml(name, name.as_bytes(), NewSecurity::Wpa2, Some("fixture&<p")).unwrap();
        assert!(xml.0.contains("<name>a&lt;b&gt;&amp;&quot;c</name>") && xml.0.contains("<hex>613C623E262263</hex>") && xml.0.contains("<keyMaterial>fixture&amp;&lt;p</keyMaterial>"));
        let sae = profile_xml(name, name.as_bytes(), NewSecurity::Wpa3, Some("fixture&<p")).unwrap();
        assert!(sae.0.contains("<authentication>WPA3SAE</authentication>") && sae.0.contains("<keyType>passPhrase</keyType>") && sae.0.contains("<keyMaterial>fixture&amp;&lt;p</keyMaterial>"));
        assert!(profile_xml("Network", b"Network", NewSecurity::Wpa3, Some(&"a".repeat(64))).is_none());
        assert!(profile_xml("Network", b"Network", NewSecurity::Wpa2, Some(&"a".repeat(64))).unwrap().0.contains("<keyType>networkKey</keyType>"));
        let open = profile_xml("Network", b"Network", NewSecurity::Open, None).unwrap();
        assert!(!open.0.contains("sharedKey") && open.0.contains(">manual<"));
        assert!(profile_xml("Network", b"Network", NewSecurity::Wpa2, Some("")).is_none());
        assert!(profile_xml("Network", b"Network", NewSecurity::Open, Some("password")).is_none());
        assert!(label(&[0xff]).is_none());
        assert!(label(b"x\0y").is_none());
    }
}
