//! Optional personal Spotify Web API session. No client secret or shared backend.
use smooth_core::i18n::tr;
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
use std::sync::{Mutex,MutexGuard};
static AUTH:Mutex<lifecycle::State>=Mutex::new(lifecycle::State::new());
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
    a.begin_login().ok_or_else(changed)
}
pub fn disconnect()->Result<()>{
    let mut a=authority();a.revoke();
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
    let data = web::request("https://accounts.spotify.com/api/token", 65536, |_| {}, "POST", "Content-Type: application/x-www-form-urlencoded\r\n", &format!("client_id={id}&{params}"))
        .map_err(|_| tr("Reconnect Spotify"))?;
    let mut t: Value = serde_json::from_slice(&data).map_err(|_| tr("Bad token response"))?;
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
use crate::spotify::{Command, Snapshot};
fn token(ticket:Ticket)->Result<String>{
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
fn decode_success(method: &str, bytes: &[u8]) -> Result<Value> {
    // WinHTTP already checked the status; writes do not promise a JSON response.
    if method != "GET" || bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(bytes).map_err(|_| tr("Spotify response error").into())
}
struct Api(String,Ticket);
impl Api {
    fn new(ticket:Ticket)->Result<Self>{Ok(Self(token(ticket)?,ticket))}
    fn send(&self, path: &str, method: &str, body: &str) -> Result<Value> {
        // Reject an old bearer before starting any follow-on read or mutation.
        // An already-started HTTP request cannot be undone on disconnect.
        if connection()!=Some(self.1){return Err(changed());}
        let bytes = web::request(&format!("https://api.spotify.com/v1/{path}"), 8 << 20, |_| {}, method, &format!("Authorization: Bearer {}\r\nContent-Type: application/json\r\n", self.0), body)
            .map_err(|e| format!("Spotify: {}", e.message()));
        if connection()!=Some(self.1){return Err(changed());}
        decode_success(method,&bytes?)
    }
    fn get(&self, path: &str) -> Result<Value> {
        self.send(path, "GET", "")
    }
    fn pages(&self, path: &str, kind: &str) -> Result<Vec<Row>> {
        let mut rows = vec![];
        for offset in (0..10000).step_by(50) {
            let v = self.get(&format!("{path}?limit=50&offset={offset}"))?;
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
}
impl Row {
    fn from(v: &Value, kind: &str) -> Option<Self> {
        let uri = v["uri"].as_str()?.to_owned();
        let label = v["name"].as_str()?.to_owned();
        let artist = v["artists"].as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_else(|| kind.into());
        let image = v["album"]["images"].as_array().or_else(|| v["images"].as_array()).and_then(|images| images.last()).and_then(|x| x["url"].as_str()).unwrap_or_default().to_owned();
        Some(Self { uri, label, artist, image })
    }
}
#[derive(Clone, Default)]
pub struct Library {
    lists: Vec<Row>,
    tracks: Vec<Row>,
    queue: Vec<Row>,
    selected: usize,
    history: bool,
    refresh: i64,
    player: Value,
    liked: bool,
    backoff: i64,
    transport_stale: bool,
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
// Spotify Connect display names can be changed independently of Windows.
// Bind to the displayed active computer ID and check it again before writing.
fn desktop_id(device:&Value)->Option<&str>{
    if device["is_active"]!=true || device["is_restricted"]!=false || device["type"]!="Computer"
        || device["name"].as_str()?.trim().is_empty() {return None;}
    device["id"].as_str().filter(|s|!s.is_empty())
}
fn same_desktop(device:&Value, expected:&str)->bool{
    desktop_id(device)==Some(expected)
}
#[test]
fn desktop_transport_requires_the_rendered_active_unrestricted_pc(){
    let pc=json!({"name":"Studio","type":"Computer","is_active":true,"is_restricted":false,"id":"test"});
    assert!(same_desktop(&pc,"test"));
    assert!(!same_desktop(&pc,"Other"));
    for (field,value) in [("type",json!("Smartphone")),("id",json!("")),("name",json!("")),("is_active",json!(false)),("is_restricted",json!(true))]{
        let mut other=pc.clone();other[field]=value;
        assert_eq!(desktop_id(&other),None);
    }
}
fn reported_volume(device: &Value) -> Option<u8> {
    device["volume_percent"].as_u64().filter(|value| *value <= 100).map(|value| value as u8)
}
fn volume_device(device: &Value) -> Option<(&str, u8)> {
    if device["supports_volume"] != true || device["is_restricted"] == true {
        return None;
    }
    Some((device["id"].as_str().filter(|s| !s.is_empty())?, reported_volume(device)?))
}
fn verified_volume(device: &Value, expected_device: &str) -> Result<u8> {
    let (device, actual) = volume_device(device).ok_or(tr("Spotify did not report the current device’s volume."))?;
    if device != expected_device {
        return Err(tr("Spotify playback moved to another device. Refresh and try again.").into());
    }
    Ok(actual)
}
#[derive(Debug, PartialEq, Eq)]
enum RunOutcome {
    Fresh,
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
    pub fn set_volume(&mut self,ticket:Ticket,expected_device:&str,percent:u8,allowed:impl Fn()->bool)->Result<u8> {
        if self.backoff > util::now() {
            return Err(tr("Spotify rate limit. Retry later.").into());
        }
        let result: Result<u8> = (|| {
            let api=Api::new(ticket)?;
            let player = api.get("me/player")?;
            let (device, _) = volume_device(&player["device"]).ok_or(tr("Start playback on a Spotify device that supports remote volume."))?;
            if device != expected_device {
                return Err(tr("Spotify playback moved to another device. Refresh and try again.").into());
            }
            if !allowed(){return Err(tr("Playback moved to another device. Try again.").into());}
            let percent = percent.min(100);
            api.send(&format!("me/player/volume?volume_percent={percent}&device_id={}", encode(device)), "PUT", "")?;
            // Never turn the successful HTTP acknowledgement into a fabricated percent.
            // Query the same device. A device may quantize or apply the command asynchronously.
            let mut actual = None;
            for _ in 0..2 {
                std::thread::sleep(Duration::from_millis(240));
                let observed = api.get("me/player").map_err(|error| format!("{} {error}", tr("Spotify accepted the volume request but readback failed:")))?;
                let observed_volume = verified_volume(&observed["device"], expected_device)?;
                self.player["device"] = observed["device"].clone();
                actual = Some(observed_volume);
                if observed_volume == percent {
                    break;
                }
            }
            actual.ok_or(tr("Spotify accepted the volume request but did not confirm a value.").into())
        })();
        if result.as_ref().is_err_and(|error| error.contains("429")) {
            self.backoff = util::now() + 120;
        }
        result
    }

    fn run(&mut self,ticket:Ticket,cmd:&Command,player_proof:&mut Option<Value>)->Result<RunOutcome> {
        let api=Api::new(ticket)?;
        // Obtain the player/device before unrelated playlist/queue reads. An
        // error in a library endpoint cannot erase an authoritative remote
        // device result and accidentally enable native fallback.
        let prefetched=if matches!(cmd,Command::Read|Command::Queue|Command::History) {
            let player=api.get("me/player")?;
            *player_proof=Some(player.clone());
            Some(player)
        }else{None};
        if let Command::Transport(control) | Command::Device(control,_) = cmd {
            return accepted_then_refresh(
                self,
                |lib| {
                    let player=api.get("me/player")?;
                    let current = if *control == smooth_platform::media::Cmd::Toggle { player["is_playing"].as_bool() } else { None };
                    let (verb, mut endpoint) = transport(control, current)?;
                    if let Command::Device(_,id)=cmd {
                        if !same_desktop(&player["device"],id){
                            return Err(tr("Playback moved to another device. Try again.").into());
                        }
                        endpoint.push(if endpoint.contains('?'){'&'}else{'?'});
                        endpoint.push_str("device_id=");
                        endpoint.push_str(&encode(id));
                    }
                    api.send(&format!("me/player/{endpoint}"), verb, "")?;
                    if let Some(playing) = current {
                        lib.player["is_playing"] = json!(!playing);
                    }
                    Ok(())
                },
                |copy| {
                    std::thread::sleep(Duration::from_millis(220));
                    copy.refresh_snapshot(&api, &Command::Read,None)
                },
            );
        }
        if matches!(cmd, Command::Read) {
            // A background retry may fail again midway through reading the library. Keep the
            // last complete snapshot, not a partially cleared/reloaded set of rows.
            let mut copy = self.clone();
            copy.refresh_snapshot(&api, cmd,prefetched)?;
            *self = copy;
        } else {
            self.refresh_snapshot(&api, cmd,prefetched)?;
        }
        Ok(RunOutcome::Fresh)
    }

    fn refresh_snapshot(&mut self, api: &Api, cmd: &Command, prefetched:Option<Value>) -> Result<()> {
        if self.refresh <= util::now() {
            let mut lists = vec![Row { label: "Liked Songs".into(), artist: "Library".into(), ..Row::default() }];
            lists.extend(api.pages("me/playlists", tr("Playlist"))?);
            lists.extend(api.pages("me/albums", tr("Album"))?);
            self.selected = self.lists.get(self.selected).and_then(|old| lists.iter().position(|l| l.uri == old.uri)).unwrap_or_default();
            self.lists = lists;
            self.refresh = util::now() + 300;
            self.tracks.clear();
        }
        match cmd {
Command::Select(col,index,id)=>{
if *col==0{
self.lists.get(*index).filter(|r|r.uri==*id).ok_or(tr("Library changed. Try again."))?;
if self.selected!=*index || self.tracks.is_empty(){self.tracks.clear();}
self.selected=*index;

}else{
let rows=if *col==1{&self.tracks}else{&self.queue};
let context=if *col==1{self.lists[self.selected].uri.as_str()}else{""};
let body=playback(rows,*index,id,context)?;
api.send("me/player/play","PUT",&body.to_string())?;
self.history=false;
}
}
Command::Browse(name)=>{self.selected=self.lists.iter().position(|x|x.label==*name).ok_or(tr("Playlist changed"))?;self.tracks.clear();}
            Command::Queue => self.history = false,
            Command::History => self.history = true,
            Command::Shuffle => {
                api.send(&format!("me/player/shuffle?state={}", self.player["shuffle_state"] != true), "PUT", "")?;
            }
            Command::Repeat => {
                let mode = match self.player["repeat_state"].as_str() {
                    Some("context") => "track",
                    Some("track") => "off",
                    _ => "context",
                };
                api.send(&format!("me/player/repeat?state={mode}"), "PUT", "")?;
            }
            Command::Like => {
                let uri = self.player["item"]["uri"].as_str().ok_or(tr("Play a track first"))?;
                api.send(&format!("me/library?uris={}", encode(uri)), if self.liked { "DELETE" } else { "PUT" }, "")?;
                self.liked = !self.liked;
                if self.selected == 0 {
                    self.tracks.clear();
                }
            }
            _ => {}
        }
if matches!(cmd,Command::Select(1|2,..)|Command::Shuffle|Command::Repeat|Command::Like){
std::thread::sleep(Duration::from_millis(220));
}
        if self.tracks.is_empty() {
            let list = &self.lists[self.selected];
            let id = list.uri.rsplit(':').next().unwrap_or_default();
            let path = if list.uri.starts_with("spotify:playlist:") {
                format!("playlists/{id}/items")
            } else if id.is_empty() {
                "me/tracks".into()
            } else {
                format!("albums/{id}/tracks")
            };
            self.tracks = api.pages(&path, tr("Track"))?;
            for r in &mut self.tracks {
                if r.image.is_empty() {
                    r.image.clone_from(&list.image);
                }
            }
        }
        let mut player=match prefetched{Some(player)=>player,None=>api.get("me/player")?};
let current=api.get("me/player/queue")?;
if player.is_null(){player=json!({});}
if current["currently_playing"]["uri"].is_string(){player["item"]=current["currently_playing"].clone();}
        if self.player["item"]["uri"] != player["item"]["uri"] {
            self.liked = false;
            if let Some(uri) = player["item"]["uri"].as_str() {
                self.liked = api.get(&format!("me/library/contains?uris={}", encode(uri))).is_ok_and(|r| r[0] == true);
            }
        }
        self.player = player;
        let (queue,key)=if self.history{(api.get("me/player/recently-played?limit=50")?,"items")}else{(current,"queue")};
        self.queue = queue[key].as_array().into_iter().flatten().filter_map(|v| Row::from(v.get("track").unwrap_or(v), tr("Track"))).collect();
        Ok(())
    }
    fn outcome_status(&mut self, cmd: &Command, outcome: Result<RunOutcome>, now: i64) -> String {
        match outcome {
            Ok(RunOutcome::Fresh) => {
                self.transport_stale = false;
                String::new()
            }
            Ok(RunOutcome::TransportAcceptedStale(error)) => {
                self.transport_stale = true;
                if error.contains("429") {
                    self.backoff = now + 120;
                    tr("Playback accepted; refresh later").into()
                } else {
                    tr("Playback accepted; library stale").into()
                }
            }
            Err(error) => {
                if error.contains("429") {
                    self.backoff = now + 120;
                }
                if self.transport_stale && matches!(cmd, Command::Read) {
                    tr("Playback accepted; refresh later").into()
                } else {
                    error
                }
            }
        }
    }

    pub fn snapshot(&mut self,ticket:Ticket,cmd:&Command)->Snapshot {
        let mut player_proof=None;
        let outcome=if self.backoff>util::now(){Err(tr("Spotify rate limit. Retry later.").into())}else{self.run(ticket,cmd,&mut player_proof)};
        let fresh=matches!(&outcome,Ok(RunOutcome::Fresh));
        let local_volume_allowed=crate::spotify_volume::read_failed_fallback(matches!(cmd,Command::Read|Command::Queue|Command::History),outcome.is_err(),player_proof.is_some());
        let status=self.outcome_status(cmd,outcome,util::now());
        let device=player_proof.as_ref().or_else(||fresh.then_some(&self.player)).map(|player|&player["device"]);
        let mut q = Snapshot {web:true,desktop_device:device.and_then(desktop_id).map(str::to_owned),
            desktop_name:device.and_then(|d|d["name"].as_str()).unwrap_or_default().into(),playing:self.player["is_playing"]==true,
            heading: self.lists.get(self.selected).map(|l| if self.selected == 0 && l.uri.is_empty() { tr("Liked Songs").into() } else { l.label.clone() }).unwrap_or_default(),
            liked: self.liked,
            ready: true,
            history: self.history,
            status,
            library_label: if self.liked { tr("Remove from Liked Songs") } else { tr("Save to Liked Songs") }.into(),
            local_volume_allowed,
            volume: device.and_then(volume_device).map(|(device,percent)|(crate::spotify_volume::Source::Web(device.into(),0),percent)),
            read_only_volume:device.and_then(reported_volume),
            shuffle: self.player["shuffle_state"] == true,
            repeat: matches!(self.player["repeat_state"].as_str(), Some("context" | "track")),
            ..Default::default()
        };
        for (col, (rows, out)) in [(&self.lists, &mut q.library), (&self.tracks, &mut q.tracks), (&self.queue, &mut q.items)].into_iter().enumerate() {
            for (i, r) in rows.iter().enumerate() {
                q.ids.insert((col,i),r.uri.clone());
                out.push(if col == 0 && i == 0 && r.uri.is_empty() { (tr("Liked Songs").into(), tr("Library").into()) } else { (r.label.clone(), r.artist.clone()) });
                if !r.image.is_empty() {
                    q.art.insert((col, i), r.image.clone());
                }
            }
        }
        q
    }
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
            Err("HTTP 429".into())
        },
    );
    assert_eq!(result.as_ref().unwrap(), &RunOutcome::TransportAcceptedStale("HTTP 429".into()));
    assert_eq!(state.outcome_status(&Command::Transport(smooth_platform::media::Cmd::Toggle), result, 10), "Playback accepted; refresh later");
    assert_eq!(state.backoff, 130);
    assert_eq!(state.outcome_status(&Command::Read, Err("Library unavailable".into()), 131), "Playback accepted; refresh later");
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
    assert_eq!(decode_success("PUT", b"").unwrap(), Value::Null);
    assert_eq!(decode_success("POST", b"Accepted").unwrap(), Value::Null);
    assert_eq!(decode_success("DELETE", b"").unwrap(), Value::Null);
    assert_eq!(decode_success("GET", b"").unwrap(), Value::Null);
    assert_eq!(decode_success("GET", br#"{"is_playing":true}"#).unwrap()["is_playing"], true);
    assert!(decode_success("GET", b"Not JSON").is_err());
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
    let device = json!({"id":"speaker","supports_volume":true,"volume_percent":20});
    assert_eq!(verified_volume(&device, "speaker").unwrap(), 20);
    assert!(verified_volume(&device, "other").is_err());
    let unsupported = json!({"id":"speaker","supports_volume":false,"volume_percent":50});
    assert_eq!(reported_volume(&unsupported), Some(50));
    assert!(verified_volume(&unsupported, "speaker").is_err());
    assert_eq!(reported_volume(&json!({"volume_percent":255})), None);
}
#[test]
fn web_volume_requires_a_supported_unrestricted_device() {
    assert_eq!(volume_device(&json!({"id":"active","supports_volume":true,"volume_percent":0})), Some(("active", 0)));
    assert!(volume_device(&json!({"id":"active","supports_volume":false,"volume_percent":50})).is_none());
    assert!(volume_device(&json!({"id":"active","supports_volume":true,"is_restricted":true,"volume_percent":50})).is_none());
    assert!(volume_device(&json!({"id":null,"supports_volume":true,"volume_percent":50})).is_none());
    assert!(volume_device(&json!({"id":"active","supports_volume":true,"volume_percent":101})).is_none());
}
#[test]
#[ignore = "personal read-only Spotify check"]
fn connected() {
    let ticket=connection().expect("a current authorized Spotify session");
    let api=Api::new(ticket).unwrap();
let state=api.get("me/player").unwrap();
let d=&state["device"];
println!("Desktop eligible {}",desktop_id(d).is_some());
println!("Spotify session present {} restricted {} playing {} active {} shuffle {} repeat {}",!state.is_null(),state["device"]["is_restricted"],state["is_playing"],state["device"]["is_active"],state["shuffle_state"],state["repeat_state"]);
let mut lib = Library::default();
    let q = lib.snapshot(ticket,&Command::Read);
    println!("Library {} Tracks {} Queue {} Covers {} Status {}", q.library.len(), q.tracks.len(), q.items.len(), q.art.len(), q.status);
    assert!(!q.tracks.is_empty() && !q.art.is_empty());
    unsafe {
        windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().unwrap();
    }
    assert!(crate::icons::load(&q.art[&(1, 0)]).is_some());
    let list = q.library[1].0.clone();
    let q = lib.snapshot(ticket,&Command::Browse(list));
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
