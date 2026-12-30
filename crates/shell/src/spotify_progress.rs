//! Presentation-only elapsed time for one already proved current Web player.
//! No commands, provider calls, metadata changes, or durable state.
use std::time::{Duration,Instant};
const TTL:Duration=Duration::from_secs(20);
const MAX_DURATION_MS:u64=7*24*60*60*1000;
/// Request start retains the conservative capability age. Completion is
/// separately recorded when this actual GET finishes, so an old library
/// result cannot reset the presentation clock to its later publication time.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Stamp{pub requested:Instant,pub received:Instant}
impl Stamp{
    pub fn new(requested:Instant,received:Instant)->Option<Self>{(received>=requested).then_some(Self{requested,received})}
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub struct Frame{pub position_ms:u64,pub duration_ms:u64,pub estimated:bool,pub next:Option<Instant>}
/// A normal Spotify song has a local display-only running clock. Episodes,
/// unknown/unsupported URI/rate, paused, pending, expired and rate-held
/// proofs keep the actual measured value. No estimated value authorizes a
/// command (including seeking). The provider may correct the estimate at its
/// next real observation. The optional pill keeps its existing static proof.
pub fn web_frame(position_ms:u64,duration_ms:u64,uri:Option<&str>,playing:bool,live:bool,stamp:Option<Stamp>,now:Instant)->Option<Frame>{
    if duration_ms==0||duration_ms>MAX_DURATION_MS||position_ms>duration_ms{return None;}
    let measured=Frame{position_ms,duration_ms,estimated:false,next:None};
    let standard_song=uri.and_then(|uri|uri.strip_prefix("spotify:track:")).is_some_and(|id|!id.is_empty()&&id.len()<=64&&id.bytes().all(|b|b.is_ascii_alphanumeric()));
    if !playing||!live||!standard_song{return Some(measured);}
    let Some(stamp)=stamp else{return Some(measured);};
    let Some(until)=stamp.requested.checked_add(TTL)else{return Some(measured);};
    if now>=until||stamp.received<stamp.requested||stamp.received>=until{return Some(measured);}
    let Some(age)=now.checked_duration_since(stamp.received)else{return Some(measured);};
    let elapsed=position_ms.saturating_add(age.as_millis().min(u128::from(u64::MAX))as u64).min(duration_ms);
    // Wake at the next actual displayed whole-second boundary or at the
    // conservative proof expiry; do not make a new provider read.
    let next=if elapsed<duration_ms{
        now.checked_add(Duration::from_millis((1000-elapsed%1000).min(duration_ms-elapsed))).map(|at|at.min(until))
    }else{Some(until)};
    Some(Frame{position_ms:elapsed,duration_ms,estimated:true,next})
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn current_normal_song_advances_monotonically_at_real_display_second_boundaries(){
        let t=Instant::now();let read=t+Duration::from_millis(250);let proof=Stamp::new(t,read);
        let frame=|now|web_frame(186250,300000,Some("spotify:track:abc123"),true,true,proof,now).unwrap();
        assert_eq!(frame(read).position_ms,186250);assert_eq!(frame(read).next,Some(read+Duration::from_millis(750)));
        assert_eq!(frame(read+Duration::from_millis(750)).position_ms,187000);
        assert_eq!(frame(read+Duration::from_secs(4)).position_ms,190250);
    }
    #[test]
    fn delayed_publication_does_not_move_anchor_or_extend_original_proof_age(){
        let t=Instant::now();let read=t+Duration::from_secs(1);let proof=Stamp::new(t,read);
        let frame=|at|web_frame(5000,30000,Some("spotify:track:a"),true,true,proof,at).unwrap();
        assert_eq!(frame(t+Duration::from_secs(7)).position_ms,11000);
        assert_eq!(frame(t+Duration::from_secs(19)).position_ms,23000);
        let expired=frame(t+TTL);assert_eq!(expired.position_ms,5000);assert!(!expired.estimated);assert_eq!(expired.next,None);
    }
    #[test]
    fn pause_unknown_rate_episode_pending_or_retired_source_never_projects(){
        let t=Instant::now();let proof=Stamp::new(t,t);let later=t+Duration::from_secs(5);
        for (uri,playing,live,proof) in [(Some("spotify:track:a"),false,true,proof),(Some("spotify:track:a"),true,false,proof),
            (Some("spotify:episode:a"),true,true,proof),(None,true,true,proof),(Some("spotify:track:a"),true,true,None),
            (Some("spotify:track:a?x"),true,true,proof),(Some("spotify:track:a"),true,true,Stamp::new(t,later+Duration::from_secs(1)))]{
            let f=web_frame(2000,30000,uri,playing,live,proof,later).unwrap();assert_eq!(f.position_ms,2000);assert_eq!(f.next,None);assert!(!f.estimated);
        }
        assert!(web_frame(1,0,Some("spotify:track:a"),true,true,proof,t).is_none());
        assert!(web_frame(30001,30000,Some("spotify:track:a"),true,true,proof,t).is_none());
        let end=web_frame(29000,30000,Some("spotify:track:a"),true,true,proof,later).unwrap();assert_eq!(end.position_ms,30000);assert_eq!(end.next,Some(t+TTL));
    }
}
