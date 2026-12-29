//! Receipts from Spotify Desktop's own accessibility tree. These identify
//! live rendered controls, not synthetic Spotify URIs or a media-key fallback.
#[derive(Clone,PartialEq,Eq)]
pub struct Row {
    pub context:Vec<i32>,
    pub item:Vec<i32>,
    pub button:Vec<i32>,
    pub title:String,
    pub artist:String,
    pub phase:String,
}
#[derive(Clone,PartialEq,Eq)]
pub struct Footer {
    pub song:Row,
    pub control:Vec<i32>,
    pub phase:String,
}
#[derive(Clone,PartialEq,Eq)]
pub struct Entry {
    pub label:String,
    pub target:Option<Row>,
}
#[derive(Clone,Default,PartialEq,Eq)]
pub struct DesktopActions {
    pub footer:[Option<Footer>;3],
    pub history:bool,
    pub tracks:Vec<Entry>,
    pub queue:Vec<Entry>,
}
impl std::fmt::Debug for DesktopActions {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
        f.debug_struct("DesktopActions").field("footer",&self.footer.iter().filter(|x|x.is_some()).count())
            .field("tracks",&self.tracks.len()).field("queue",&self.queue.len()).finish()
    }
}
impl DesktopActions{
    pub fn footer_matches(&self,slot:usize,title:&str,artist:&str)->bool{
        self.footer.get(slot).and_then(Option::as_ref).is_some_and(|f| f.song.title==title && f.song.artist==artist)
    }
    pub fn pick(&self,label:&str)->Option<&Row>{
        let mut found=self.tracks.iter().filter(|x|x.label==label);
        let entry=found.next()?;
        if found.next().is_some(){return None;}
        entry.target.as_ref()
    }
    pub fn play(&self,index:usize,title:&str)->Option<&Row>{
        let entry=self.queue.get(index).filter(|e|e.label==title)?;
        let stamp=entry.target.as_ref()?;
        // Never allow two different indices to share the same control receipt.
        (self.queue.iter().filter(|row|row.target.as_ref()==Some(stamp)).count()==1).then_some(stamp)
    }
}

/// A known explicit accessible action/phase, not a generic button label
/// which can mean two different repeat or library states.
pub fn footer_phase(slot:usize,label:&str)->bool{
    let label=label.trim().to_lowercase();
    match slot {
        0=>matches!(label.as_str(),"enable shuffle"|"disable shuffle"|
            "включить перемешивание"|"отключить перемешивание"),
        1=>matches!(label.as_str(),"enable repeat"|"enable repeat one"|"disable repeat"|
            "включить повтор"|"включить повтор одного трека"|"отключить повтор"),
        2=>matches!(label.as_str(),"add to liked songs"|"remove from liked songs"|
            "добавить в понравившиеся"|"удалить из понравившихся"),
        _=>false,
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn row(id:i32,artist:&str)->Row{Row{context:vec![1,2],item:vec![id],button:vec![id,6],
        title:"Same title".into(),artist:artist.into(),phase:"Play Same title".into()}}
    #[test]
    fn ambiguous_named_pick_never_uses_another_row_even_when_one_receipt_is_missing(){
        let mut s=DesktopActions::default();
        s.tracks.push(Entry{label:"Same title".into(),target:Some(row(5,"A"))});
        assert!(s.pick("Same title").is_some());
        s.tracks.push(Entry{label:"Same title".into(),target:None});
        assert!(s.pick("Same title").is_none());
        s.tracks[1].target=Some(row(8,"B"));
        assert!(s.pick("Same title").is_none());
    }
    #[test]
    fn queued_position_is_only_valid_with_the_original_live_control_identity(){
        let mut s=DesktopActions::default();
        s.queue=vec![Entry{label:"Same title".into(),target:Some(row(5,"A"))},
            Entry{label:"Same title".into(),target:Some(row(8,"B"))}];
        let first=s.play(0,"Same title").unwrap().clone();
        s.queue.swap(0,1);
        assert!(s.play(0,"Same title")!=Some(&first));
        assert!(s.play(1,"Same title")==Some(&first));
        s.queue[0]=s.queue[1].clone();
        assert!(s.play(1,"Same title").is_none());
    }
    #[test]
    fn current_rendered_song_is_a_required_footer_receipt(){
        let mut s=DesktopActions::default();
        s.footer[0]=Some(Footer{song:row(2,"A"),control:vec![7],phase:"Disable shuffle".into()});
        assert!(s.footer_matches(0,"Same title","A"));
        assert!(!s.footer_matches(0,"Same title","B"));
        assert!(!s.footer_matches(0,"New title","A"));
        assert!(!s.footer_matches(1,"Same title","A"));
    }
    #[test]
    fn generic_footer_buttons_do_not_prove_a_repeat_or_like_intent(){
        assert!(footer_phase(0,"Disable shuffle"));
        assert!(footer_phase(1,"Enable repeat one"));
        assert!(footer_phase(2,"Remove from Liked Songs"));
        for (slot,label) in [(0,"Shuffle"),(1,"Repeat"),(2,"Add to playlist"),(2,"Save to a library")]{
            assert!(!footer_phase(slot,label));
        }
    }
}
