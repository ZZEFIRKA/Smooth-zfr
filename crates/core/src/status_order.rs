//! The presentation order inside the resting Status island, not tray membership.
//! A battery slot belongs to a pin identity, never to a label or a current reading.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Weather, Desktop, DiscordMic, DiscordEars, Discord, Layout, Tray, Power,
    Battery(String), LegacyBattery(String), MoreBatteries, HeadsetFallback,
    Network, Sound, Clock, VirtualDesktop, DiscordVoice, Notes,
}
impl Item {
    const FIXED: &'static [(Self, &'static str)] = &[
        (Self::Weather,"weather"),(Self::Desktop,"desktop"),(Self::DiscordMic,"discord-mic"),
        (Self::DiscordEars,"discord-ears"),(Self::Discord,"discord"),(Self::Layout,"layout"),
        (Self::Tray,"tray"),(Self::Power,"power"),(Self::MoreBatteries,"more-batteries"),
        (Self::HeadsetFallback,"headset-fallback"),(Self::Network,"network"),
        (Self::Sound,"sound"),(Self::Clock,"clock"),(Self::VirtualDesktop,"virtual-desktops"),(Self::DiscordVoice,"discord-voice"),
        (Self::Notes,"notes"),
    ];
    pub fn battery(id: Option<&str>, name: &str) -> Self {
        id.map_or_else(||Self::LegacyBattery(name.to_lowercase()), |id|Self::Battery(id.to_owned()))
    }
    fn decode(value: String) -> Option<Self> {
        if let Some((item,_))=Self::FIXED.iter().find(|(_,key)|*key==value) {return Some(item.clone());}
        let usable=|s:&str|!s.trim().is_empty() && s.len()<=2048 && !s.chars().any(char::is_control);
        if let Some(id)=value.strip_prefix("battery:").filter(|s|usable(s)){return Some(Self::Battery(id.into()));}
        value.strip_prefix("battery-name:").filter(|s|usable(s)).map(|s|Self::LegacyBattery(s.to_lowercase()))
    }
    fn encode(&self) -> String {
        match self {
            Self::Battery(id)=>format!("battery:{id}"),
            Self::LegacyBattery(name)=>format!("battery-name:{name}"),
            ordinary=>Self::FIXED.iter().find(|(i,_)|i==ordinary).map(|(_,key)|(*key).into()).expect("fixed status item"),
        }
    }
    /// Existing generic detachment semantics are separate from reordering.
    /// Individual pins and overflow stay in this island; Settings can still
    /// detach the entire accessory section via the pre-existing control.
    pub fn detach_key(&self) -> Option<&'static str> {
        Some(match self {
            Self::Weather=>"control:weather",Self::Desktop=>"control:desktop",
            Self::DiscordMic|Self::DiscordEars|Self::DiscordVoice=>"control:voice",Self::Discord=>"control:discord",
            Self::Layout=>"control:layout",Self::Tray=>"control:tray",Self::Power=>"control:power",
            Self::HeadsetFallback=>"control:headset",Self::Network=>"control:network",
            Self::Sound=>"control:sound",Self::Clock=>"control:clock",Self::Notes=>"control:notes",_=>return None,
        })
    }
    pub fn defaults(batteries: impl IntoIterator<Item=Self>) -> Vec<Self> {
        std::iter::once(Self::Notes).chain(Self::FIXED[..8].iter().map(|(i,_)|i.clone())).chain(batteries)
            .chain(Self::FIXED[8..].iter().map(|(i,_)|i.clone()).filter(|i|!matches!(i,Self::VirtualDesktop|Self::DiscordVoice|Self::Notes))).collect()
    }
}

/// A button in the Status ordering editor binds the exact neighbor it
/// proposes to cross, rather than a mutable list index.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Direction { Earlier, Later }
#[derive(Clone,PartialEq,Eq)]
pub struct Step { item:Item, neighbor:Item, direction:Direction }
impl std::fmt::Debug for Step {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.debug_struct("StatusStep").field("direction",&self.direction).finish_non_exhaustive()
    }
}
impl Step {
    pub fn new(visible:&[Item],item:&Item,direction:Direction)->Option<Self>{
        if visible.iter().collect::<HashSet<_>>().len()!=visible.len(){return None;}
        let at=visible.iter().position(|key|key==item)?;
        let n=match direction {Direction::Earlier=>at.checked_sub(1)?,Direction::Later=>at+1};
        Some(Self{item:item.clone(),neighbor:visible.get(n)?.clone(),direction})
    }
    pub fn item(&self)->&Item{&self.item}
    pub fn direction(&self)->Direction{self.direction}
    pub fn current(&self,visible:&[Item])->bool{
        Self::new(visible,&self.item,self.direction).as_ref()==Some(self)
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Order(Vec<Item>);
impl Order {
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
    /// Include newly available default slots while preserving all learned
    /// positions, including unpinned, hidden and disconnected items.
    pub fn complete(&self, default: &[Item]) -> Vec<Item> {
        let mut order=self.0.clone();
        let mut next=None;
        // A grouped item has its own learned slot. On first opt-in use the
        // earliest legacy voice position, without deleting either old slot.
        for item in default.iter().rev().filter(|i|!matches!(i,Item::DiscordVoice|Item::Notes)) {
            let index=match order.iter().position(|key|key==item) {
                Some(i)=>i,
                None=>{let i=next.unwrap_or(order.len());order.insert(i,item.clone());i}
            };
            next=Some(index);
        }
        if default.contains(&Item::DiscordVoice)&&!order.contains(&Item::DiscordVoice){
            let at=order.iter().position(|i|matches!(i,Item::DiscordMic|Item::DiscordEars)).unwrap_or(order.len());
            order.insert(at,Item::DiscordVoice);
        }
        // Notes was painted before every item, even in a learned legacy
        // order. Do not infer its initial slot from Weather's saved position.
        if default.contains(&Item::Notes)&&!order.contains(&Item::Notes){
            order.insert(0,Item::Notes);
        }
        order
    }
    pub fn move_before(&mut self, default:&[Item], visible:&[Item], source:&Item, next:Option<&Item>)->bool {
        if visible.len()<2 || visible.iter().collect::<HashSet<_>>().len()!=visible.len()
            || !visible.contains(source) || next.is_some_and(|key|key==source||!visible.contains(key)) {return false;}
        let mut order=self.complete(default);
        if order.iter().filter(|key|visible.contains(key)).ne(visible.iter()) {return false;}
        let old=order.clone();
        let Some(at)=order.iter().position(|key|key==source) else{return false;};
        order.remove(at);
        let insert=match next {
            Some(key)=>order.iter().position(|i|i==key),
            None=>order.iter().rposition(|key|visible.contains(key)).map(|i|i+1),
        };
        let Some(at)=insert else{return false;};
        order.insert(at,source.clone());
        if order.iter().filter(|key|visible.contains(key)).eq(old.iter().filter(|key|visible.contains(key))) {return false;}
        // The implicit leading Notes slot needs no new saved key. Preserve
        // it explicitly only when a user arranges a widget before it.
        if default.contains(&Item::Notes)&&order.first()==Some(&Item::Notes){order.remove(0);}
        self.0=order;
        true
    }
    pub fn apply_step(&mut self,default:&[Item],visible:&[Item],step:&Step)->bool {
        if !step.current(visible){return false;}
        let next=match step.direction {
            Direction::Earlier=>Some(&step.neighbor),
            Direction::Later=>visible.iter().position(|key|key==&step.neighbor).and_then(|i|visible.get(i+1)),
        };
        self.move_before(default,visible,&step.item,next)
    }
    pub fn promote(&mut self, legacy:&Item, exact:&Item) {
        if let Some(at)=self.0.iter().position(|key|key==legacy) {
            if self.0.contains(exact) {self.0.remove(at);} else {self.0[at]=exact.clone();}
        }
    }
}
impl Serialize for Order {
    fn serialize<S:Serializer>(&self,s:S)->Result<S::Ok,S::Error>{
        s.collect_seq(self.0.iter().map(Item::encode))
    }
}
impl<'de> Deserialize<'de> for Order {
    fn deserialize<D:Deserializer<'de>>(d:D)->Result<Self,D::Error>{
        // Bad or forward-version strings do not invalidate the entire Bar.
        let mut seen=HashSet::new();
        Ok(Self(Vec::<String>::deserialize(d)?.into_iter().filter_map(Item::decode).filter(|k|seen.insert(k.clone())).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Item::*;
    fn mouse(id:&str)->Item {Item::battery(Some(id),"Same name")}

    #[test]
    fn discord_voice_opt_in_keeps_old_slots_and_learns_one_group_position(){
        use crate::config::Config;
        let mut c=Config::parse("[bar]\nstatus_order=[\"discord-ears\",\"clock\",\"discord-mic\",\"weather\"]\ndiscord_mic=false\ndiscord_ears=true\nhidden_controls=[\"control:weather\"]\n");
        let before=c.clone();let old=c.bar.default_status_order();
        let original=c.bar.status_order.complete(&old);
        assert!(!original.contains(&DiscordVoice)&&!c.bar.discord_voice_grouped);
        assert!(!toml::to_string(&c).unwrap().contains("discord_voice_grouped"));
        c.bar.discord_voice_grouped=true;let d=c.bar.default_status_order();
        let projected=c.bar.status_order.complete(&d);
        assert_eq!(projected.iter().filter(|i|**i!=DiscordVoice).cloned().collect::<Vec<_>>(),original);
        assert_eq!(projected.iter().position(|i|*i==DiscordVoice).unwrap()+1,projected.iter().position(|i|*i==DiscordEars).unwrap());
        let visible=projected.iter().filter(|i|matches!(i,DiscordVoice|Clock|Weather)).cloned().collect::<Vec<_>>();
        assert!(c.bar.status_order.move_before(&d,&visible,&DiscordVoice,Some(&Weather)));
        let chosen=c.bar.status_order.clone();
        assert_eq!(c.bar.status_order.complete(&d).iter().filter(|i|matches!(i,DiscordVoice|Clock|Weather)).cloned().collect::<Vec<_>>(),[Clock,DiscordVoice,Weather]);
        assert_eq!(c.bar.discord_mic,before.bar.discord_mic);assert_eq!(c.bar.discord_ears,before.bar.discord_ears);
        assert_eq!(c.bar.hidden_controls,before.bar.hidden_controls);assert_eq!(c.bar.tray_groups,before.bar.tray_groups);
        c.save_workspace("Voice layout".into());
        let raw=toml::to_string(&c).unwrap();assert_eq!(Config::parse(&raw),c);assert!(Config::downgrade_profile(raw.into_bytes()));
        assert!(!Config::downgrade_profile(b"[bar]\ndiscord_voice_grouped=1\n".to_vec()));
        assert!(!Config::downgrade_profile(b"[bar]\nstatus_order=[\"discord-voice\",\"discord-voice\"]\n".to_vec()));
        c.bar.discord_voice_grouped=false;
        assert_eq!(c.bar.status_order,chosen);
        assert_eq!(c.bar.status_order.complete(&old).iter().filter(|i|**i!=DiscordVoice).cloned().collect::<Vec<_>>(),original);
    }
    #[test]
    fn notes_has_an_implicit_first_slot_until_an_explicit_move(){
        let a=mouse("one");
        let d=Item::defaults([a.clone()]);
        let mut old=Order(vec![Clock,a.clone(),Weather,Tray]);
        let before=old.0.clone();
        let projected=old.complete(&d);
        assert_eq!(projected.first(),Some(&Notes));
        assert!(projected.iter().filter(|i|before.contains(i)).eq(before.iter()));
        assert_eq!(old.0,before);
        assert!(old.move_before(&d,&[Clock,Weather],&Weather,Some(&Clock)));
        assert!(!old.0.contains(&Notes),"unrelated reorder need not save the implicit slot");
        assert!(old.move_before(&d,&[Notes,Weather,Clock],&Notes,Some(&Clock)));
        let visible=[Weather,Notes,Clock];
        assert!(old.0.contains(&Notes));
        assert!(old.complete(&d).iter().filter(|i|visible.contains(i)).eq(visible.iter()));
        let all=old.complete(&d);
        assert!(old.move_before(&d,&all,&Notes,all.first()));
        assert!(!old.0.contains(&Notes));
        assert_eq!(old.complete(&d).first(),Some(&Notes));
    }
    #[test]
    fn same_name_pins_move_independently_and_inactive_slots_remain() {
        let (a,b)=(mouse("one"),mouse("two"));
        let default=Item::defaults([a.clone(),b.clone()]);
        let visible=[Weather,Tray,a.clone(),b.clone(),Clock];
        let mut order=Order::default();
        assert!(order.move_before(&default,&visible,&b,Some(&Weather)));
        let visible=[b.clone(),Weather,a.clone(),Clock]; // Tray temporarily hidden.
        assert!(order.move_before(&default,&visible,&Clock,Some(&a)));
        let all=[b.clone(),Weather,Tray,Clock,a.clone()];
        assert!(order.complete(&default).iter().filter(|key|all.contains(key)).eq(all.iter()));
        assert!(!order.move_before(&default,&visible,&a,Some(&b))); // stale frame
    }
    #[test]
    fn blank_defaults_and_new_pins_do_not_erase_learned_order() {
        let a=mouse("one");let b=mouse("two");let default=Item::defaults([a.clone()]);
        let mut order=Order::default();
        assert_eq!(order.complete(&default),default);
        assert!(order.move_before(&default,&[Weather,a.clone(),Clock],&a,Some(&Weather)));
        let new=order.complete(&Item::defaults([a.clone(),b.clone()]));
        assert_eq!(new.iter().take(2).cloned().collect::<Vec<_>>(),[Notes,a.clone()]);
        assert!(new.contains(&b));
        let gone=order.complete(&Item::defaults([]));
        assert!(gone.contains(&a)); // re-pin restores the slot without storing the pin.
    }
    #[test]
    fn no_op_or_ambiguous_drop_does_not_save() {
        let d=Item::defaults([]);
        let mut o=Order::default();
        assert!(!o.move_before(&d,&[Weather,Clock],&Weather,Some(&Clock)));
        assert!(!o.move_before(&d,&[Weather,Clock,Clock],&Weather,None));
        assert!(!o.move_before(&d,&[Weather,Clock],&Tray,None));
        assert!(o.is_empty());
    }
    #[test]
    fn bar_and_saved_undo_profiles_keep_promotion_and_other_preferences() {
        use crate::config::{BatteryPin,Config};
        use crate::workspace::Workspace;
        let mut c=Config::default();
        let legacy=BatteryPin{name:"Old name".into(),id:None};
        c.bar.battery_pins.push(legacy.clone());
        let old=Item::battery(None,&legacy.name);
        let exact=Item::battery(Some("container:one"),&legacy.name);
        let d=c.bar.default_status_order();
        assert!(c.bar.status_order.move_before(&d,&[Weather,old.clone(),Clock],&old,Some(&Weather)));
        c.save_workspace("Before".into());
        c.previous_workspace=Some(Workspace::capture(&c));
        assert!(c.promote_battery_pin(&legacy,"container:one".into()));
        let d=c.bar.default_status_order();
        assert_eq!(c.bar.status_order.complete(&d).get(1),Some(&exact));
        let serialized=toml::to_string(&c).unwrap();
        let mut reloaded=Config::parse(&serialized);
        reloaded.bar.status_order=Order::default();
        reloaded.switch_workspace("Before");
        assert_eq!(reloaded.bar.status_order.complete(&d).get(1),Some(&exact));
        assert_eq!(reloaded.bar.battery_pins[0].id.as_deref(),Some("container:one"));
        let mut reloaded=Config::parse(&serialized);
        reloaded.bar.status_order=Order::default();reloaded.undo_workspace();
        assert_eq!(reloaded.bar.status_order.complete(&d).get(1),Some(&exact));
        assert!(!reloaded.promote_battery_pin(&legacy,"container:wrong".into()));
    }
    #[test]
    fn keyboard_steps_bind_the_exact_neighbor_and_no_unrelated_pin_or_anchor(){
        let a=mouse("receiver:A");let b=mouse("receiver:B");
        let mut c=crate::config::Config::default();
        c.bar.battery_pins=[("receiver:A","Same"),("receiver:B","Same")].into_iter().map(|(id,name)|crate::config::BatteryPin{id:Some(id.into()),name:name.into()}).collect();
        let default=c.bar.default_status_order();
        let visible=[Weather,Tray,a.clone(),b.clone(),Clock];
        let edit=Step::new(&visible,&a,Direction::Later).unwrap();
        let before=c.clone();
        assert!(c.bar.status_order.apply_step(&default,&visible,&edit));
        let next=[Weather,Tray,b.clone(),a.clone(),Clock];
        assert!(c.bar.status_order.complete(&default).iter().filter(|k|next.contains(k)).eq(next.iter()));
        assert!(!c.bar.status_order.apply_step(&default,&next,&edit));
        assert!(Step::new(&next,&Weather,Direction::Earlier).is_none());
        let mut unchanged=c.clone();unchanged.bar.status_order=before.bar.status_order.clone();
        assert_eq!(unchanged,before);
        let previous=Step::new(&next,&a,Direction::Earlier).unwrap();
        assert!(c.bar.status_order.apply_step(&default,&next,&previous));
        assert!(c.bar.status_order.complete(&default).iter().filter(|k|visible.contains(k)).eq(visible.iter()));
    }
    #[test]
    fn bad_or_future_stored_keys_are_ignored_individually() {
        use crate::config::{Config,Edge};
        let c=Config::parse("[bar]\nedge='top'\nstatus_order=['clock','future','clock','weather','battery:']\n");
        assert_eq!(c.bar.edge,Edge::Top);
        assert_eq!(c.bar.status_order.0,vec![Clock,Weather]);
    }
}
