//! A media volume key belongs to its first observed down until its up.
//! No synthetic replay, modifier masking, helper authority, or config.
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
enum Route{#[default] Idle,Native,Captured}
#[derive(Clone,Copy,Debug,Default)]
pub(super) struct Press{physical:Route,injected:Route}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Decision{Pass,Keep,Fire}
impl Press{
    fn route(&mut self,injected:bool)->&mut Route{if injected{&mut self.injected}else{&mut self.physical}}
    /// A positive OS target-down sample before a first hook event means
    /// Windows has already seen that press. Never take only its repeat.
    pub(super) fn observe_native_down(&mut self,injected:bool){
        let route=self.route(injected);if *route==Route::Idle{*route=Route::Native;}
    }
    pub(super) fn event(&mut self,down:bool,injected:bool,eligible:bool,repeat:bool)->Decision{
        let route=self.route(injected);
        if !down{return if std::mem::take(route)==Route::Captured{Decision::Keep}else{Decision::Pass};}
        match *route{
            Route::Native=>Decision::Pass,
            Route::Captured=>if eligible&&repeat{Decision::Fire}else{Decision::Keep},
            Route::Idle if eligible=>{*route=Route::Captured;Decision::Fire},
            Route::Idle=>{*route=Route::Native;Decision::Pass},
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn native_modified_press_remains_native_after_modifiers_or_policy_change(){
        for injected in [false,true]{
            let mut p=Press::default();
            assert_eq!(p.event(true,injected,false,true),Decision::Pass);
            assert_eq!(p.event(true,injected,true,true),Decision::Pass);
            assert_eq!(p.event(false,injected,true,true),Decision::Pass);
            assert_eq!(p.event(true,injected,true,true),Decision::Fire);
            assert_eq!(p.event(false,injected,true,true),Decision::Keep);
        }
    }
    #[test]
    fn captured_press_never_leaks_a_repeat_or_release_after_revocation(){
        for repeat in [false,true]{
            let mut p=Press::default();
            assert_eq!(p.event(true,false,true,repeat),Decision::Fire);
            assert_eq!(p.event(true,false,true,repeat),if repeat{Decision::Fire}else{Decision::Keep});
            assert_eq!(p.event(true,false,false,repeat),Decision::Keep);
            assert_eq!(p.event(false,false,false,repeat),Decision::Keep);
            assert_eq!(p.event(false,false,true,repeat),Decision::Pass);
        }
    }
    #[test]
    fn unobserved_native_press_and_injected_records_cannot_steal_physical_route(){
        let mut p=Press::default();
        p.observe_native_down(false);
        assert_eq!(p.event(true,false,true,true),Decision::Pass);
        assert_eq!(p.event(false,false,true,true),Decision::Pass);
        assert_eq!(p.event(true,false,true,true),Decision::Fire);
        assert_eq!(p.event(false,true,true,true),Decision::Pass);
        p.observe_native_down(true);
        assert_eq!(p.event(true,true,true,true),Decision::Pass);
        assert_eq!(p.event(false,true,true,true),Decision::Pass);
        assert_eq!(p.event(true,false,true,true),Decision::Fire);
        assert_eq!(p.event(false,false,false,true),Decision::Keep);
        assert_eq!(p.event(false,false,true,true),Decision::Pass);
    }
}
