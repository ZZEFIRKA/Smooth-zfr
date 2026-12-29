//! Optional SI bit-rate formatting of an already observed byte-per-second
//! sample. No source or adapter selection and no native work.

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Unit{Bit,Kbit,Mbit,Gbit,Tbit,Pbit,Ebit}
impl Unit{
    pub const fn key(self)->&'static str{
        match self{Self::Bit=>"bit/s",Self::Kbit=>"kbit/s",Self::Mbit=>"Mbit/s",
            Self::Gbit=>"Gbit/s",Self::Tbit=>"Tbit/s",Self::Pbit=>"Pbit/s",Self::Ebit=>"Ebit/s"}
    }
}
const UNITS:[Unit;7]=[Unit::Bit,Unit::Kbit,Unit::Mbit,Unit::Gbit,Unit::Tbit,Unit::Pbit,Unit::Ebit];
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Formatted{pub number:String,pub unit:Unit}

/// One measured value, or None for a missing/invalid observation. Multiply
/// bytes by eight and choose decimal SI prefixes, not binary memory units.
/// Positive sub-display-resolution values are explicitly less-than, never
/// an apparently measured zero. Rounding over a prefix promotes the unit.
pub fn bits(value:Option<f64>,decimal_comma:bool)->Option<Formatted>{
    let bytes=crate::meter_model::observed_rate(value)?;
    let mut v=if bytes==0.0{0.0}else{bytes*8.0};
    let mut index=0;
    while v>=1000.0&&index+1<UNITS.len(){v/=1000.0;index+=1;}
    let mut rounded=if v<100.0{(v*10.0).round()/10.0}else{v.round()};
    if rounded>=1000.0&&index+1<UNITS.len(){
        v/=1000.0;index+=1;rounded=(v*10.0).round()/10.0;
    }
    let number=if v>0.0&&v<0.1{"<0.1".into()}
        else if rounded.fract()==0.0{format!("{rounded:.0}")}
        else{format!("{rounded:.1}")};
    let number=if decimal_comma{number.replace('.',",")}else{number};
    Some(Formatted{number,unit:UNITS[index]})
}

#[cfg(test)]
mod tests{
    use super::*;
    fn given(bytes:f64,comma:bool)->Formatted{bits(Some(bytes),comma).unwrap()}
    #[test]
    fn exact_decimal_conversion_and_prefix_rounding(){
        assert_eq!(given(0.125,false),Formatted{number:"1".into(),unit:Unit::Bit});
        assert_eq!(given(125.0,false),Formatted{number:"1".into(),unit:Unit::Kbit});
        assert_eq!(given(125_000.0,false),Formatted{number:"1".into(),unit:Unit::Mbit});
        assert_eq!(given(125_000_000.0,false),Formatted{number:"1".into(),unit:Unit::Gbit});
        assert_eq!(given(125_000_000_000.0,false),Formatted{number:"1".into(),unit:Unit::Tbit});
        assert_eq!(given(125_000_000_000_000.0,false),Formatted{number:"1".into(),unit:Unit::Pbit});
        assert_eq!(given(125_000_000_000_000_000.0,false),Formatted{number:"1".into(),unit:Unit::Ebit});
        assert_eq!(given(124_999.0,false),Formatted{number:"1".into(),unit:Unit::Mbit});
        assert_eq!(given(11_100_000.0,true),Formatted{number:"88,8".into(),unit:Unit::Mbit});
        assert_eq!(given(11_100_000.0,false),Formatted{number:"88.8".into(),unit:Unit::Mbit});
    }
    #[test]
    fn missing_invalid_idle_and_tiny_positive_are_distinct(){
        assert_eq!(bits(None,false),None);
        for x in [-1.0,f64::NAN,f64::INFINITY,u64::MAX as f64]{assert_eq!(bits(Some(x),false),None);}
        assert_eq!(given(0.0,false),Formatted{number:"0".into(),unit:Unit::Bit});
        assert_eq!(given(-0.0,false),given(0.0,false));
        assert_eq!(given(0.001,false),Formatted{number:"<0.1".into(),unit:Unit::Bit});
        assert_eq!(given(0.001,true),Formatted{number:"<0,1".into(),unit:Unit::Bit});
    }
    #[test]
    fn speed_unit_preference_keeps_legacy_encoding_and_other_settings(){
        use crate::config::{Config,Island,Meters};
        let raw="[bar]\norder=['status','network','pill','apps']\nmeters='compact'\n[bar.displays.Fixture]\nhidden=['network']\n";
        let cfg=Config::parse(raw);
        assert!(!cfg.bar.bits);assert_eq!(cfg.bar.meters,Meters::Compact);
        let old=toml::to_string(&cfg).unwrap();
        assert!(!old.parse::<toml::Table>().unwrap()["bar"].as_table().unwrap().contains_key("bits"));
        let mut changed=cfg.clone();changed.bar.bits=true;
        let new=toml::to_string(&changed).unwrap();
        assert_eq!(Config::parse(&new),changed);
        assert!(Config::downgrade_profile(new.as_bytes().to_vec()));
        assert!(!Config::downgrade_profile(new.replace("bits = true","bits = 'true'").into_bytes()));
        assert_eq!(changed.bar.order,cfg.bar.order);
        assert_eq!(changed.bar.displays,cfg.bar.displays);
        assert_eq!(changed.bar.meters_for(Island::Network,true),cfg.bar.meters);
    }
}
