//! Optional personal Spotify Web API session. No client secret or shared backend.
use smooth_core::i18n::tr;
use crate::spotify_reads::{Denial, LikedRead, PlayerIssue, ReadAccess};
use crate::app::file;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use serde_json::{json, Value};
use smooth_core::search::encode;
use smooth_platform::{util, web};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{LocalFree, HLOCAL},
    Security::Cryptography::*,
};
#[path="spotify_auth_lifecycle.rs"] mod lifecycle;
pub use lifecycle::Ticket;
#[cfg(test)]
pub(crate) fn fixture_ticket()->Ticket{lifecycle::State::new().ready().unwrap()}
#[path="spotify_collection_cache.rs"] mod collection_cache;
use collection_cache::CollectionFreshness;
use crate::spotify::paging::{self,Paging,Span};
use std::sync::{Mutex,MutexGuard};
static AUTH:Mutex<lifecycle::State>=Mutex::new(lifecycle::State::new());
use crate::spotify_rate::{Permit,RateHold};
static RATE:Mutex<RateHold<Ticket>>=Mutex::new(RateHold::new());
pub(crate) const RATE_LIMITED:&str="Spotify: 429";
fn rate()->MutexGuard<'static,RateHold<Ticket>>{RATE.lock().unwrap_or_else(|e|e.into_inner())}
pub(crate) fn rate_remaining(ticket:Ticket)->Option<i64>{rate().remaining(ticket,Instant::now())}
pub(crate) fn rate_proof_current(ticket:Ticket,observed:Option<Instant>,now:Instant)->bool{
    rate().observation_current(ticket,observed,now)
}
fn rate_permit(ticket:Ticket)->std::result::Result<Permit<Ticket>,RateFailure>{
    if connection()!=Some(ticket){return Err(RateFailure::Changed);}
    rate().permit(ticket,Instant::now()).map_err(RateFailure::Limited)
}
fn rate_response_current(ticket:Ticket,permit:Permit<Ticket>)->bool {
    rate().current(ticket,permit,Instant::now())
}
fn server_limit(ticket:Ticket,meta:&smooth_core::release::HttpMeta)->Option<i64>{
    if meta.code!=429{return None;}
    let seconds=crate::spotify_volume::retry_delay(meta.retry_after_seconds(util::now()));
    // A real late 429 can retire other same-account work even after the
    // originating panel closed; another account must never inherit it.
    with_current_connection(ticket,||{rate().record(ticket,ticket,Instant::now(),seconds);});
    Some(seconds)
}
enum RateFailure {Changed,Limited(i64)}
impl RateFailure {
    fn message(self)->String{
        match self {Self::Changed=>changed(),Self::Limited(_)=>RATE_LIMITED.into()}
    }
    fn volume(self)->VolumeError{
        match self {Self::Changed=>changed().into(),Self::Limited(seconds)=>VolumeError::RateLimited{seconds,accepted:false}}
    }
}
const SESSION: &str = "spotify-session.dat";
const REVOKED:&str="spotify-auth.revoked";
const MAX_SESSION:u64=256*1024;
fn authority()->MutexGuard<'static,lifecycle::State>{AUTH.lock().unwrap_or_else(|e|e.into_inner())}
fn changed()->String{tr("Spotify connection changed. Try again.").into()}
fn ensure(ticket:Ticket)->Result<()>{
    if authority().permits(ticket){Ok(())}else{Err(changed())}
}
fn marker_absent()->bool{lifecycle::marker_absent(file(REVOKED).try_exists().ok())}
pub fn connection()->Option<Ticket>{
    let a=authority();a.ready_saved(marker_absent(),file(SESSION).is_file())
}
/// Record process-local evidence only for the presently authorized account.
pub fn with_current_connection(ticket:Ticket,record:impl FnOnce()){
    let a=authority();
    if a.ready_saved(marker_absent(),file(SESSION).is_file())==Some(ticket){record();}
}

pub fn saved_or_pending()->bool{
    let a=authority();
    // If storage inspection itself failed, keep Disconnect available for retry.
    a.pending()||!matches!(file(SESSION).try_exists(),Ok(false))||!matches!(file(SESSION).with_extension("tmp").try_exists(),Ok(false))
}
pub fn login_current(ticket:Ticket)->bool{authority().same_generation(ticket)}
pub fn login_pending()->bool{authority().pending()}
pub fn standalone_login()->Result<()>{
    lifecycle::standalone(crate::guard::alone,||login(begin_login(None)?),||tr("Smooth is already running. Connect Spotify from its settings.").into())
}
/// Begin on the UI thread, before the browser/worker can outlive the old auth.
pub fn begin_login(new_client:Option<&str>)->Result<Ticket>{
    let mut a=authority();
    if let Some(id)=new_client{
        if id.len()!=32||!id.bytes().all(|b|b.is_ascii_hexdigit()){return Err(tr("Enter a 32-character Spotify client ID").into());}
        smooth_core::store::write_atomic(&file("spotify-client.txt"),id.as_bytes()).map_err(|_|tr("Cannot save Spotify client ID"))?;
    }else{client()?;}
    *preload()=Preload::default();
    rate().clear();
    a.begin_login().ok_or_else(changed)
}
pub fn disconnect()->Result<()>{
    let mut a=authority();a.revoke();
    *preload()=Preload::default();
    rate().clear();
    // Serialize against all local session commits. An old HTTP result cannot
    // recreate either the saved session or its app-owned staging file.
    // A separate nonsecret tombstone has a different temp filename from the
    // encrypted session. If the data file cannot be deleted, a successful
    // tombstone blocks it after restart; a fresh explicit login clears it.
    let _=smooth_core::store::write_atomic(&file(REVOKED),b"revoked");
    let mut failed=false;
    for path in [file(SESSION),file(SESSION).with_extension("tmp")]{
        if let Err(e)=std::fs::remove_file(path){if e.kind()!=std::io::ErrorKind::NotFound{failed=true;}}
    }
    match lifecycle::removal(!failed,file(REVOKED).try_exists().ok()){
        lifecycle::Removal::Complete=>Ok(()),
        lifecycle::Removal::RetainedBlocked=>Err(tr("Spotify access stopped, but saved session files could not all be removed. Retry Disconnect.").into()),
        lifecycle::Removal::CurrentRunOnly=>Err(tr("Spotify access stopped for this run only. Saved session files could not all be removed and may reconnect after restart. Retry Disconnect.").into()),
    }
}
fn read_session()->Result<Vec<u8>>{
    let mut raw=Vec::new();
    std::fs::File::open(file(SESSION)).map_err(|_|tr("Sign in to Spotify"))?.take(MAX_SESSION+1).read_to_end(&mut raw).map_err(|_|tr("Reconnect Spotify"))?;
    if raw.is_empty()||raw.len()as u64>MAX_SESSION{return Err(tr("Reconnect Spotify").into());}
    Ok(raw)
}
pub const REDIRECT: &str = "http://127.0.0.1:43827/callback";
type Result<T> = std::result::Result<T, String>;
fn random() -> Result<String> {
    let mut bytes = [0; 32];
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().map_err(|_| tr("Random source unavailable"))?;
    Ok(B64.encode(bytes))
}
fn seal(mut bytes: Vec<u8>, encrypt: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_mut_ptr() };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if encrypt {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
        .map_err(|_| tr("Reconnect Spotify"))?;
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(data)
    }
}
fn client() -> Result<String> {
    let id = std::fs::read_to_string(file("spotify-client.txt")).unwrap_or_default().trim().to_owned();
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(tr("Set your Spotify client ID").into());
    }
    Ok(id)
}
fn exchange(ticket:Ticket,id:&str,params:&str,previous:&str,expected:Option<&[u8]>)->Result<Value>{
    ensure(ticket)?;
    // A refresh cannot act as a login, or vice versa.
    if ticket.is_login()==expected.is_some(){return Err(changed());}
    let permit=if ticket.is_login(){None}else{Some(rate_permit(ticket).map_err(RateFailure::message)?)};
    let response=web::response_with_body("https://accounts.spotify.com/api/token",65536,"POST",
        "Content-Type: application/x-www-form-urlencoded\r\n",&format!("client_id={id}&{params}"))
        .map_err(|_|tr("Reconnect Spotify"))?;
    if server_limit(ticket,&response.meta).is_some(){return Err(RATE_LIMITED.into());}
    if permit.is_some_and(|p|!rate_response_current(ticket,p)){return Err(RATE_LIMITED.into());}
    if !(200..300).contains(&response.meta.code){return Err(tr("Reconnect Spotify").into());}
    if !response.complete{return Err(tr("Bad token response").into());}
    let mut t: Value = serde_json::from_slice(&response.body).map_err(|_| tr("Bad token response"))?;
    if t["refresh_token"].is_null() {
        t["refresh_token"] = json!(previous);
    }
    if t["refresh_token"] == "" || !t["access_token"].is_string() {
        return Err(tr("Reconnect Spotify").into());
    }
    t["expires"] = json!(util::now() + t["expires_in"].as_i64().unwrap_or(3600) - 90);
    t["client"] = json!(id);
    ensure(ticket)?;
    let encrypted=seal(t.to_string().into_bytes(),true)?;
    // Only short local checks/write under the auth lock, never the token HTTP
    // request or DPAPI work. Refresh additionally requires the exact encrypted
    // session snapshot it read, not a changed/deleted file.
    let mut a=authority();
    a.commit(ticket,||{
        if client()?!=id{return Err(changed());}
        if let Some(raw)=expected{
            if !marker_absent()||!lifecycle::same_saved(raw,Some(read_session()?.as_slice())){return Err(changed());}
        }
        smooth_core::store::write_atomic(&file(SESSION),&encrypted).map_err(|_|tr("Cannot save Spotify session"))?;
        if ticket.is_login()&&!marker_absent(){
            // A prior disconnect remains in force unless the newly committed
            // encrypted blob reads back exactly and the marker is gone.
            let marker_error=||tr("Cannot clear Spotify disconnect marker. Retry sign in.").to_owned();
            if read_session().map_or(true,|raw|raw!=encrypted){return Err(marker_error());}
            if let Err(e)=std::fs::remove_file(file(REVOKED)){
                if e.kind()!=std::io::ErrorKind::NotFound{return Err(marker_error());}
            }
            if !marker_absent(){return Err(marker_error());}
        }
        Ok(())
    }).ok_or_else(changed)??;
    Ok(t)
}
fn callback(line: &str, state: &str) -> Option<String> {
    let query = line.strip_prefix("GET /callback?")?.split_once(" HTTP/")?.0;
    let get = |name: &str| query.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v);
    if get("state")? != state {
        return None;
    }
    Some(get("code").unwrap_or_default().to_string())
}
pub fn login(ticket:Ticket)->Result<()>{
    let result=login_inner(ticket);
    if result.is_err(){authority().fail_login(ticket);}
    result
}
fn login_inner(ticket:Ticket)->Result<()>{
    let id={
        let a=authority();if !a.pending()||!a.permits(ticket){return Err(changed());}client()?
    };
    let state = random()?;
    let verifier = random()?;
    let mut digest = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, verifier.as_bytes(), &mut digest) }.ok().map_err(|_| tr("Cannot start login"))?;
    let scope = encode("user-library-read user-library-modify playlist-read-private playlist-read-collaborative user-read-playback-state user-modify-playback-state user-read-recently-played");
    let redirect = encode(REDIRECT);
    // A superseded login may still be leaving its listener. Allow its
    // bounded callback read to finish; do not touch an unrelated port owner.
    let bind_until=Instant::now()+Duration::from_secs(3);
    let listener=loop{
        ensure(ticket)?;
        match TcpListener::bind("127.0.0.1:43827"){
            Ok(listener)=>break listener,
            Err(e) if e.kind()==std::io::ErrorKind::AddrInUse&&Instant::now()<bind_until=>std::thread::sleep(Duration::from_millis(80)),
            Err(_)=>return Err(tr("Spotify port in use").into()),
        }
    };
    listener.set_nonblocking(true).map_err(|_| tr("Cannot start login"))?;
    ensure(ticket)?;
    util::open(&format!(
        "https://accounts.spotify.com/authorize?response_type=code&client_id={id}&redirect_uri={redirect}&scope={scope}&state={state}&code_challenge_method=S256&code_challenge={}",
        B64.encode(digest)
    ));
    let until = Instant::now() + Duration::from_secs(300);
    while Instant::now() < until {
        ensure(ticket)?;
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(80));
            continue;
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut line = String::new();
        let mut reader = BufReader::new((&stream).take(16384));
        if reader.read_line(&mut line).is_err() {
            continue;
        }
        let Some(code) = callback(&line, &state) else { continue };
        let result = if code.is_empty() {
            Err(tr("Access denied").into())
        } else {
            exchange(ticket,&id,&format!("grant_type=authorization_code&code={code}&code_verifier={verifier}&redirect_uri={redirect}"),"",None).map(|_|())
        };
        let result=if login_current(ticket){result}else{Err(changed())};
        let message = if result.is_ok() { tr("Spotify connected. You can return to Smooth-zfr.") } else { tr("Could not connect. Please retry from Smooth-zfr.") };
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{message}");
        return result;
    }
    Err(tr("Login timed out").into())
}
#[test]
fn callback_checks_state() {
    assert_eq!(callback("GET /callback?code=a&state=b HTTP/1.1", "b").as_deref(), Some("a"));
    assert_eq!(callback("GET /callback?code=a&state=b HTTP/1.1", "x"), None);
}
use crate::spotify::{Command, ConnectAction, ConnectPlayer, ConnectRows, Snapshot};
fn token(ticket:Ticket)->Result<String>{
    // Player and volume workers must not exchange the same rotating refresh token twice.
    static REFRESH: Mutex<()> = Mutex::new(());
    let _guard = REFRESH.lock().unwrap_or_else(|e| e.into_inner());
    let (id,raw)={
        let a=authority();if a.ready_saved(marker_absent(),file(SESSION).is_file())!=Some(ticket){return Err(changed());}
        (client()?,read_session()?)
    };
    let mut t:Value=serde_json::from_slice(&seal(raw.clone(),false)?).map_err(|_|tr("Reconnect Spotify"))?;
    if t["client"] != id {
        return Err(tr("Reconnect Spotify").into());
    }
    if t["expires"].as_i64().unwrap_or(0) <= util::now() {
        let rt = t["refresh_token"].as_str().ok_or(tr("Reconnect Spotify"))?;
        t=exchange(ticket,&id,&format!("grant_type=refresh_token&refresh_token={}",encode(rt)),rt,Some(&raw))?;
    }
    ensure(ticket)?;
    Ok(t["access_token"].as_str().ok_or(tr("Reconnect Spotify"))?.into())
}
fn decode_success(method:&str,status:u32,complete:bool,bytes:&[u8])->Result<Value>{
    // An actual successful write needs no response body. A genuine 204 GET
    // has no active player, unlike an empty/truncated 200 observation.
    if method!="GET"{return Ok(Value::Null);}
    if !complete{return Err(tr("Spotify response error").into());}
    if status==204{
        return if bytes.is_empty(){Ok(Value::Null)}else{Err(tr("Spotify response error").into())};
    }
    serde_json::from_slice(bytes).map_err(|_|tr("Spotify response error").into())
}
/// Cancellation cannot undo an already-started HTTP call, but it can stop
/// that result and every next library page from occupying the old view.
fn scoped_read<T>(allowed:&impl Fn()->bool,read:impl FnOnce()->Result<T>)->Result<T>{
    if !allowed(){return Err(changed());}
    let value=read();
    if !allowed(){return Err(changed());}
    value
}
struct Api(String,Ticket);
impl Api {
    fn new(ticket:Ticket)->Result<Self>{
        rate_permit(ticket).map_err(RateFailure::message)?;
        Ok(Self(token(ticket)?,ticket))
    }
    fn send(&self,path:&str,method:&str,body:&str,observed:Option<Instant>)->Result<Value>{
        let permit=rate_permit(self.1).map_err(RateFailure::message)?;
        if method!="GET"&&(observed.is_none()||!rate_proof_current(self.1,observed,Instant::now())){
            return Err(RATE_LIMITED.into());
        }
        let result=web::response_with_body(&format!("https://api.spotify.com/v1/{path}"),
            if method=="GET"{8<<20}else{8192},method,&format!("Authorization: Bearer {}\r\nContent-Type: application/json\r\n",self.0),body);
        let response=result.map_err(|e|format!("Spotify: {}",e.message()))?;
        let limited=server_limit(self.1,&response.meta).is_some();
        if connection()!=Some(self.1){return Err(changed());}
        if limited{return Err(RATE_LIMITED.into());}
        let code=response.meta.code;
        if !(200..300).contains(&code){return Err(format!("Spotify: HTTP {code}"));}
        if method=="GET"&&!rate_response_current(self.1,permit){return Err(RATE_LIMITED.into());}
        // A 2xx write remains accepted if another worker was rate limited
        // while it was in flight. Its following read will acquire a new permit.
        decode_success(method,code,response.complete,&response.body)
    }
    /// Only the exact Spotify volume PUT may attest a denied volume write.
    /// All Spotify Web requests share the same auth-scoped server hold.
    fn volume_exchange(&self,path:&str,method:&str,allowed:&impl Fn()->bool,observed:Option<Instant>)
        ->std::result::Result<Value,VolumeError>{
        if !allowed(){return Err(changed().into());}
        let permit=rate_permit(self.1).map_err(RateFailure::volume)?;
        if method!="GET"&&(observed.is_none()||!rate_proof_current(self.1,observed,Instant::now())){
            return Err(VolumeError::RateLimited{seconds:rate_remaining(self.1).unwrap_or(1),accepted:false});
        }
        let result=web::response_method(&format!("https://api.spotify.com/v1/{path}"),
            if method=="PUT"{8192}else{8<<20},method,
            &format!("Authorization: Bearer {}\r\nContent-Type: application/json\r\n",self.0));
        let response=result.map_err(|e|VolumeError::Other(format!("Spotify: {}",e.message())))?;
        let limited=server_limit(self.1,&response.meta);
        if connection()!=Some(self.1){return Err(changed().into());}
        let code=response.meta.code;
        if crate::spotify_volume::denied_put(method,code){return Err(VolumeError::Denied);}
        if let Some(seconds)=limited{return Err(VolumeError::RateLimited{seconds,accepted:false});}
        if !allowed(){return Err(changed().into());}
        if matches!(code,401|403){return Err(VolumeError::Authority(format!("Spotify: HTTP {code}")));}
        if !(200..300).contains(&code){return Err(format!("Spotify: HTTP {code}").into());}
        if method=="GET"&&!rate_response_current(self.1,permit){
            return Err(VolumeError::RateLimited{seconds:rate_remaining(self.1).unwrap_or(1),accepted:false});
        }
        decode_success(method,code,response.complete,&response.body).map_err(Into::into)
    }
    fn get(&self, path: &str) -> Result<Value> {
        self.send(path,"GET","",None)
    }
    fn get_scoped(&self,path:&str,allowed:&impl Fn()->bool)->Result<Value>{
        scoped_read(allowed,||self.get(path))
    }
    fn player(&self,allowed:&impl Fn()->bool)->Result<(Value,Instant,Instant)>{
        // A successful read retains conservative request-start freshness.
        // Its actual completion is recorded separately for visual elapsed
        // time, and survives slow subsequent collection pagination unchanged.
        let started=Instant::now();
        self.get_scoped("me/player",allowed).map(|p|(p,started,Instant::now()))
    }
    fn collection_page(&self,uri:&str,offset:usize,limit:usize,allowed:&impl Fn()->bool)->Result<TrackPage>{
        let path=collection_path(uri).ok_or(tr("Library changed. Try again."))?;
        let p=self.get_scoped(&format!("{path}?limit={limit}&offset={offset}"),allowed)?;
        decode_track_page(&p,&path,offset,limit)
    }
    fn pages(&self, path: &str, kind: &str,allowed:&impl Fn()->bool) -> Result<Vec<Row>> {
        let mut rows = vec![];
        for offset in (0..10000).step_by(50) {
            let v = self.get_scoped(&format!("{path}?limit=50&offset={offset}"),allowed)?;
            let items = v["items"].as_array().ok_or(tr("Missing Spotify items"))?;
            for item in items {
                let v = item.get("item").or_else(|| item.get("track")).or_else(|| item.get("album").filter(|_| item.get("uri").is_none())).unwrap_or(item);
                if let Some(r) = Row::from(v, kind) {
                    rows.push(r)
                }
            }
            if v["next"].is_null() || items.is_empty() {
                break;
            }
        }
        Ok(rows)
    }
}
#[derive(Default, Clone)]
struct Row {
    label: String,
    artist: String,
    uri: String,
    image: String,
    position:Option<usize>,
}
impl Row {
    fn from(v: &Value, kind: &str) -> Option<Self> {
        let uri = v["uri"].as_str()?.to_owned();
        let label = v["name"].as_str()?.to_owned();
        let artist = v["artists"].as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_else(|| kind.into());
        let image = v["album"]["images"].as_array().or_else(|| v["images"].as_array()).and_then(|images| images.last()).and_then(|x| x["url"].as_str()).unwrap_or_default().to_owned();
        Some(Self { uri, label, artist, image,position:None })
    }
}
// Never follow a returned arbitrary URL. Accept only the documented exact
// selected endpoint and validated numeric next offset, then reconstruct it.
fn collection_path(uri:&str)->Option<String>{
    if uri.is_empty(){return Some("me/tracks".into());}
    let (kind,id)=uri.strip_prefix("spotify:")?.split_once(':')?;
    if id.is_empty()||id.len()>64||!id.bytes().all(|b|b.is_ascii_alphanumeric()){return None;}
    match kind{"playlist"=>Some(format!("playlists/{id}/items")),"album"=>Some(format!("albums/{id}/tracks")),_=>None}
}
struct TrackPage{span:Span,rows:Vec<Row>}
fn decode_track_page(p:&Value,path:&str,expected:usize,limit:usize)->Result<TrackPage>{
    let invalid=||tr("Spotify collection changed. Refresh and retry.").to_owned();
    let number=|k:&str|p[k].as_u64().and_then(|n|usize::try_from(n).ok());
    let items=p["items"].as_array().ok_or_else(invalid)?;
    let next=match p.get("next"){
        Some(Value::Null)=>None,
        Some(Value::String(url))=>{
            let prefix=format!("https://api.spotify.com/v1/{path}?");
            let query=url.strip_prefix(&prefix).ok_or_else(invalid)?;
            if query.len()>1024{return Err(invalid());}
            let mut offsets=query.split('&').filter_map(|s|s.strip_prefix("offset="));
            let n=offsets.next().and_then(|s|s.parse::<usize>().ok()).ok_or_else(invalid)?;
            if offsets.next().is_some(){return Err(invalid());}Some(n)
        }
        _=>return Err(invalid()),
    };
    let span=Span::checked(expected,limit,number("offset").ok_or_else(invalid)?,items.len(),number("total").ok_or_else(invalid)?,next).ok_or_else(invalid)?;
    let rows=items.iter().enumerate().filter_map(|(i,item)|{
        let v=item.get("item").or_else(||item.get("track")).unwrap_or(item);
        let mut row=Row::from(v,tr("Track"))?;row.position=expected.checked_add(i);Some(row)
    }).collect();
    Ok(TrackPage{span,rows})
}
#[derive(Clone)]
struct CachedCollection{uri:String,tracks:Vec<Row>,paging:Paging,freshness:CollectionFreshness}
#[derive(Clone, Default)]
pub struct Library {
    lists: Vec<Row>,
    tracks: Vec<Row>,
    queue: Vec<Row>,
    selected: usize,
    history: bool,
    collection_freshness: CollectionFreshness,
    collection_paging:Option<Paging>,
    collection_cache:Vec<CachedCollection>,
    player: Value,
    player_seen:Option<(Instant,Instant)>,
    liked_read: LikedRead,
    transport_stale: bool,
    reads: ReadAccess,
}
// Only library rows cross the worker boundary. No bearer, device or queue is cached here.
#[derive(Default)]
struct Preload {
    ready: Option<(Ticket,Library)>,
    pending: Option<Ticket>,
    next: i64,
    selected: Option<(Ticket,String)>,
    denied: Option<Ticket>,
}
fn preload() -> MutexGuard<'static,Preload> {
    static CACHE: std::sync::OnceLock<Mutex<Preload>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e|e.into_inner())
}
pub fn maintain_library() {
    let Some(ticket)=connection() else { *preload()=Preload::default(); return };
    if rate_remaining(ticket).is_some(){return;}
    let selected={
        let mut c=preload();
        if c.pending==Some(ticket) || c.denied==Some(ticket) || c.next>util::now() {return;}
        c.pending=Some(ticket);
        c.selected.as_ref().filter(|(owner,_)|*owner==ticket)
            .map(|(_,uri)|uri.clone()).unwrap_or_default()
    };
    util::thread("Spotify collection",move||{
        let allowed=|| connection()==Some(ticket);
        let mut fresh=Library::default();
        let requested=selected;
        let result=Api::new(ticket).and_then(|api|{
            fresh.load_lists(&api,&Command::Read,false,&allowed)?;
            fresh.selected=fresh.lists.iter().position(|row| row.uri==requested).unwrap_or(0);
            fresh.load_collection(&api,&Command::Read,false,&allowed)
        });
        let current=allowed();
        let mut c=preload();
        if c.pending!=Some(ticket){return;}
        c.pending=None;
        if current && result.as_ref().is_err_and(|e| Denial::from_error(e).is_some()) { c.denied=Some(ticket); }
        if !current {return;}
        c.next=util::now()+if result.is_ok(){1800}else{180};
        if result.is_ok(){c.ready=Some((ticket,fresh));}
    });
}
// Use the native album/playlist context whenever possible. Other lists need an explicit continuation.
fn playback(rows:&[Row],index:usize,expected:&str,context:&str)->Result<Value>{
let row=rows.get(index).filter(|r|r.uri==expected).ok_or(tr("List changed. Select the track again."))?;
if !row.uri.starts_with("spotify:track:"){return Err(tr("This item cannot be played from the Web API").into());}
if !context.is_empty(){return Ok(json!({"context_uri":context,"offset":{"uri":row.uri}}));}
let uris:Vec<_>=rows[index..].iter().filter(|r|r.uri.starts_with("spotify:track:")).take(100).map(|r|&r.uri).collect();
Ok(json!({"uris":uris}))
}
fn transport(control: &smooth_platform::media::Cmd, playing: Option<bool>) -> Result<(&'static str, String)> {
    use smooth_platform::media::Cmd;
    match control {
        Cmd::Toggle => Ok(("PUT", if playing.ok_or(tr("Start Spotify playback on a device first."))? { "pause" } else { "play" }.into())),
        Cmd::Prev => Ok(("POST", "previous".into())),
        Cmd::Next => Ok(("POST", "next".into())),
        Cmd::Seek(seconds) if seconds.is_finite() && *seconds >= 0.0 => Ok(("PUT", format!("seek?position_ms={}", (seconds * 1000.0) as u64))),
        _ => Err(tr("Unsupported command").into()),
    }
}
fn bound_transport(control:&smooth_platform::media::Cmd,player:&Value,uri:&str,playing:bool)->Result<(&'static str,String)>{
    // "Toggle" is the displayed intent, not an instruction to invert a
    // later state on another track. A double-click must not undo playback
    // that changed while a queue request was outstanding.
    let live=player["is_playing"].as_bool();
    if uri.is_empty()||player["item"]["uri"].as_str()!=Some(uri)||
        matches!(control,smooth_platform::media::Cmd::Toggle)&&live!=Some(playing){
        return Err(tr("Playback changed. Try again.").into());
    }
    transport(control,live)
}
// Use only the fresh active, unrestricted device that was displayed. Device
// names are labels, not identities, and a Computer can be on another PC.
fn active_id(device:&Value)->Option<&str>{
    if device["is_active"]!=true || device["is_restricted"]!=false
        || device["name"].as_str()?.trim().is_empty(){return None;}
    device["id"].as_str().filter(|s|!s.trim().is_empty())
}
fn is_computer(device:&Value)->bool{
    device["type"].as_str().is_some_and(|kind|kind.eq_ignore_ascii_case("computer"))
}
fn current_artwork(item: &Value) -> Option<String> {
    let uri=item["uri"].as_str()?;
    let id=uri.strip_prefix("spotify:track:").or_else(||uri.strip_prefix("spotify:episode:"))?;
    if id.is_empty() || id.len()>64 || !id.bytes().all(|b|b.is_ascii_alphanumeric()) {return None;}
    // The item contains album images for songs and direct images for episodes.
    // Prefer a small actual asset without reading any library or queue endpoint.
    [item["album"]["images"].as_array(), item["images"].as_array()].into_iter().flatten()
        .flat_map(|images| images.iter().take(6).rev())
        .filter_map(|row| row["url"].as_str())
        .find_map(crate::icons::spotify_art_key)
}
fn connect_player(player:&Value)->Option<ConnectPlayer>{
    let d=&player["device"];
    let item=&player["item"];
    Some(ConnectPlayer{
        id:active_id(d)?.into(),name:d["name"].as_str()?.into(),computer:is_computer(d),
        title:item["name"].as_str().unwrap_or_default().into(),
        artist:item["artists"].as_array().map(|a|a.iter().filter_map(|x|x["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default(),
        uri:item["uri"].as_str().filter(|s|!s.is_empty()).map(str::to_owned),
        artwork:current_artwork(item),
        playing:player["is_playing"].as_bool()?,
        liked:None,
        progress:player["progress_ms"].as_u64().zip(item["duration_ms"].as_u64()).filter(|(pos,len)|*len>0&&pos<=len),
    })
}
#[test]
fn current_artwork_comes_from_the_observed_item_not_library_rows() {
    let image = "https://i.scdn.co/image/currentCover";
    let p = json!({"device":{"name":"Desktop","type":"Computer","is_active":true,"is_restricted":false,"id":"pc"},
        "is_playing":true,"item":{"name":"Current track","uri":"spotify:track:42","album":{"images":[
            {"url":image},{"url":"https://example.test/not-a-provider-image"}]}}});
    let exact = connect_player(&p).unwrap();
    assert_eq!(exact.uri.as_deref(), Some("spotify:track:42"));
    assert_eq!(exact.artwork, crate::icons::spotify_art_key(image));
    assert!(current_artwork(&Value::Null).is_none());
    let mut item=p["item"].clone();
    for uri in ["", "spotify:track:", "spotify:artist:42", "spotify:track:42?query=none"] {
        item["uri"]=json!(uri);
        assert!(current_artwork(&item).is_none(),"{uri}");
    }
}

#[test]
fn connect_computer_category_is_case_insensitive_but_not_local_device_proof(){
    let mut p=json!({"device":{"name":"Another PC","type":"computer","is_active":true,
        "is_restricted":false,"id":"another"},"is_playing":true});
    for kind in ["Computer","computer","COMPUTER"]{
        p["device"]["type"]=json!(kind);
        assert!(known_computer(&p));
        assert!(connect_player(&p).is_some_and(|device|device.computer));
    }
    for kind in ["smartphone","speaker","unknown"]{
        p["device"]["type"]=json!(kind);
        assert!(!known_computer(&p));
        assert!(connect_player(&p).is_some_and(|device|!device.computer));
    }
    // The category never replaces the exact device in a Web command.
    p["device"]["type"]=json!("computer");
    assert!(device_endpoint("play",&p,"this-pc",true).is_err());
}

fn device_endpoint(path:&str,player:&Value,expected:&str,allowed:bool)->Result<String>{
    if !allowed || active_id(&player["device"])!=Some(expected){
        return Err(tr("Playback moved to another device. Try again.").into());
    }
    Ok(format!("{path}{}device_id={}",if path.contains('?'){'&'}else{'?'},encode(expected)))
}
#[test]
fn slow_paged_play_refuses_preparation_time_device_and_rebinds_no_mutation(){
    use std::cell::Cell;
    let device=Cell::new("old");let live=Cell::new(true);let writes=Cell::new(0);
    let (body,proof)=paging::prepare_then_player(&||live.get(),changed,||{
        device.set("new");Ok(json!({"uris":["spotify:track:one"]}))
    },||Ok(json!({"device":{"name":"PC","id":device.get(),"is_active":true,"is_restricted":false}}))).unwrap();
    assert!(body["uris"].is_array());
    if device_endpoint("me/player/play",&proof,"old",live.get()).is_ok(){writes.set(writes.get()+1);}
    assert_eq!(writes.get(),0);assert!(device_endpoint("me/player/play",&proof,"new",false).is_err());
}

#[test]
fn transport_binding_requires_exact_live_device_and_view(){
    let pc=json!({"name":"Studio","type":"Computer","is_active":true,"is_restricted":false,"id":"test"});
    let player=json!({"device":pc,"is_playing":true,"item":{"name":"Web title","uri":"spotify:track:one","artists":[{"name":"Web artist"}]}});
    let proof=connect_player(&player).unwrap();
    assert!(proof.computer&&proof.playing);
    assert_eq!((proof.id.as_str(),proof.title.as_str(),proof.artist.as_str()),("test","Web title","Web artist"));
    assert_eq!(device_endpoint("play",&player,"test",true).unwrap(),"play?device_id=test");
    assert_eq!(device_endpoint("seek?position_ms=1500",&player,"test",true).unwrap(),"seek?position_ms=1500&device_id=test");
    assert!(device_endpoint("play",&player,"Other",true).is_err());
    assert!(device_endpoint("play",&player,"test",false).is_err());
    for (field,value) in [("id",json!("")),("name",json!("")),("is_active",json!(false)),("is_restricted",json!(true)),("is_restricted",Value::Null)]{
        let mut other=player.clone();other["device"][field]=value;
        assert!(connect_player(&other).is_none());
        assert!(device_endpoint("next",&other,"test",true).is_err());
    }
    let mut remote=player.clone();remote["device"]["type"]=json!("Smartphone");
    assert!(!connect_player(&remote).unwrap().computer); // existing Web fallback
}
#[cfg(test)]
fn known_computer(player:&Value)->bool{
    let d=&player["device"];
    d["is_active"]==true&&is_computer(d)
        &&d["id"].as_str().is_some_and(|s|!s.trim().is_empty())
        &&d["name"].as_str().is_some_and(|s|!s.trim().is_empty())
}
fn reported_volume(device: &Value) -> Option<u8> {
    device["volume_percent"].as_u64().filter(|value| *value <= 100).map(|value| value as u8)
}
fn volume_device(device: &Value) -> Option<(&str, u8)> {
    if device["supports_volume"] != true { return None; }
    Some((active_id(device)?, reported_volume(device)?))
}
fn verified_volume(device: &Value, expected_device: &str) -> Result<u8> {
    let (device, actual) = volume_device(device).ok_or(tr("Spotify did not report the current device’s volume."))?;
    if device != expected_device {
        return Err(tr("Spotify playback moved to another device. Refresh and try again.").into());
    }
    Ok(actual)
}
#[derive(Debug,PartialEq,Eq)]
pub enum VolumeError {Denied,RateLimited{seconds:i64,accepted:bool},Authority(String),Other(String)}
/// A received scalar is a real observation, not an echo of the requested
/// value. A superseded gesture never revokes or acknowledges its successor.
pub enum VolumeOutcome {
    Measured {actual:u8,seen:Instant,confirmed:bool,player:Box<Snapshot>},
    Superseded,
}
impl From<String> for VolumeError {
    fn from(error:String)->Self {Self::Other(error)}
}
impl From<&str> for VolumeError {
    fn from(error:&str)->Self {Self::Other(error.to_owned())}
}
impl VolumeError {
    pub fn must_retire(&self)->bool{matches!(self,Self::Denied|Self::RateLimited{..}|Self::Authority(_))}
    pub fn message(self)->String {
        match self {
            Self::Denied=>tr("Spotify Connect refused volume changes (HTTP 403).").into(),
            Self::RateLimited{accepted:false,..}=>tr("Spotify rate limit. Retry later.").into(),
            Self::RateLimited{accepted:true,..}=>tr("Spotify accepted the volume request but readback was rate limited.").into(),
            Self::Authority(error)|Self::Other(error)=>error,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum RunOutcome {
    Fresh,
    QueueDenied(Denial),
    TransportAcceptedStale(String),
}

/// Commit a transport command once. Refresh is read-only and transactional; its failure
/// must not turn a successful playback command into a failed command or retry the write.
fn accepted_then_refresh<T: Clone>(
    state: &mut T,
    write: impl FnOnce(&mut T) -> Result<()>,
    refresh: impl FnOnce(&mut T) -> Result<()>,
) -> Result<RunOutcome> {
    write(state)?;
    let mut copy = state.clone();
    match refresh(&mut copy) {
        Ok(()) => {
            *state = copy;
            Ok(RunOutcome::Fresh)
        }
        Err(error) => Ok(RunOutcome::TransportAcceptedStale(error)),
    }
}

impl Library {
    fn selected_playback(&self,scope:&ConnectRows,index:usize,uri:&str)->Result<Value>{
        let (rows,context)=match scope{
            ConnectRows::Collection(expected) if self.collection_paging.is_none()=>{
                let current=self.lists.get(self.selected).filter(|r|&r.uri==expected).ok_or(tr("Library changed. Try again."))?;
                (&self.tracks,current.uri.as_str())
            }
            ConnectRows::Queue{history} if *history==self.history=>(&self.queue,""),
            _=>return Err(tr("Queue changed. Select the track again.").into()),
        };
        playback(rows,index,uri,context)
    }
    fn prepared_playback(&self,api:&Api,scope:&ConnectRows,index:usize,uri:&str,allowed:&impl Fn()->bool)->Result<Value>{
        let ConnectRows::PagedCollection{uri:context,position,revision}=scope else{return self.selected_playback(scope,index,uri);};
        let unchanged=self.lists.get(self.selected).is_some_and(|r|r.uri==*context)
            &&self.collection_paging.as_ref().is_some_and(|p|p.revision==*revision)
            &&self.tracks.get(index).is_some_and(|r|r.uri==uri&&r.position==Some(*position));
        if !unchanged||!uri.starts_with("spotify:track:"){return Err(tr("List changed. Select the track again.").into());}
        // Reprove the exact raw position immediately on a deliberate play.
        // The provider may have reordered or inserted items while scrolling.
        if !context.is_empty(){
            let page=api.collection_page(context,*position,1,allowed)?;
            if !page.rows.first().is_some_and(|r|r.position==Some(*position)&&r.uri==uri){return Err(tr("List changed. Select the track again.").into());}
            return Ok(json!({"context_uri":context,"offset":{"position":position}}));
        }
        // Liked Songs has no playback context URI. Preserve the existing
        // up-to-100 actual track continuation, independent of displayed pages.
        // Read only on the explicit play; never queue a silently truncated
        // prefix solely because the view hasn't loaded its next display page.
        let mut offset=*position;let mut plan=paging::Continuation::new(offset,uri);
        loop{
            let page=api.collection_page(context,offset,paging::LIMIT,allowed)?;
            match plan.push(page.span,page.rows.iter().filter_map(|r|Some((r.position?,r.uri.as_str())))){
                Some(paging::ContinuationStep::Ready(uris))=>return Ok(json!({"uris":uris})),
                Some(paging::ContinuationStep::More(next))=>offset=next,
                None=>break,
            }
        }
        Err(tr("Spotify continuation unavailable. Refresh and retry.").into())
    }
    pub fn set_volume(&mut self,ticket:Ticket,expected_device:&str,percent:u8,allowed:impl Fn()->bool,superseded:impl Fn()->bool)->std::result::Result<VolumeOutcome,VolumeError> {
        if superseded(){return Ok(VolumeOutcome::Superseded);}
        if let Some(seconds)=rate_remaining(ticket){
            return Err(VolumeError::RateLimited{seconds,accepted:false});
        }
        (|| {
            let api=Api::new(ticket).map_err(|error|if error==RATE_LIMITED{
                VolumeError::RateLimited{seconds:rate_remaining(ticket).unwrap_or(1),accepted:false}
            }else{VolumeError::Other(error)})?;
            let observed=Instant::now();
            let player=api.volume_exchange("me/player","GET",&allowed,None)?;
            let (device, before) = volume_device(&player["device"]).ok_or_else(||
                VolumeError::Authority(tr("Start playback on a Spotify device that supports remote volume.").into()))?;
            if device != expected_device {
                return Err(VolumeError::Authority(tr("Spotify playback moved to another device. Refresh and try again.").into()));
            }
            let Some(percent)=crate::spotify_volume::admitted_absolute(percent,before,allowed(),superseded())else{
                return if superseded(){Ok(VolumeOutcome::Superseded)}else{Err(changed().into())};
            };
            let report=|lib:&Self,player:&Value,seen:Instant,actual:u8,confirmed:bool|VolumeOutcome::Measured{
                actual,seen,confirmed,player:Box::new(lib.player_snapshot(Some((player,seen,Instant::now())),true,false))
            };
            // Even when this preflight reports the requested value, an
            // earlier accepted absolute intent can still be applying. Every
            // new explicit (not superseded) target needs its own single PUT.
            api.volume_exchange(&format!("me/player/volume?volume_percent={percent}&device_id={}", encode(device)),"PUT",&allowed,Some(observed))?;
            // One accepted PUT. Player endpoint ordering is not guaranteed by
            // Spotify, so a first/second stale read is not a failed setter.
            // A newer explicit gesture need not wait for this read-only tail.
            let mut plan=crate::spotify_volume::ReadbackPlan::new(percent,Instant::now());
            let mut actual=None;
            while let Some(delay)=plan.next(Instant::now()){
                let due=Instant::now()+delay;
                loop {
                    if superseded(){return Ok(VolumeOutcome::Superseded);}
                    if !allowed(){return Err(changed().into());}
                    let remaining=due.saturating_duration_since(Instant::now());
                    if remaining.is_zero(){break;}
                    std::thread::sleep(remaining.min(Duration::from_millis(50)));
                }
                let seen=Instant::now();
                let observed=api.volume_exchange("me/player","GET",&allowed,None).map_err(|error|
                    match error{
                        VolumeError::RateLimited{seconds,..}=>VolumeError::RateLimited{seconds,accepted:true},
                        VolumeError::Authority(error)=>VolumeError::Authority(format!("{} {}",tr("Spotify accepted the volume request but readback failed:"),error)),
                        other=>VolumeError::Other(format!("{} {}",tr("Spotify accepted the volume request but readback failed:"),other.message())),
                    })?;
                let observed_volume=verified_volume(&observed["device"],expected_device).map_err(VolumeError::Authority)?;
                if superseded(){return Ok(VolumeOutcome::Superseded);}
                self.player["device"]=observed["device"].clone();
                let confirmed=plan.confirmed(observed_volume);
                actual=Some(report(self,&observed,seen,observed_volume,confirmed));
                if confirmed{break;}
            }
            actual.ok_or_else(|| tr("Spotify accepted the volume request but did not confirm a value.").into())
        })()
    }

    fn run(&mut self,ticket:Ticket,cmd:&Command,manual_refresh:bool,player_proof:&mut Option<(Value,Instant,Instant)>,allowed:impl Fn()->bool,mut early:impl FnMut(Snapshot))->Result<RunOutcome> {
        let api=scoped_read(&allowed,||Api::new(ticket))?;
        // Obtain the player/device before unrelated playlist/queue reads. An
        // error in a library endpoint cannot erase an authoritative remote
        // device result and accidentally enable native fallback.
        let prefetched=if matches!(cmd,Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..)) {
            let proof=api.player(&allowed)?;
            self.liked_read.keep_player(proof.0["item"]["uri"].as_str());
            *player_proof=Some(proof.clone());
            // The very same actual GET can make volume available while
            // unrelated library pages load. No extra network request.
            early(self.player_snapshot(Some((&proof.0,proof.1,proof.2)),true,false));
            Some(proof)
        }else{None};
        if let Command::Device(action,id)=cmd {
            return accepted_then_refresh(
                self,
                |lib| {
                    // Pagination (especially Liked Songs continuation) may
                    // take several GETs. Do that read-only work FIRST, then
                    // acquire the actual final active-device proof. Never
                    // dispatch to the device from before those pages.
                    let (prepared,(player,seen,received))=paging::prepare_then_player(&allowed,changed,||{
                        if let ConnectAction::Select(rows,index,uri)=action{
                            Ok(Some(lib.prepared_playback(&api,rows,*index,uri,&allowed)?.to_string()))
                        }else{Ok(None)}
                    },||api.player(&allowed))?;
                    *player_proof=Some((player.clone(),seen,received));
                    let (verb,path,body,device_write)=match action {
                        ConnectAction::Transport(control,uri,playing)=>{
                            let (verb,path)=bound_transport(control,&player,uri,*playing)?;
                            (verb,format!("me/player/{path}"),String::new(),true)
                        }
                        ConnectAction::Select(..)=>{
                            ("PUT","me/player/play".into(),prepared.ok_or(tr("List changed. Select the track again."))?,true)
                        }
                        ConnectAction::Shuffle(uri,expected)=>{
                            let on=player["shuffle_state"].as_bool().ok_or(tr("This control is unavailable for this track"))?;
                            if uri.is_empty()||player["item"]["uri"].as_str()!=Some(uri.as_str())||on!=*expected{return Err(tr("Playback changed. Try again.").into());}
                            ("PUT",format!("me/player/shuffle?state={}",!on),String::new(),true)
                        }
                        ConnectAction::Repeat(uri,expected)=>{
                            let shown=player["repeat_state"].as_str().and_then(crate::spotify::RepeatMode::from_web);
                            if uri.is_empty()||player["item"]["uri"].as_str()!=Some(uri.as_str())||shown!=Some(*expected){return Err(tr("Playback changed. Try again.").into());}
                            let mode=expected.next_web();
                            ("PUT",format!("me/player/repeat?state={mode}"),String::new(),true)
                        }
                        ConnectAction::Like(uri,liked)=>{
                            if player["item"]["uri"].as_str()!=Some(uri.as_str()) || uri.is_empty(){
                                return Err(tr("List changed. Select the track again.").into());
                            }
                            (if *liked{"DELETE"}else{"PUT"},format!("me/library?uris={}",encode(uri)),String::new(),false)
                        }
                    };
                    // GET and row validation may be slow. Recheck the view,
                    // auth and exact active device immediately before the write.
                    let scoped=device_endpoint(&path,&player,id,allowed())?;
                    // Even an uncertain HTTP outcome cannot restore the old
                    // pre-write proof as though no mutation had been attempted.
                    *player_proof=None;
                    let written=api.send(if device_write{&scoped}else{&path},verb,&body,Some(seen));
                    if matches!(action,ConnectAction::Like(..)){
                        // A read already in flight cannot prove the liked list
                        // after this write, even if its HTTP reply arrives later.
                        // A transport error may also hide an accepted write.
                        lib.collection_freshness.retire_liked(Instant::now());
                        lib.collection_cache.retain(|c|!c.uri.is_empty());
                        if lib.lists.get(lib.selected).is_some_and(|r|r.uri.is_empty()){lib.tracks.clear();lib.collection_paging=None;}
                    }
                    written?;
                    match action{
                        ConnectAction::Select(..)=>lib.history=false,
                        ConnectAction::Like(uri,liked)=>{
                            lib.liked_read.accepted_write(uri,!*liked);
                            if lib.lists.get(lib.selected).is_some_and(|r|r.uri.is_empty()){lib.tracks.clear();}
                        }
                        _=>{}
                    }
                    Ok(())
                },
                |copy| {
                    std::thread::sleep(Duration::from_millis(220));
                    // A transport click must not wait behind dozens of
                    // playlist or collection pages before the current player
                    // reports back. The normal read can refresh the library
                    // separately and yield to the next rendered mutation.
                    let (player,seen,received)=api.player(&allowed)?;
                    copy.liked_read.keep_player(player["item"]["uri"].as_str());
                    copy.player=player;copy.player_seen=Some((seen,received));
                    Ok(())
                },
            );
        }
        if !matches!(cmd,Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..)){
            return Err(tr("Playback moved to another device. Try again.").into());
        }
        // An old explicit navigation can be cancelled midway through a page
        // sequence just like a periodic Read. Do not retain partial rows or
        // a new collection selection from that retired view.
        let mut copy=self.clone();
        copy.load_collection(&api,cmd,manual_refresh,&allowed)?;
        let queue_denial=match copy.load_queue(&api,prefetched,manual_refresh,&allowed,&mut self.liked_read) {
            Ok(())=>None,
            Err(error)=>{
                let Some(denied)=Denial::from_error(&error) else {return Err(error);};
                // Collection rows were already proved independently. Never
                // represent a denied history read with cached queue rows.
                if copy.history!=self.history {copy.queue.clear();}
                Some(denied)
            }
        };
        if !allowed(){return Err(changed());}
        copy.liked_read=self.liked_read.clone();
        *self=copy;
        if let Some(row)=self.lists.get(self.selected) {
            let mut c=preload();
            c.selected=Some((ticket,row.uri.clone()));
        }
        Ok(queue_denial.map_or(RunOutcome::Fresh,RunOutcome::QueueDenied))
    }
    pub fn adopt_preload(&mut self, ticket: Ticket) {
        let cache=preload();
        let Some((owner, fresh)) = &cache.ready else {return};
        if *owner!=ticket {return;}
        self.adopt_collection(fresh,Instant::now());
    }
    fn adopt_collection(&mut self, fresh:&Self, now:Instant) {
        let old=self.lists.get(self.selected).map(|row| row.uri.as_str()).unwrap_or("");
        let Some(index)=fresh.lists.iter().position(|row|row.uri==old) else {return};
        // A preloader has only the first page. It must not replace a
        // currently selected expanded collection with a shorter fresh prefix.
        if self.collection_paging.is_some()&&self.collection_freshness.is_loaded(old){return;}
        if index!=fresh.selected || !self.collection_freshness.adopt(old,&fresh.collection_freshness,now) {return;}
        let mut paging=fresh.collection_paging.clone();
        if let Some(p)=&mut paging{if p.remint().is_none(){return;}}
        self.selected=index;
        self.lists.clone_from(&fresh.lists);
        self.tracks.clone_from(&fresh.tracks);
        self.collection_paging=paging;
    }
    fn refresh_catalogue(&mut self,cmd:&Command,manual_refresh:bool,allowed:&impl Fn()->bool,read:impl FnOnce()->Result<Vec<Row>>)->Result<()> {
        // Refresh means the catalogue as well as its selected first page.
        // Automatic reads and collection navigation keep the warm catalogue.
        if !self.lists.is_empty()&&!(manual_refresh&&matches!(cmd,Command::Read)){return Ok(());}
        let lists=scoped_read(allowed,read)?;
        self.selected=self.lists.get(self.selected).and_then(|old|lists.iter().position(|row|row.uri==old.uri)).unwrap_or_default();
        self.collection_cache.retain(|entry|lists.iter().any(|row|row.uri==entry.uri));
        self.lists=lists;
        self.collection_freshness.clear_selection();
        self.tracks.clear();self.collection_paging=None;
        Ok(())
    }
    fn load_lists(&mut self,api:&Api,cmd:&Command,manual_refresh:bool,allowed:&impl Fn()->bool)->Result<()> {
        self.refresh_catalogue(cmd,manual_refresh,allowed,||{
            let mut lists=vec![Row{label:"Liked Songs".into(),artist:"Library".into(),..Row::default()}];
            lists.extend(api.pages("me/playlists",tr("Playlist"),allowed)?);
            lists.extend(api.pages("me/albums",tr("Album"),allowed)?);
            Ok(lists)
        })
    }
    fn remember_collection(&mut self){
        let Some(row)=self.lists.get(self.selected)else{return;};
        let Some(paging)=self.collection_paging.clone().filter(|_|self.collection_freshness.is_loaded(&row.uri)&&self.tracks.len()<=paging::CACHE_ROWS)else{return;};
        self.collection_cache.retain(|c|c.uri!=row.uri);
        self.collection_cache.push(CachedCollection{uri:row.uri.clone(),tracks:self.tracks.clone(),paging,freshness:self.collection_freshness.clone()});
        if self.collection_cache.len()>paging::CACHE_COLLECTIONS{self.collection_cache.remove(0);}
    }
    fn select_collection(&mut self,index:usize){
        if index==self.selected{return;}
        self.remember_collection();self.selected=index;self.collection_freshness.clear_selection();self.tracks.clear();self.collection_paging=None;
        let Some(uri)=self.lists.get(index).map(|r|r.uri.clone())else{return;};
        if let Some(at)=self.collection_cache.iter().position(|c|c.uri==uri){
            let mut cached=self.collection_cache.remove(at);
            if cached.paging.remint().is_some()&&self.collection_freshness.adopt(&uri,&cached.freshness,Instant::now()){
                self.tracks=cached.tracks;self.collection_paging=Some(cached.paging);
            }
        }
    }
    fn choose_collection(&mut self,cmd:&Command)->Result<()>{
        match cmd {
            Command::Select(0,index,id)=>{
                self.lists.get(*index).filter(|r|r.uri==*id).ok_or(tr("Library changed. Try again."))?;
                self.select_collection(*index);
            }
            Command::Browse(name)=>{let mut choices=self.lists.iter().enumerate().filter(|(_,r)|r.label==*name);
                let (index,_)=choices.next().ok_or(tr("Playlist changed"))?;if choices.next().is_some(){return Err(tr("Playlist changed").into());}self.select_collection(index);}
            Command::Queue => self.history = false,
            Command::History => self.history = true,
            _ => {}
        }
        Ok(())
    }
    fn load_collection(&mut self,api:&Api,cmd:&Command,manual_refresh:bool,allowed:&impl Fn()->bool)->Result<()> {
        self.load_lists(api,cmd,manual_refresh,allowed)?;
        self.choose_collection(cmd)?;
        let list = &self.lists[self.selected];
        let more=if let Command::MoreCollection(r)=cmd{Some(r)}else{None};
        if let Some(r)=more{
            if !self.collection_freshness.is_loaded(&list.uri)||!self.collection_paging.as_ref().is_some_and(|p|p.matches(&list.uri,r)){return Err(tr("Playlist changed").into());}
            let mut page=api.collection_page(&list.uri,r.offset,paging::LIMIT,allowed)?;
            let next=self.collection_paging.as_ref().and_then(|p|p.append(page.span)).ok_or(tr("Spotify collection changed. Refresh and retry."))?;
            for r in &mut page.rows{if r.image.is_empty(){r.image.clone_from(&list.image);}}
            self.tracks.extend(page.rows);self.collection_paging=Some(next);
        }else if !self.collection_freshness.is_loaded(&list.uri) {
            let started=Instant::now();let mut page=api.collection_page(&list.uri,0,paging::LIMIT,allowed)?;
            let paging=Paging::first(page.span).ok_or(tr("Spotify collection changed. Refresh and retry."))?;
            for r in &mut page.rows{if r.image.is_empty(){r.image.clone_from(&list.image);}}
            self.tracks=page.rows;self.collection_paging=Some(paging);
            self.collection_freshness.finish(&list.uri,started);
        }
        Ok(())
    }
    /// A collection switch or next page is independent of queue/player
    /// traffic. Retain the old complete display if this exact read fails.
    pub fn navigate(&mut self,ticket:Ticket,cmd:&Command,allowed:impl Fn()->bool)->(Snapshot,bool){
        let mut copy=self.clone();
        let result=if !allowed(){Err(changed())}else{
            let cached=if !copy.lists.is_empty()&&!matches!(cmd,Command::MoreCollection(_)){
                copy.choose_collection(cmd).map(|_|copy.lists.get(copy.selected).is_some_and(|r|copy.collection_freshness.is_loaded(&r.uri)&&copy.collection_paging.is_some()))
            }else{Ok(false)};
            cached.and_then(|hit|if hit{Ok(())}else{scoped_read(&allowed,||Api::new(ticket)).and_then(|api|copy.load_collection(&api,cmd,false,&allowed))})
        };
        if result.is_ok()&&allowed(){*self=copy;if let Some(row)=self.lists.get(self.selected){preload().selected=Some((ticket,row.uri.clone()));}}
        let mut q=Snapshot{web:true,auth:Some(ticket),..Default::default()};self.rows(&mut q,false);
        let terminal=result.as_ref().err().is_some_and(|error|Denial::from_error(error).is_some()||error==tr("Spotify collection changed. Refresh and retry.")||error==tr("Playlist changed"));
        if let Err(error)=result{q.status=error;}
        (q,terminal)
    }
    fn load_queue(&mut self, api: &Api, prefetched: Option<(Value,Instant,Instant)>,manual_refresh:bool, allowed: &impl Fn()->bool, liked:&mut LikedRead) -> Result<()> {
        let (player,seen,received)=match prefetched{Some(proof)=>proof,None=>api.player(allowed)?};
        // History is independent of the queue. Do not incur an extra request or
        // discard history on devices that do not expose a Connect queue.
        let (queue,key)=if self.history{(api.get_scoped("me/player/recently-played?limit=50",allowed)?,"items")}
            else{
                // A device without a Connect queue can still browse and play the library.
                let queue=match api.get_scoped("me/player/queue",allowed) {
                    Ok(value)=>value,
                    Err(error) if !allowed() || error==RATE_LIMITED || error==changed()
                        || Denial::from_error(&error).is_some()=>return Err(error),
                    Err(_)=>Value::Null,
                };
                (queue,"queue")
            };
        // Never splice a later queue item into this device's earlier player proof.
        if !allowed(){return Err(changed());}
        let uri=player["item"]["uri"].as_str();
        liked.keep_player(uri);
        if let Some(uri)=uri.filter(|uri|liked.should_read(uri,manual_refresh)){
            // No mutation and no retry. A late genuine denial may still
            // retire this account's permission even if the UI just moved.
            let result=api.get(&format!("me/library/contains?uris={}",encode(uri)));
            if let Some(denied)=result.as_ref().err().and_then(|e|Denial::from_error(e)){
                with_current_connection(api.1,||liked.refusal(denied));
            }
            if !allowed(){return Err(changed());}
            if let Ok(value)=result {
                if let Some(rows)=value.as_array().filter(|rows|rows.len()==1) {
                    if let Some(actual)=rows[0].as_bool(){liked.measured(uri,actual);}
                }
            }
        }
        self.player = player;self.player_seen=Some((seen,received));

        self.queue = queue[key].as_array().into_iter().flatten().filter_map(|v| Row::from(v.get("track").unwrap_or(v), tr("Track"))).collect();
        if allowed(){Ok(())}else{Err(changed())}
    }
    fn outcome_status(&mut self,cmd:&Command,outcome:Result<RunOutcome>)->String{
        match outcome {
            Ok(RunOutcome::Fresh) => {
                self.transport_stale = false;
                String::new()
            }
            Ok(RunOutcome::QueueDenied(denial)) => {
                self.transport_stale = false;
                tr(match denial {
                    Denial::Unauthorized=>"Spotify queue authorization failed (HTTP 401)",
                    Denial::Forbidden=>"Spotify queue or history access denied (HTTP 403)",
                }).into()
            }
            Ok(RunOutcome::TransportAcceptedStale(error)) => {
                self.transport_stale = true;
                if error==RATE_LIMITED {
                    tr("Playback accepted; refresh later").into()
                } else {
                    tr("Playback accepted; library stale").into()
                }
            }
            Err(error) => {
                if self.transport_stale&&matches!(cmd,Command::Read){
                    tr("Playback accepted; refresh later").into()
                }else if error==RATE_LIMITED{
                    tr("Spotify rate limit. Retry later.").into()
                }else{error}
            }
        }
    }

    fn player_snapshot(&self,observed:Option<(&Value,Instant,Instant)>,_read_only:bool,_failed:bool)->Snapshot{
        let player=observed.map(|(p,_,_)|p);
        let player_observed_at=observed.map(|(_,seen,_)|seen);
        let player_progress_stamp=observed.and_then(|(_,seen,received)|crate::spotify::progress::Stamp::new(seen,received));
        let device=player.map(|p|&p["device"]);
        let mut proof=player.and_then(connect_player);
        if let Some(d)=&mut proof{
            d.liked=d.uri.as_deref().and_then(|uri|self.liked_read.value(uri));
        }
        let liked=proof.as_ref().and_then(|d|d.liked)==Some(true);
        let volume=proof.as_ref().and_then(|_|device.and_then(volume_device)).map(|(device,percent)|(crate::spotify_volume::Source::Web(device.into(),0),percent));
        let volume_observed_at=volume.as_ref().and(player_observed_at);
        // A read-only scalar needs its own exact Spotify device proof too.
        let reported=proof.as_ref().and_then(|_|device.and_then(reported_volume));
        Snapshot{web:true,connect:proof,player_observed_at,player_progress_stamp,volume_observed_at,playing:player.is_some_and(|p|p["is_playing"]==true),
            liked,library_label:tr(if liked{"Remove from Liked Songs"}else{"Save to Liked Songs"}).into(),
            volume,read_only_volume:reported,read_only_volume_at:reported.and(player_observed_at),
            shuffle:player.is_some_and(|p|p["shuffle_state"]==true),
            repeat:player.is_some_and(|p|matches!(p["repeat_state"].as_str(),Some("context"|"track"))),
            repeat_mode:player.and_then(|p|p["repeat_state"].as_str()).and_then(crate::spotify::RepeatMode::from_web),
            ..Default::default()
        }
    }
    /// One actual configured-player GET, without any playlist, collection,
    /// queue, history or native-window accessibility reads. Share the same
    /// provider proof and the one auth-scoped server deadline, not another account.
    pub fn automatic_full_read(&self) -> bool { self.reads.automatic_full() }
    pub fn library_bootstrap_needed(&self)->bool{
        self.lists.get(self.selected).is_none_or(|row|!self.collection_freshness.is_loaded(&row.uri))
    }
    pub fn player_only(&mut self,ticket:Ticket,allowed:impl Fn()->bool)->Snapshot{
        if let Some(denied)=self.reads.player {
            let mut q=self.player_snapshot(None,true,true);
            q.player_issue=Some(PlayerIssue::Denied(denied));
            return q;
        }
        let result=if !allowed(){Err(changed())}
            else{scoped_read(&allowed,||Api::new(ticket)).and_then(|api|api.player(&allowed))};
        if allowed(){
            if let Ok((player,_,_))=&result{self.liked_read.keep_player(player["item"]["uri"].as_str());}
        }
        let mut q=self.player_snapshot(result.as_ref().ok().map(|(p,seen,received)|(p,*seen,*received)),true,result.is_err());
        if allowed() {
            q.player_issue=result.as_ref().err().map(|e|PlayerIssue::failed(e));
            self.reads.observed_player(q.player_issue);
        }
        q.apply_rate_policy(ticket);
        q
    }
    pub fn snapshot(&mut self,ticket:Ticket,cmd:&Command,manual_refresh:bool,allowed:impl Fn()->bool,early:impl FnMut(Snapshot))->Snapshot {
        let mut player_proof=None;
        let outcome=self.run(ticket,cmd,manual_refresh,&mut player_proof,&allowed,early);
        let fresh=matches!(&outcome,Ok(RunOutcome::Fresh));
        let failed=outcome.is_err();
        // A failed/uncertain write cannot reuse the pre-write player proof.
        // A new successful GET, however, can keep genuinely current controls
        // and volume visible despite a forbidden mutation (e.g. 403). Never
        // retry the write here or bridge a rate-limited/revoked view.
        if matches!(cmd,Command::Device(..))&&player_proof.is_none()&&allowed()
            &&outcome.as_ref().is_err_and(|e|e!=RATE_LIMITED)&&rate_remaining(ticket).is_none(){
            player_proof=scoped_read(&allowed,||Api::new(ticket)).and_then(|api|api.player(&allowed)).ok();
        }
        let read_only=matches!(cmd,Command::Read|Command::Queue|Command::History|Command::Browse(_)|Command::Select(0,..));
        let error=outcome.as_ref().err();
        // Keep a player failure separate from the library/queue failure
        // after a valid GET. There is no permanent account assumption
        // based on an empty (204) but valid player response.
        let player_issue=if read_only&&player_proof.is_none() { error.map(|e|PlayerIssue::failed(e)) } else { None };
        let collection_denial=error.filter(|_|read_only&&player_proof.is_some()).and_then(|e|Denial::from_error(e));
        let queue_denial=if let Ok(RunOutcome::QueueDenied(denied))=&outcome {Some(*denied)} else {None};
        if allowed()&&(read_only||fresh) {
            self.reads.observed_player(player_issue);
        }
        if read_only&&allowed() {
            self.reads.observed_collection(collection_denial.or(queue_denial),fresh);
            if fresh || collection_denial.is_some() || queue_denial.is_some() {
                let mut c=preload();
                if collection_denial.is_some() { c.denied=Some(ticket); }
                else if c.denied==Some(ticket) { c.denied=None; }
            }
        }
        let status=self.outcome_status(cmd,outcome);
        let proof=if fresh{self.player_seen.map(|(seen,received)|(&self.player,seen,received))}else{player_proof.as_ref().map(|(p,seen,received)|(p,*seen,*received))};
        let mut q=self.player_snapshot(proof,read_only,failed);
        self.rows(&mut q, true);
        q.player_issue=player_issue.or_else(||(!fresh&&!read_only).then(||self.reads.player.map(PlayerIssue::Denied)).flatten());
        let status=if status.is_empty(){self.liked_read.denied.map_or(status,|denial|tr(match denial{
            Denial::Unauthorized=>"Spotify liked status authorization failed (HTTP 401)",
            Denial::Forbidden=>"Spotify liked status access denied (HTTP 403)",
        }).into())}else{status};
        q.status=collection_denial.map_or(status, |denial| tr(match denial {
            Denial::Unauthorized=>"Spotify library authorization failed (HTTP 401)",
            Denial::Forbidden=>"Spotify library access denied (HTTP 403)",
        }).into());
        q.apply_rate_policy(ticket);
        q
    }
    pub fn cached_library(&self,ticket:Ticket)->Option<Snapshot>{
        if self.lists.is_empty(){return None;}
        let mut q=Snapshot{auth:Some(ticket),web:true,..Default::default()};
        self.rows(&mut q,false);
        Some(q)
    }
    fn rows(&self,q:&mut Snapshot,include_queue:bool) {
        q.heading=self.lists.get(self.selected).map(|l|if self.selected==0&&l.uri.is_empty(){tr("Liked Songs").into()}else{l.label.clone()}).unwrap_or_default();
        q.collection=self.lists.get(self.selected).map(|l|l.uri.clone());
        q.collection_paging=self.collection_paging.clone();
        q.collection_positions=self.tracks.iter().filter_map(|r|r.position).collect();
        if q.collection_positions.len()!=self.tracks.len(){q.collection_paging=None;q.collection_positions.clear();}
        q.ready=!self.lists.is_empty();q.history=include_queue && self.history;
        for (col, (rows, out)) in [(&self.lists, &mut q.library), (&self.tracks, &mut q.tracks), (&self.queue, &mut q.items)].into_iter().enumerate() {
            if col==2 && !include_queue { break; }
            for (i, r) in rows.iter().enumerate() {
                q.ids.insert((col,i),r.uri.clone());
                out.push(if col == 0 && i == 0 && r.uri.is_empty() { (tr("Liked Songs").into(), tr("Library").into()) } else { (r.label.clone(), r.artist.clone()) });
                if !r.image.is_empty() {
                    q.art.insert((col, i), r.image.clone());
                }
            }
        }
    }
}
#[test]
fn lazy_page_keeps_raw_offset_through_unavailable_rows_and_exact_next_endpoint(){
    let track=json!({"uri":"spotify:track:duplicate","name":"Same"});
    let p=json!({"offset":50,"total":53,"next":null,"items":[{"track":track.clone()},null,{"item":track}]});
    let parsed=decode_track_page(&p,"me/tracks",50,50).unwrap();assert_eq!(parsed.span.raw,3);
    assert_eq!(parsed.rows.iter().map(|r|r.position).collect::<Vec<_>>(),[Some(50),Some(52)]);
    let mut next=json!({"offset":0,"total":100,"items":vec![Value::Null;50],"next":"https://api.spotify.com/v1/me/tracks?offset=50&limit=50"});
    let first=decode_track_page(&next,"me/tracks",0,50).unwrap();assert!(first.rows.is_empty());assert_eq!(first.span.next,Some(50));
    for url in ["https://example.test/v1/me/tracks?offset=50","https://api.spotify.com/v1/me/playlists?offset=50","https://api.spotify.com/v1/me/tracks?offset=49","https://api.spotify.com/v1/me/tracks?offset=50&offset=0"]{
        next["next"]=json!(url);assert!(decode_track_page(&next,"me/tracks",0,50).is_err());
    }
    assert!(collection_path("spotify:playlist:A/../../me").is_none());
}
#[test]
fn switching_back_to_a_cached_prefix_remints_without_fetch_and_preload_cannot_shrink_it(){
    let now=Instant::now();let a="spotify:playlist:A";let b="spotify:playlist:B";
    let mut lib=Library{lists:vec![Row{uri:a.into(),..Default::default()},Row{uri:b.into(),..Default::default()}],..Default::default()};
    let first=Paging::first(Span::checked(0,50,0,50,400,Some(50)).unwrap()).unwrap();let extended=first.append(Span::checked(50,50,50,50,400,Some(100)).unwrap()).unwrap();
    let old=extended.receipt(a).unwrap();lib.collection_freshness.finish(a,now);lib.collection_paging=Some(extended);lib.tracks=(0..100).map(|i|Row{position:Some(i),uri:format!("spotify:track:{i}"),..Default::default()}).collect();
    lib.select_collection(1);assert!(lib.tracks.is_empty());lib.select_collection(0);assert_eq!(lib.tracks.len(),100);
    assert_eq!(lib.collection_paging.as_ref().unwrap().next,Some(100));assert!(!lib.collection_paging.as_ref().unwrap().matches(a,&old));
    let mut preload=Library{lists:lib.lists.clone(),collection_paging:Some(first),tracks:lib.tracks[..50].to_vec(),..Default::default()};preload.collection_freshness.finish(a,now+Duration::from_secs(1));
    lib.adopt_collection(&preload,now+Duration::from_secs(2));assert_eq!(lib.tracks.len(),100);
}
#[test]
fn explicit_refresh_reloads_the_catalogue_without_background_refetch_or_losing_exact_selection(){
    let row=|uri:&str,label:&str|Row{uri:uri.into(),label:label.into(),..Default::default()};
    let selected="spotify:playlist:A";
    let removed="spotify:playlist:gone";
    let mut lib=Library{lists:vec![row("","Liked Songs"),row(selected,"Before rename"),row(removed,"Removed")],
        tracks:vec![row("spotify:track:one","Old first page")],selected:1,..Default::default()};
    let paging=Paging::first(Span::checked(0,50,0,1,1,None).unwrap()).unwrap();
    lib.collection_paging=Some(paging.clone());lib.collection_freshness.finish(selected,Instant::now());
    lib.collection_cache.push(CachedCollection{uri:removed.into(),tracks:vec![],paging,freshness:CollectionFreshness::default()});
    lib.refresh_catalogue(&Command::Read,false,&||true,||panic!("a background read must keep the warm catalogue")).unwrap();
    lib.refresh_catalogue(&Command::Queue,true,&||true,||panic!("queue is not an explicit refresh")).unwrap();
    assert_eq!(lib.lists[1].label,"Before rename");
    assert_eq!(lib.tracks.len(),1);
    lib.refresh_catalogue(&Command::Read,true,&||true,||Ok(vec![row("","Liked Songs"),row("spotify:album:new","Added"),row(selected,"Renamed")])).unwrap();
    assert_eq!(lib.selected,2);assert_eq!(&lib.lists[2].uri,selected);assert_eq!(lib.lists[2].label,"Renamed");
    assert!(lib.collection_paging.is_none()&&!lib.collection_freshness.is_loaded(selected)&&lib.tracks.is_empty());
    assert!(lib.collection_cache.is_empty());
    // An empty remote catalogue still displays the synthetic Liked Songs row;
    // a removed selection cannot silently select an unrelated playlist.
    lib.refresh_catalogue(&Command::Read,true,&||true,||Ok(vec![row("","Liked Songs")])).unwrap();
    assert_eq!(lib.selected,0);assert_eq!(lib.lists.len(),1);assert!(lib.lists[0].uri.is_empty());
}

#[test]
fn failed_or_revoked_explicit_catalogue_refresh_keeps_the_old_display(){
    use std::cell::Cell;
    let mut lib=Library{lists:vec![Row{uri:"spotify:playlist:keep".into(),label:"Original".into(),..Default::default()}],
        tracks:vec![Row{label:"Exact track".into(),..Default::default()}],..Default::default()};
    let seen=Instant::now();
    lib.collection_freshness.finish("spotify:playlist:keep",seen);
    assert_eq!(lib.refresh_catalogue(&Command::Read,true,&||true,||Err(RATE_LIMITED.into())).unwrap_err(),RATE_LIMITED);
    let live=Cell::new(true);
    assert!(lib.refresh_catalogue(&Command::Read,true,&||live.get(),||{live.set(false);Ok(vec![Row::default()])}).is_err());
    assert!(lib.refresh_catalogue(&Command::Read,true,&||false,||panic!("revoked view cannot start a catalogue read")).is_err());
    assert_eq!(lib.lists[0].label,"Original");assert_eq!(lib.tracks[0].label,"Exact track");
    assert!(lib.collection_freshness.is_loaded("spotify:playlist:keep"));
}
#[test]
fn cached_rows_are_account_bound_and_exclude_queue_and_device() {
    let mut auth=lifecycle::State::new();
    let ticket=auth.ready().unwrap();
    let row=Row{label:"cached".into(),uri:"spotify:track:1".into(),..Default::default()};
    let lib=Library{lists:vec![Row::default()],tracks:vec![row.clone()],queue:vec![row],..Default::default()};
    let mut cached=lib.cached_library(ticket).unwrap();
    assert!(cached.items.is_empty() && cached.ids.get(&(2,0)).is_none());
    assert!(cached.volume.is_none() && cached.connect.is_none() && cached.provider.is_none());
    let mut other=Snapshot{web:true,auth:auth.begin_login(),..Default::default()};
    other.take_library(&mut cached);
    assert!(other.tracks.is_empty());
    let mut current=Snapshot{web:true,auth:Some(ticket),..Default::default()};
    current.take_library(&mut cached);
    assert_eq!(current.tracks[0].0,"cached");
    assert!(current.ready);
}
#[test]
fn prefetch_cannot_restore_an_old_liked_row_after_an_accepted_write() {
    let now=Instant::now();
    let mut warm=Library{lists:vec![Row::default()],tracks:vec![Row{label:"old liked row".into(),..Default::default()}],..Default::default()};
    warm.collection_freshness.finish("",now);
    let mut foreground=warm.clone();
    foreground.collection_freshness.retire_liked(now+Duration::from_secs(1));
    foreground.tracks.clear();
    foreground.collection_freshness.finish("",now+Duration::from_secs(2));
    foreground.adopt_collection(&warm,now+Duration::from_secs(3));
    assert!(foreground.tracks.is_empty());
    assert!(foreground.collection_freshness.is_loaded(""));
}

#[test]
fn accepted_transport_survives_failed_library_refresh_without_retrying_mutation() {
    let mut state = Library {
        tracks: vec![Row { label: "Previous snapshot".into(), ..Default::default() }],
        player: json!({"is_playing":true}),
        ..Default::default()
    };
    let mut writes = 0;
    let result = accepted_then_refresh(
        &mut state,
        |lib| {
            writes += 1;
            lib.player["is_playing"] = json!(false);
            Ok(())
        },
        |copy| {
            copy.tracks.clear(); // A paged library read may fail after modifying local lists.
            copy.player = json!({"is_playing":true});
            Err(RATE_LIMITED.into())
        },
    );
    assert_eq!(result.as_ref().unwrap(), &RunOutcome::TransportAcceptedStale(RATE_LIMITED.into()));
    assert_eq!(state.outcome_status(&Command::Transport(smooth_platform::media::Cmd::Toggle), result), "Playback accepted; refresh later");
    assert_eq!(state.outcome_status(&Command::Read, Err("Library unavailable".into())), "Playback accepted; refresh later");
    assert_eq!(writes, 1);
    assert_eq!(state.player["is_playing"], false);
    assert_eq!(state.tracks[0].label, "Previous snapshot");
    let mut reads = 0;
    let failed = accepted_then_refresh(&mut state, |_| Err("Transport rejected".into()), |_| { reads += 1; Ok(()) });
    assert_eq!(failed.unwrap_err(), "Transport rejected");
    assert_eq!(reads, 0);
}

#[test]
fn successful_empty_and_non_json_mutations_are_not_json_errors() {
    assert_eq!(decode_success("PUT",204,true,b"").unwrap(), Value::Null);
    assert_eq!(decode_success("POST",202,false,b"Accepted").unwrap(), Value::Null);
    assert_eq!(decode_success("DELETE",204,true,b"").unwrap(), Value::Null);
    assert_eq!(decode_success("GET",204,true,b"").unwrap(), Value::Null);
    assert_eq!(decode_success("GET",200,true,br#"{"is_playing":true}"#).unwrap()["is_playing"], true);
    assert!(decode_success("GET",200,true,b"Not JSON").is_err());
    assert!(decode_success("GET",200,true,b"").is_err());
    assert!(decode_success("GET",200,false,br#"{}"#).is_err());
    assert!(decode_success("GET",204,false,b"").is_err());
    assert!(decode_success("GET",204,true,b"{}").is_err());
}

#[test]
fn provider_transport_uses_current_playback_and_refuses_to_guess() {
    use smooth_platform::media::Cmd;
    assert_eq!(transport(&Cmd::Toggle, Some(true)).unwrap(), ("PUT", "pause".into()));
    assert_eq!(transport(&Cmd::Toggle, Some(false)).unwrap(), ("PUT", "play".into()));
    assert!(transport(&Cmd::Toggle, None).is_err());
    assert_eq!(transport(&Cmd::Next, None).unwrap(), ("POST", "next".into()));
    assert_eq!(transport(&Cmd::Seek(1.5), None).unwrap(), ("PUT", "seek?position_ms=1500".into()));
    assert!(transport(&Cmd::Seek(f64::NAN), None).is_err());
    assert!(transport(&Cmd::Other, None).is_err());
}

#[test]
fn volume_readback_preserves_device_quantization_and_rejects_a_switched_device() {
    let device = json!({"id":"speaker","name":"Speaker","is_active":true,"is_restricted":false,"supports_volume":true,"volume_percent":20});
    assert_eq!(verified_volume(&device, "speaker").unwrap(), 20);
    assert!(verified_volume(&device, "other").is_err());
    let unsupported = json!({"id":"speaker","name":"Speaker","is_active":true,"is_restricted":false,"supports_volume":false,"volume_percent":50});
    assert_eq!(reported_volume(&unsupported), Some(50));
    assert!(verified_volume(&unsupported, "speaker").is_err());
    assert_eq!(reported_volume(&json!({"volume_percent":255})), None);
}
#[test]
fn web_volume_requires_a_supported_unrestricted_device() {
    assert_eq!(volume_device(&json!({"id":"active","name":"Speaker","is_active":true,"is_restricted":false,"supports_volume":true,"volume_percent":0})), Some(("active", 0)));
    assert!(volume_device(&json!({"id":"active","name":"Speaker","is_active":true,"is_restricted":false,"supports_volume":false,"volume_percent":50})).is_none());
    assert!(volume_device(&json!({"id":"active","name":"Speaker","is_active":true,"is_restricted":true,"supports_volume":true,"volume_percent":50})).is_none());
    assert!(volume_device(&json!({"id":null,"supports_volume":true,"volume_percent":50})).is_none());
    assert!(volume_device(&json!({"id":"active","name":"Speaker","is_active":true,"is_restricted":false,"supports_volume":true,"volume_percent":101})).is_none());
}
#[test]
#[ignore = "personal read-only Spotify check"]
fn connected() {
    maintain_library();
    let start=Instant::now();
    while preload().pending.is_some() && start.elapsed()<Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let warm_ticket=connection().unwrap();
    let now=Instant::now();
    let mut warm=Library::default();
    warm.adopt_preload(warm_ticket);
    let rows=warm.cached_library(warm_ticket).unwrap();
    assert!(!rows.tracks.is_empty());
    println!("Preload {:?}, cached rows {:?}",now.duration_since(start),now.elapsed());
    let ticket=connection().expect("a current authorized Spotify session");
    let api=Api::new(ticket).unwrap();
let state=api.get("me/player").unwrap();
let d=&state["device"];
println!("Desktop eligible {}",active_id(d).is_some() && d["type"]=="Computer");
println!("Spotify session present {} restricted {} playing {} active {} shuffle {} repeat {}",!state.is_null(),state["device"]["is_restricted"],state["is_playing"],state["device"]["is_active"],state["shuffle_state"],state["repeat_state"]);
let mut lib = Library::default();
    let q = lib.snapshot(ticket,&Command::Read,true,||true,|_|{});
    println!("Library {} Tracks {} Queue {} Covers {} Status {}", q.library.len(), q.tracks.len(), q.items.len(), q.art.len(), q.status);
    assert!(!q.tracks.is_empty() && !q.art.is_empty());
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().unwrap();
    }
    assert!(crate::icons::load(&q.art[&(1, 0)]).is_some());
    let list = q.library[1].0.clone();
    let q = lib.snapshot(ticket,&Command::Browse(list),false,||true,|_|{});
    println!("Playlist tracks {} status {}", q.tracks.len(), q.status);
    assert!(!q.tracks.is_empty());
}

#[test]
fn playback_keeps_following_tracks_and_native_context(){
 let rows:Vec<_>=["a","b","c"].into_iter().map(|id|Row{uri:format!("spotify:track:{id}"),..Default::default()}).collect();
 assert_eq!(playback(&rows,1,"spotify:track:b","").unwrap(),json!({"uris":["spotify:track:b","spotify:track:c"]}));
 assert_eq!(playback(&rows,1,"spotify:track:b","spotify:album:abc").unwrap(),json!({"context_uri":"spotify:album:abc","offset":{"uri":"spotify:track:b"}}));
 assert!(playback(&rows,1,"spotify:track:c","").is_err());
}

#[test]
fn queued_track_cannot_retarget_a_different_collection_or_history_tab() {
    let tracks=vec![Row{uri:"spotify:track:same".into(),..Default::default()}];
    let mut lib=Library{lists:vec![
        Row{uri:String::new(),..Default::default()},
        Row{uri:"spotify:playlist:A".into(),..Default::default()},
        Row{uri:"spotify:playlist:B".into(),..Default::default()},
    ],selected:1,tracks:tracks.clone(),queue:tracks,..Default::default()};
    let a=ConnectRows::Collection("spotify:playlist:A".into());
    assert_eq!(lib.selected_playback(&a,0,"spotify:track:same").unwrap()["context_uri"],"spotify:playlist:A");
    lib.selected=2;
    assert!(lib.selected_playback(&a,0,"spotify:track:same").is_err());
    lib.selected=0;
    assert!(lib.selected_playback(&ConnectRows::Collection(String::new()),0,"spotify:track:same").is_ok());
    let queue=ConnectRows::Queue{history:false};
    assert!(lib.selected_playback(&queue,0,"spotify:track:same").is_ok());
    lib.history=true;
    assert!(lib.selected_playback(&queue,0,"spotify:track:same").is_err());
}

#[test]
fn retired_library_view_stops_before_next_page_even_when_first_call_finished(){
    use std::cell::Cell;
    let live=Cell::new(true);let calls=Cell::new(0);
    let allowed=||live.get();
    let first=scoped_read(&allowed,||{calls.set(calls.get()+1);live.set(false);Ok(17)});
    assert!(first.is_err());
    let second=scoped_read(&allowed,||{calls.set(calls.get()+1);Ok(18)});
    assert!(second.is_err());assert_eq!(calls.get(),1);
    live.set(true);
    assert_eq!(scoped_read(&allowed,||Ok(19)).unwrap(),19);
}

#[test]
fn displayed_transport_is_reproved_after_the_http_read(){
    use smooth_platform::media::Cmd;
    let a=json!({"item":{"uri":"spotify:track:a"},"is_playing":true});
    assert_eq!(bound_transport(&Cmd::Toggle,&a,"spotify:track:a",true).unwrap(),("PUT","pause".into()));
    assert!(bound_transport(&Cmd::Toggle,&a,"spotify:track:a",false).is_err());
    assert!(bound_transport(&Cmd::Next,&a,"spotify:track:b",true).is_err());
    assert!(bound_transport(&Cmd::Prev,&a,"",true).is_err());
    assert!(bound_transport(&Cmd::Next,&a,"spotify:track:a",false).is_ok());
    let b=json!({"item":{"uri":"spotify:track:a"}});
    assert!(bound_transport(&Cmd::Toggle,&b,"spotify:track:a",true).is_err());
}
