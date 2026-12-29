//! Explicit CSS conversion of a still-current ordinary #RRGGBB clipboard
//! history item. Never inspect the live clipboard or reinterpret a code.
use crate::stash::{Stash,StashItem,StashKind};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format { Rgb, Hsl }

/// Bind the visible value, original history entry and requested format.
/// A row with the same index, recycled ID or another text cannot inherit it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target { id:u64, at:i64, rgb:u32, format:Format }
impl std::fmt::Debug for Target {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.debug_struct("ClipboardColour").field("id",&self.id).field("format",&self.format).finish_non_exhaustive()
    }
}
impl Target {
    pub fn for_item(item:&StashItem,format:Format)->Option<Self>{
        if item.id==0{return None;}
        let StashKind::Text(text)=&item.kind else{return None;};
        let hex=text.trim().strip_prefix('#')?;
        if hex.len()!=6||!hex.bytes().all(|b|b.is_ascii_hexdigit()){return None;}
        Some(Self{id:item.id,at:item.at,rgb:u32::from_str_radix(hex,16).ok()?,format})
    }
    pub fn id(self)->u64{self.id}
    pub fn css(self)->String {
        match self.format {
            Format::Rgb=>format!("rgb({}, {}, {})",(self.rgb>>16)&255,(self.rgb>>8)&255,self.rgb&255),
            // Match upstream's concise CSS notation: rounded degrees and
            // percentages; a rounded 360-degree hue wraps back to red.
            Format::Hsl=>{
                let (h,s,l)=crate::color::rgb(self.rgb).hsl();
                format!("hsl({}, {}%, {}%)",h.round() as u32%360,(s*100.0).round() as u32,(l*100.0).round() as u32)
            }
        }
    }
    pub fn current(self,stash:&Stash,now:Instant)->bool {
        stash.fresh(self.id,now).and_then(|item|Self::for_item(item,self.format))==Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(id:u64,kind:StashKind)->StashItem{StashItem{id,at:1,pinned:false,kind,picture:None}}
    fn text(s:&str)->StashItem{item(17,StashKind::Text(s.into()))}
    #[test]
    fn css_matches_upstream_rounding_and_is_locale_independent(){
        for (hex,rgb,hsl) in [("#000000","rgb(0, 0, 0)","hsl(0, 0%, 0%)"),
            ("#FFFFFF","rgb(255, 255, 255)","hsl(0, 0%, 100%)"),
            (" #336699 ","rgb(51, 102, 153)","hsl(210, 50%, 40%)"),
            ("#808080","rgb(128, 128, 128)","hsl(0, 0%, 50%)"),
            ("#FF0001","rgb(255, 0, 1)","hsl(0, 100%, 50%)"),
            ("#00FF00","rgb(0, 255, 0)","hsl(120, 100%, 50%)")] {
            let item=text(hex);
            assert_eq!(Target::for_item(&item,Format::Rgb).unwrap().css(),rgb);
            assert_eq!(Target::for_item(&item,Format::Hsl).unwrap().css(),hsl);
        }
    }
    #[test]
    fn only_a_strict_ordinary_hex_text_is_eligible(){
        for bad in ["112233","#123","#12345678","##12345","#+12345","#12g456","#12 456","#１２３４５６","#01234\n5","https://example.test/#abcdef","see #abcdef"]{
            assert!(Target::for_item(&text(bad),Format::Rgb).is_none(),"{bad}");
        }
        for nontext in [StashKind::Code{code:"#112233".into(),from:"fixture".into()},StashKind::Image("#112233".into()),StashKind::Files(vec!["#112233".into()])]{
            assert!(Target::for_item(&item(17,nontext),Format::Rgb).is_none());
        }
        assert!(Target::for_item(&item(0,StashKind::Text("#112233".into())),Format::Rgb).is_none());
    }
    #[test]
    fn target_does_not_follow_reused_values_ids_or_ambiguous_rows(){
        let now=Instant::now();let a=text("#112233");
        let key=Target::for_item(&a,Format::Rgb).unwrap();
        let mut stash=Stash::default();stash.items=vec![a.clone()];
        assert!(key.current(&stash,now));
        assert_ne!(key,Target::for_item(&a,Format::Hsl).unwrap());
        stash.items[0].pinned=true;assert!(key.current(&stash,now));
        stash.items[0].kind=StashKind::Text("#ABCDEF".into());assert!(!key.current(&stash,now));
        stash.items[0]=a.clone();stash.items[0].at=2;assert!(!key.current(&stash,now));
        stash.items[0]=a.clone();stash.items[0].id=18;assert!(!key.current(&stash,now));
        stash.items[0]=a.clone();stash.items.push(a.clone());assert!(!key.current(&stash,now));
        stash.items.clear();assert!(!key.current(&stash,now));
    }
}
