//! A Spotify permission refusal is not a transient network failure, nor proof
//! that another independent endpoint or the exact Windows session is unusable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denial { Unauthorized, Forbidden }

impl Denial {
    // Strings are emitted only from exact HTTP HRESULTs at the API boundary.
    // Foreign text, translated errors or numeric substrings do not grant or
    // revoke playback authority.
    pub fn from_error(error: &str) -> Option<Self> {
        match error {
            "Spotify: HTTP 401" => Some(Self::Unauthorized),
            "Spotify: HTTP 403" => Some(Self::Forbidden),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerIssue { Denied(Denial), Unavailable, RateLimited }
impl PlayerIssue {
    pub fn failed(error:&str)->Self{
        if error=="Spotify: 429" {Self::RateLimited}
        else {Denial::from_error(error).map_or(Self::Unavailable,Self::Denied)}
    }
    pub fn can_reuse_previous(self) -> bool { self == Self::Unavailable }
}

#[derive(Clone, Default)]
pub struct ReadAccess {
    pub player: Option<Denial>,
    pub collection: Option<Denial>,
}

impl ReadAccess {
    pub fn automatic_full(&self) -> bool { self.player.is_none() && self.collection.is_none() }
    pub fn observed_player(&mut self, issue: Option<PlayerIssue>) {
        match issue {
            None => self.player = None,
            Some(PlayerIssue::Denied(denial)) => self.player = Some(denial),
            // A transient error cannot erase a known permission refusal.
            Some(PlayerIssue::Unavailable|PlayerIssue::RateLimited)=>{},
        }
    }
    pub fn observed_collection(&mut self, denial: Option<Denial>, complete: bool) {
        if complete || denial.is_some() { self.collection = denial; }
    }
}

/// Independent permission and exact track evidence for `me/library/contains`.
/// One foreground worker owns this state for one current auth generation.
#[derive(Clone, Debug, Default)]
pub struct LikedRead {
    pub denied: Option<Denial>,
    known: Option<(String,bool,bool)>, // uri, value, accepted explicit write
}
impl LikedRead {
    pub fn value(&self,uri:&str)->Option<bool>{
        self.known.as_ref().filter(|(id,_,_)|id==uri).map(|(_,value,_)|*value)
    }
    pub fn keep_player(&mut self,uri:Option<&str>){
        if self.known.as_ref().is_some_and(|(id,_,_)|Some(id.as_str())!=uri){self.known=None;}
    }
    pub fn should_read(&self,uri:&str,manual_refresh:bool)->bool{
        !uri.is_empty()&&(self.denied.is_none()||manual_refresh)
            &&(manual_refresh||self.value(uri).is_none())
    }
    pub fn refusal(&mut self,denial:Denial){
        self.denied=Some(denial);
        // Keep only an explicit accepted write, never an old generic read
        // offered as authoritative again after the user requested reproof.
        if self.known.as_ref().is_some_and(|(_,_,written)|!*written){self.known=None;}
    }
    pub fn measured(&mut self,uri:&str,value:bool){
        self.denied=None;
        self.known=Some((uri.to_owned(),value,false));
    }
    pub fn accepted_write(&mut self,uri:&str,value:bool){
        // Write acceptance does not prove that the separate read endpoint
        // recovered its authorization, nor authorize another read.
        self.known=Some((uri.to_owned(),value,true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn permission_errors_are_not_transient_or_inferred_from_arbitrary_text() {
        for (error, denial) in [("Spotify: HTTP 401", Denial::Unauthorized), ("Spotify: HTTP 403", Denial::Forbidden)] {
            let got = PlayerIssue::failed(error);
            assert_eq!(got, PlayerIssue::Denied(denial));
            assert!(!got.can_reuse_previous());
        }
        assert_eq!(PlayerIssue::failed("Spotify: 429"),PlayerIssue::RateLimited);
        assert!(!PlayerIssue::RateLimited.can_reuse_previous());
        for error in ["HTTP 429", "Server said 403 in its body", "Spotify: HTTP 4030", "HTTP 403", "timeout"] {
            assert_eq!(PlayerIssue::failed(error), PlayerIssue::Unavailable);
            assert!(PlayerIssue::failed(error).can_reuse_previous());
        }
    }
    #[test]
    fn liked_denial_is_independent_sticky_and_never_treats_unknown_as_false() {
        for denial in [Denial::Unauthorized,Denial::Forbidden]{
            let mut liked=LikedRead::default();
            let collection=ReadAccess::default();
            assert!(liked.should_read("track:A",false));
            liked.refusal(denial);
            assert!(collection.automatic_full());
            for uri in ["track:A","track:B","track:A"]{
                assert!(!liked.should_read(uri,false));
                assert_eq!(liked.value(uri),None);
            }
            assert!(liked.should_read("track:A",true)); // explicit retry only
            liked.accepted_write("track:A",true);
            assert_eq!(liked.value("track:A"),Some(true));
            liked.refusal(denial); // cannot erase a genuine accepted write
            assert_eq!(liked.value("track:A"),Some(true));
            liked.keep_player(Some("track:B"));
            assert_eq!(liked.value("track:A"),None); // retired track proof
            assert!(!liked.should_read("track:B",false));
            liked.measured("track:B",false); // actually completed manual read
            assert_eq!(liked.denied,None);
            assert_eq!(liked.value("track:B"),Some(false));
            assert!(liked.should_read("track:C",false));
            assert!(LikedRead::default().should_read("track:A",false)); // new auth
        }
    }
    #[test]
    fn read_refusal_revokes_old_read_evidence_but_not_accepted_write() {
        let mut liked=LikedRead::default();
        liked.measured("track:A",true);
        liked.refusal(Denial::Forbidden);
        assert_eq!(liked.value("track:A"),None);
        liked.accepted_write("track:B",false);
        assert_eq!(liked.value("track:B"),Some(false));
        assert_eq!(liked.denied,Some(Denial::Forbidden));
    }

    #[test]
    fn library_denial_cannot_poison_a_valid_player_or_be_retried_on_a_timer() {
        let mut access = ReadAccess::default();
        access.observed_collection(Some(Denial::Forbidden), false);
        assert!(access.player.is_none());
        assert!(!access.automatic_full());
        access.observed_player(None); // ordinary lightweight playback refresh
        assert!(!access.automatic_full());
        access.observed_collection(None, false); // manual attempt failed transiently
        assert!(!access.automatic_full());
        access.observed_collection(None, true); // actual successful manual refresh
        assert!(access.automatic_full());
        access.observed_player(Some(PlayerIssue::Denied(Denial::Unauthorized)));
        access.observed_player(Some(PlayerIssue::Unavailable));
        assert_eq!(access.player, Some(Denial::Unauthorized));
        assert_eq!(access.collection, None);
        access.observed_player(None);
        assert!(access.automatic_full());
    }
}
