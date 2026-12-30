//! Passive timing for an already selected, actually observed player. This
//! proof never authorizes transport or reads a provider on its own.
use std::time::{Duration,Instant};
const MAX_LENGTH:f64=7.0*24.0*3600.0;
const NATIVE_TTL:Duration=Duration::from_secs(8);
const WEB_TTL:Duration=Duration::from_secs(20);
const UNRATED_TTL:f64=4.0;

#[derive(Clone,Copy,Debug,PartialEq)]
pub struct ProgressObservation {
    seconds:f64,
    duration:f64,
    sampled:Instant,
    until:Instant,
    rate:f64,
}
impl ProgressObservation {
    fn new(seconds:f64,duration:f64,sampled:Instant,until:Instant,rate:f64)->Option<Self>{
        if !duration.is_finite()||duration<=0.0||duration>MAX_LENGTH||!seconds.is_finite()
            ||seconds<0.0||seconds>duration||until<=sampled||!rate.is_finite()||rate<0.0{return None;}
        Some(Self{seconds,duration,sampled,until,rate})
    }
    /// Windows Position is current as of LastUpdatedTime. Interpolate only
    /// with a reported positive playback rate and a still-current sample.
    /// A player without a rate can display a recent measured position only.
    pub fn native(position:f64,duration:f64,origin_age:f64,playing:bool,rate:Option<f64>,started:Instant,sampled:Instant)->Option<Self>{
        if sampled<started||!origin_age.is_finite()||origin_age<0.0
            ||!position.is_finite()||position<0.0||position>duration{return None;}
        let deadline=started.checked_add(NATIVE_TTL)?;
        if !playing{return Self::new(position,duration,sampled,deadline,0.0);}
        if let Some(rate)=rate.filter(|r|r.is_finite()&&*r>0.0&&*r<=16.0){
            if origin_age>6.0*3600.0{return None;}
            return Self::new(position+origin_age*rate,duration,sampled,deadline,rate);
        }
        // No guessed 1.0x. If the raw timeline sample is already old,
        // exposing it as live progress would be misleading.
        if origin_age>=UNRATED_TTL{return None;}
        let known_until=sampled.checked_add(Duration::from_secs_f64(UNRATED_TTL-origin_age))?;
        Self::new(position,duration,sampled,deadline.min(known_until),0.0)
    }
    /// Web player GET reports measured progress_ms. Request-start serves as
    /// the conservative age bound, not a basis for speculative playback.
    pub fn measured_web(position_ms:u64,duration_ms:u64,requested:Instant)->Option<Self>{
        if position_ms>duration_ms{return None;}
        Self::new(position_ms as f64/1000.,duration_ms as f64/1000.,requested,requested.checked_add(WEB_TTL)?,0.0)
    }
    /// The original measured-at-sampling timeline position, which remains
    /// bounded even if the passive projection has since expired.
    pub fn sampled_position(self)->f64{self.seconds}
    pub fn position(self,now:Instant)->Option<f64>{
        if now>=self.until{return None;}
        let age=now.checked_duration_since(self.sampled)?.as_secs_f64();
        Some((self.seconds+age*self.rate).min(self.duration))
    }
    pub fn fraction(self,now:Instant)->Option<f32>{Some((self.position(now)?/self.duration)as f32)}
    /// A visual-only wake, never another media/provider read. Static values
    /// need only an expiry repaint, and a live line moves at most once/sec.
    pub fn next_paint(self,now:Instant)->Option<Instant>{
        let fraction=self.fraction(now)?;
        Some(if self.rate>0.0&&fraction<1.0{now.checked_add(Duration::from_secs(1))?.min(self.until)}else{self.until})
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn native_projection_requires_actual_rate_and_expires_after_the_live_read(){
        let t=Instant::now();
        let p=ProgressObservation::native(20.,100.,3.,true,Some(2.),t,t).unwrap();
        assert_eq!(p.fraction(t),Some(0.26));
        assert_eq!(p.fraction(t+Duration::from_secs(2)),Some(0.30));
        assert_eq!(p.next_paint(t),Some(t+Duration::from_secs(1)));
        assert_eq!(p.fraction(t+NATIVE_TTL),None);
        assert!(p.fraction(t-Duration::from_millis(1)).is_none());
        assert!(ProgressObservation::native(99.,100.,2.,true,Some(1.),t,t).is_none());
        assert!(ProgressObservation::native(20.,100.,0.,true,Some(1.),t,t+NATIVE_TTL).is_none());
    }
    #[test]
    fn unknown_rate_and_remote_readback_never_advance_themselves(){
        let t=Instant::now();
        let raw=ProgressObservation::native(50.,100.,1.,true,None,t,t).unwrap();
        assert_eq!(raw.fraction(t+Duration::from_secs(2)),Some(0.5));
        assert_eq!(raw.next_paint(t),Some(t+Duration::from_secs(3)));
        assert_eq!(raw.fraction(t+Duration::from_secs(3)),None);
        assert!(ProgressObservation::native(50.,100.,5.,true,None,t,t).is_none());
        let web=ProgressObservation::measured_web(25000,100000,t).unwrap();
        assert_eq!(web.fraction(t+Duration::from_secs(19)),Some(0.25));
        assert_eq!(web.next_paint(t),Some(t+WEB_TTL));
        assert_eq!(web.fraction(t+WEB_TTL),None);
        let paused=ProgressObservation::native(25.,100.,3600.,false,Some(4.),t,t).unwrap();
        assert_eq!(paused.fraction(t+Duration::from_secs(7)),Some(0.25));
        assert_eq!(paused.next_paint(t),Some(t+NATIVE_TTL));
    }
    #[test]
    fn missing_invalid_or_conflicting_timeline_is_not_a_zero_fraction(){
        let t=Instant::now();
        for (pos,len,age) in [(0.,0.,0.),(0.,f64::INFINITY,0.),(f64::NAN,100.,0.),
            (-1.,100.,0.),(101.,100.,0.),(0.,100.,-1.),(0.,100.,f64::NAN)]{
            assert!(ProgressObservation::native(pos,len,age,true,Some(1.),t,t).is_none());
        }
        assert!(ProgressObservation::measured_web(1,0,t).is_none());
        assert!(ProgressObservation::measured_web(101,100,t).is_none());
        assert_eq!(ProgressObservation::measured_web(0,100,t).unwrap().fraction(t),Some(0.));
    }
}
