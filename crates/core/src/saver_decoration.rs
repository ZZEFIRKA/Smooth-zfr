//! Policy for one purely decorative visual consumer. An exact OS saver
//! observation is required; unknown/failure never grants suppression.

/// SYSTEM_POWER_STATUS.SystemStatusFlag is 0 for off and 1 for on. Other
/// values and an unsuccessful existing sample are not evidence.
pub fn observed(flag:Option<u8>)->Option<bool>{
    match flag{Some(0)=>Some(false),Some(1)=>Some(true),_=>None}
}

pub fn pause_wave(opt_in:bool,saver:Option<bool>)->bool{
    opt_in&&saver==Some(true)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_saver_observation_only_and_reversible_policy(){
        for flag in [None,Some(0),Some(1),Some(2),Some(255)]{
            let proof=observed(flag);
            assert!(!pause_wave(false,proof));
            assert_eq!(pause_wave(true,proof),flag==Some(1));
        }
        let states=[observed(Some(1)),observed(Some(0)),None,observed(Some(1))];
        assert_eq!(states.map(|s|pause_wave(true,s)),[true,false,false,true]);
    }
    #[test]
    fn legacy_defaults_and_theme_changes_do_not_reset_the_global_opt_in(){
        use crate::config::{Appearance,Config};
        let cfg=Config::default();
        assert!(!cfg.general.pause_wave_on_saver);
        let encoded=toml::to_string(&cfg).unwrap();
        assert!(!encoded.parse::<toml::Table>().unwrap()["general"].as_table().unwrap().contains_key("pause_wave_on_saver"));
        let mut changed=cfg.clone();changed.general.pause_wave_on_saver=true;
        let encoded=toml::to_string(&changed).unwrap();
        assert_eq!(Config::parse(&encoded),changed);
        assert!(Config::downgrade_profile(encoded.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(encoded.replace("pause_wave_on_saver = true","pause_wave_on_saver = 'true'").into_bytes()));
        assert_eq!(changed.bar,cfg.bar);assert_eq!(changed.alerts,cfg.alerts);
        assert_eq!(changed.home,cfg.home);assert_eq!(changed.ai,cfg.ai);
        Appearance::preset(5).apply(&mut changed);
        assert!(changed.general.pause_wave_on_saver);
    }
}
