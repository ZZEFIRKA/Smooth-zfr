//! Read-only proof helpers for optional compact visual meters.
//! They consume existing observations, do not request a statistic, and do
//! not turn an absent/invalid/first baseline into an apparent measured zero.

/// CPU fraction from two already collected GetSystemTimes observations.
/// The legacy full view keeps its old value separately; these compact
/// displays require actual monotonic complete counter evidence.
pub fn cpu_delta(previous:(u64,u64),current:Option<(u64,u64)>)->Option<f32>{
    let (idle,total)=current?;
    if previous.1==0||previous.0>previous.1||total==0||idle>total{return None;}
    let dt=total.checked_sub(previous.1).filter(|dt|*dt>0)?;
    let di=idle.checked_sub(previous.0)?;
    if di>dt{return None;}
    Some(1.0-di as f32/dt as f32)
}
pub fn fraction(used:u64,total:u64)->Option<f32>{
    (total>0&&used<=total).then(||used as f32/total as f32)
}
pub fn used_from_free(free:u64,total:u64)->Option<f32>{
    fraction(total.checked_sub(free)?,total)
}
pub fn observed_fraction(value:Option<f32>)->Option<f32>{
    value.filter(|v|v.is_finite()&&(0.0..=1.0).contains(v))
}
/// Exact finite nonnegative observed bytes/second, within the existing
/// integer byte formatter's representable range; never saturate to a fake
/// zero/huge rate.
pub fn observed_rate(value:Option<f64>)->Option<f64>{
    value.filter(|v|v.is_finite()&&*v>=0.0&&*v<u64::MAX as f64)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn cpu_baseline_zero_idle_and_invalid_counter_deltas_are_distinct(){
        assert_eq!(cpu_delta((0,0),Some((5,10))),None);
        assert_eq!(cpu_delta((5,10),None),None);
        assert_eq!(cpu_delta((5,10),Some((5,10))),None);
        assert_eq!(cpu_delta((5,10),Some((4,20))),None);
        assert_eq!(cpu_delta((5,10),Some((5,9))),None);
        assert_eq!(cpu_delta((5,10),Some((20,23))),None);
        assert_eq!(cpu_delta((9,8),Some((10,20))),None);
        assert_eq!(cpu_delta((5,10),Some((6,5))),None);
        assert_eq!(cpu_delta((5,10),Some((15,20))),Some(0.0));
        assert_eq!(cpu_delta((5,10),Some((5,20))),Some(1.0));
        assert_eq!(cpu_delta((5,10),Some((10,20))),Some(0.5));
    }
    #[test]
    fn memory_disk_and_network_unknown_are_not_zero(){
        assert_eq!(fraction(0,0),None);assert_eq!(fraction(9,8),None);
        assert_eq!(fraction(0,8),Some(0.0));assert_eq!(fraction(8,8),Some(1.0));
        assert_eq!(used_from_free(9,8),None);assert_eq!(used_from_free(0,0),None);
        assert_eq!(used_from_free(8,8),Some(0.0));assert_eq!(used_from_free(0,8),Some(1.0));
        assert_eq!(observed_fraction(None),None);assert_eq!(observed_fraction(Some(0.0)),Some(0.0));
        for v in [f32::NAN,f32::INFINITY,-0.01,1.01]{assert_eq!(observed_fraction(Some(v)),None);}
        assert_eq!(observed_rate(None),None);assert_eq!(observed_rate(Some(0.0)),Some(0.0));
        for v in [f64::NAN,f64::INFINITY,-1.0,u64::MAX as f64]{assert_eq!(observed_rate(Some(v)),None);}
        assert_eq!(observed_rate(Some(1234.5)),Some(1234.5));
    }
    #[test]
    fn optional_visual_mode_preserves_old_order_hidden_and_rollback(){
        use crate::config::{Config,Island,Meters};
        let raw="[bar]\norder=['status','memory','pill','apps']\n[bar.displays.Fixture]\nhidden=['memory']\n";
        let cfg=Config::parse(raw);
        assert_eq!(cfg.bar.meters,Meters::Full);
        let encoded=toml::to_string(&cfg).unwrap();
        assert!(!encoded.parse::<toml::Table>().unwrap()["bar"].as_table().unwrap().contains_key("meters"));
        for mode in [Meters::Compact,Meters::Number]{
            let mut changed=cfg.clone();changed.bar.meters=mode;
            let encoded=toml::to_string(&changed).unwrap();
            assert_eq!(Config::parse(&encoded),changed);
            assert!(Config::downgrade_profile(encoded.as_bytes().to_vec()));
            for i in [Island::Cpu,Island::Memory,Island::Disk,Island::Network]{
                assert_eq!(changed.bar.meters_for(i,true),mode);
                assert_eq!(changed.bar.meters_for(i,false),Meters::Full);
            }
            for i in [Island::Status,Island::Pill,Island::Apps,Island::Ai,Island::TrayGroup(1)]{
                assert_eq!(changed.bar.meters_for(i,true),Meters::Full);
            }
            assert_eq!(changed.bar.order,cfg.bar.order);
            assert_eq!(changed.bar.displays,cfg.bar.displays);
            let malformed=encoded.replace(&format!("meters = \"{}\"",if mode==Meters::Compact{"compact"}else{"number"}),"meters = \"future\"");
            assert!(!Config::downgrade_profile(malformed.into_bytes()));
        }
    }
}
