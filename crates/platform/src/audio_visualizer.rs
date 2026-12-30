//! Bounded float stream description and five-band visualizer policy. Pure
//! synthetic samples only in tests; no endpoint selection or capture APIs.
pub(super) const BANDS: usize = 5;
pub(super) const N: usize = 1024;
pub(super) const SILENCE: f32 = -120.0;
pub(super) const IEEE_FLOAT: u16 = 0x0003;
pub(super) const EXTENSIBLE: u16 = 0xfffe;
pub(super) const EXTENSION_BYTES: u16 = 22;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Mix {
    pub tag: u16,
    pub extra: u16,
    pub channels: u16,
    pub rate: u32,
    pub bits: u16,
    pub align: u16,
    pub byte_rate: u32,
    /// Value of valid bits and exact IEEE_FLOAT subtype if an extension exists.
    pub extension: Option<(u16, bool)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Format {
    pub channels: usize,
    pub rate: u32,
    pub block_align: usize,
}
impl Format {
    pub fn validate(m: Mix) -> Option<Self> {
        let encoding = match m.tag {
            IEEE_FLOAT => m.extra == 0 && m.extension.is_none(),
            EXTENSIBLE => m.extra == EXTENSION_BYTES && m.extension == Some((32, true)),
            _ => false,
        };
        let block_align = u32::from(m.channels).checked_mul(4)?;
        if !encoding || m.bits != 32 || !(1..=32).contains(&m.channels)
            || !(8_000..=384_000).contains(&m.rate) || u32::from(m.align) != block_align
            || m.rate.checked_mul(block_align)? != m.byte_rate
        { return None; }
        Some(Self { channels: usize::from(m.channels), rate: m.rate, block_align: block_align as usize })
    }
    pub fn valid_capacity(self, frames: u32) -> bool {
        frames > 0 && frames <= self.rate * 2 && self.packet_bytes(frames, frames).is_some()
    }
    pub fn packet_bytes(self, frames: u32, capacity: u32) -> Option<usize> {
        if frames == 0 || frames > capacity || frames > self.rate * 2 { return None; }
        (frames as usize).checked_mul(self.block_align).filter(|n| *n <= isize::MAX as usize)
    }
}

pub(super) fn live_generation(owner:u64,active:u64)->bool {owner!=0 && owner!=u64::MAX && owner==active}
pub(super) fn endpoint_matches(owner:u64,before:u64,after:u64,expected:&str,observed:Option<&str>)->bool {
    live_generation(owner,before) && live_generation(owner,after) && !expected.is_empty() && observed==Some(expected)
}

fn sample(v: f32) -> f32 { if v.is_finite() { v.clamp(-1.0,1.0) } else { 0.0 } }
/// A float frame is normalized before accumulation; no NaN, infinity, or
/// runaway values enter the ring or FFT. Never mix fewer/more channels.
/// Upstream #1044: an eight-channel endpoint may carry music on only two
/// channels. Silent channels do not dilute the visualizer. Keep the mono
/// denominator at one and at least two for every multichannel frame, so
/// one-sided stereo does not suddenly become twice as loud at a zero crossing.
pub(super) fn frame_mean(values: impl Iterator<Item=f32>, channels: usize) -> f32 {
    if !(1..=32).contains(&channels) { return 0.0; }
    let mut total=0.0; let mut count=0; let mut sounding=0;
    for value in values {
        if count == channels { return 0.0; }
        let value=sample(value);
        total+=value;
        sounding+=usize::from(value!=0.0);
        count+=1;
    }
    if count != channels { 0.0 }
    else { sample(total / sounding.max(channels.min(2)) as f32) }
}

pub(super) struct Ring { samples: [f32; N], at: usize }
impl Default for Ring { fn default() -> Self { Self { samples:[0.;N], at:0 } } }
impl Ring {
    pub fn clear(&mut self) { *self=Self::default(); }
    pub fn push(&mut self, value: f32) { self.samples[self.at]=sample(value); self.at=(self.at+1)%N; }
    /// Loudness in dB. Stack scratch arrays avoid a heap allocation every beat.
    pub fn spectrum(&self, rate:u32) -> [f32;BANDS] {
        if !(8_000..=384_000).contains(&rate) {return [SILENCE;BANDS];}
        let mut re: [f32;N]=std::array::from_fn(|i| self.samples[(self.at+i)%N]*(0.5-0.5*(std::f32::consts::TAU*i as f32/N as f32).cos()));
        let mut im=[0.0;N];
        fft(&mut re,&mut im);
        const EDGES:[f32;BANDS+1]=[50.0,160.0,400.0,1000.0,3000.0,10000.0];
        std::array::from_fn(|b| {
            let index=|hz:f32| ((hz*N as f32/rate as f32) as usize).clamp(1,N/2-1);
            let (lo,hi)=(index(EDGES[b]),index(EDGES[b+1]).max(index(EDGES[b])+1));
            let peak=(lo..hi).map(|k|re[k].hypot(im[k])).fold(0.0,f32::max)/(N as f32/4.0);
            // Compensate for the lower energy of higher bands.
            (20.0*(peak*(1.0+b as f32*0.9)).max(1e-6).log10()).clamp(SILENCE,24.0)
        })
    }
}
fn fft(re:&mut [f32;N], im:&mut [f32;N]) {
    let mut j=0;
    for i in 1..N {
        let mut bit=N>>1;
        while j&bit!=0 {j^=bit;bit>>=1;}
        j^=bit;
        if i<j {re.swap(i,j);im.swap(i,j);}
    }
    let mut len=2;
    while len<=N {
        let (ws,wc)=(-std::f32::consts::TAU/len as f32).sin_cos();
        for s in (0..N).step_by(len) {
            let (mut cr,mut ci)=(1.0f32,0.0f32);
            for k in s..s+len/2 {
                let m=k+len/2;
                let (tr,ti)=(re[m]*cr-im[m]*ci,re[m]*ci+im[m]*cr);
                re[m]=re[k]-tr; im[m]=im[k]-ti;
                re[k]+=tr; im[k]+=ti;
                (cr,ci)=(cr*wc-ci*ws,cr*ws+ci*wc);
            }
        }
        len<<=1;
    }
}

const SPAN:f32=22.0;
const FAINT:f32=-38.0;
/// Adapt the animation to recent peaks, while a whisper stays quiet. Exactly
/// one zero update settles the bars before suppressing repeated silence.
pub(super) struct Dance { top:[f32;BANDS], out:[f32;BANDS], quiet:u32 }
impl Default for Dance {fn default()->Self {Self{top:[FAINT;BANDS],out:[0.;BANDS],quiet:0}}}
impl Dance {
    pub fn step(&mut self, db:[f32;BANDS])->Option<[f32;BANDS]> {
        let db=db.map(|v|if v.is_finite(){v.clamp(SILENCE,24.0)}else{SILENCE});
        for (t,v) in self.top.iter_mut().zip(db) {*t=(*t-0.1).max(v).max(FAINT);}
        let loudest=self.top.iter().copied().fold(FAINT,f32::max);
        for ((o,v),t) in self.out.iter_mut().zip(db).zip(self.top) {
            let top=t*0.8+loudest*0.2;
            let now=((v-top)/SPAN+1.0).clamp(0.0,1.0);
            *o=if now>*o {*o+(now-*o)*0.65}else{*o*0.7+now*0.3};
        }
        if self.out.iter().all(|v|*v<0.01) {self.out=[0.;BANDS];self.quiet=self.quiet.saturating_add(1);}
        else {self.quiet=0;}
        (self.quiet<=1).then_some(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mix()->Mix {Mix{tag:IEEE_FLOAT,extra:0,channels:2,rate:48000,bits:32,align:8,byte_rate:384000,extension:None}}
    #[test]
    fn a_changed_default_or_generation_during_the_query_is_not_capture_authority() {
        assert!(endpoint_matches(7,7,7,"render-device",Some("render-device")));
        assert!(!endpoint_matches(7,7,8,"render-device",Some("render-device")));
        assert!(!endpoint_matches(7,8,7,"render-device",Some("render-device")));
        assert!(!endpoint_matches(7,7,7,"render-device",Some("other")));
        assert!(!endpoint_matches(7,7,7,"render-device",None));
        assert!(!endpoint_matches(7,7,7,"",Some("")));
        assert!(!live_generation(0,0) && !live_generation(u64::MAX,u64::MAX));
    }

    #[test]
    fn only_actual_32_bit_float_formats_and_bounded_frames_are_accepted() {
        let m=mix(); let f=Format::validate(m).unwrap();
        assert_eq!(f.packet_bytes(256,4096),Some(2048));
        assert!(f.valid_capacity(4096));
        assert!(!f.valid_capacity(0) && !f.valid_capacity(96001));
        assert_eq!(f.packet_bytes(4097,4096),None);
        assert_eq!(f.packet_bytes(0,4096),None);
        assert_eq!(Format::validate(Mix{tag:EXTENSIBLE,extra:EXTENSION_BYTES,extension:Some((32,true)),..m}),Some(f));
        for bad in [Mix{tag:1,..m},Mix{bits:16,..m},Mix{channels:0,..m},Mix{channels:33,..m},Mix{rate:0,..m},Mix{rate:500000,..m},Mix{align:4,..m},Mix{byte_rate:1,..m},
            Mix{extra:22,..m},Mix{tag:EXTENSIBLE,extra:21,extension:Some((32,true)),..m},Mix{tag:EXTENSIBLE,extra:22,extension:Some((32,false)),..m},Mix{tag:EXTENSIBLE,extra:22,extension:Some((24,true)),..m}] {
            assert!(Format::validate(bad).is_none(),"{bad:?}");
        }
    }
    #[test]
    fn bad_samples_are_bounded_before_fft() {
        assert_eq!(frame_mean([f32::NAN,f32::INFINITY].into_iter(),2),0.0);
        assert_eq!(frame_mean([1e20,-1e20].into_iter(),2),0.0);
        assert_eq!(frame_mean([1.0].into_iter(),2),0.0);
        assert_eq!(frame_mean([1.0,1.0,1.0].into_iter(),2),0.0);
        let mut r=Ring::default();
        for v in [f32::NAN,f32::INFINITY,f32::NEG_INFINITY,1e20] {r.push(v);}
        assert!(r.spectrum(48000).iter().all(|v|v.is_finite()&&*v>=SILENCE&&*v<=24.0));
        r.clear();
        assert_eq!(r.spectrum(48000),[SILENCE;BANDS]);
    }
    #[test]
    fn silent_surround_channels_do_not_attenuate_stereo_visuals() {
        // Upstream #1044 regression: both values used to differ by 4x.
        let stereo=frame_mean([0.5,0.3].into_iter(),2);
        let surround=frame_mean([0.5,0.0,0.3,0.0,0.0,0.0,-0.0,0.0].into_iter(),8);
        assert_eq!(stereo,0.4);
        assert_eq!(surround,stereo);
        assert_eq!(frame_mean([0.5,0.0].into_iter(),2),0.25);
        assert_eq!(frame_mean([0.5,0.0,0.0,0.0,0.0,0.0,0.0,0.0].into_iter(),8),0.25);
        assert_eq!(frame_mean([0.4].into_iter(),1),0.4);
        assert_eq!(frame_mean([0.0;8].into_iter(),8),0.0);
        assert!((frame_mean([0.4;8].into_iter(),8)-0.4).abs()<1e-6);
        assert!((frame_mean([0.5,-0.25,0.75,0.0,0.0,0.0,0.0,0.0].into_iter(),8)-1.0/3.0).abs()<1e-6);
        assert_eq!(frame_mean([1.0;32].into_iter(),32),1.0);
    }
    #[test]
    fn normalize_before_counting_and_require_one_exact_valid_frame() {
        assert_eq!(frame_mean([f32::NAN,f32::INFINITY,f32::NEG_INFINITY,-0.0].into_iter(),4),0.0);
        assert_eq!(frame_mean([f32::NAN,0.5,0.0,0.3,0.0,f32::INFINITY,0.0,-0.0].into_iter(),8),0.4);
        assert_eq!(frame_mean([f32::MAX,-f32::MAX,0.0,0.0].into_iter(),4),0.0);
        assert_eq!(frame_mean([f32::MAX,f32::MAX,0.0,0.0].into_iter(),4),1.0);
        assert_eq!(frame_mean([-f32::MAX].into_iter(),1),-1.0);
        assert_eq!(frame_mean(std::iter::empty(),0),0.0);
        assert_eq!(frame_mean([1.0;33].into_iter(),33),0.0);
        assert_eq!(frame_mean([0.4;7].into_iter(),8),0.0);
        assert_eq!(frame_mean([0.4;9].into_iter(),8),0.0);
        // A center-channel zero and genuine phase cancellation are not an
        // excuse to change the normalized signed mean into rectified audio.
        assert_eq!(frame_mean([0.5,-0.5,0.0,0.0,0.0,0.0,0.0,0.0].into_iter(),8),0.0);
    }
    #[test]
    fn identical_stereo_and_surround_content_yield_identical_wave_levels() {
        let mut stereo=Ring::default(); let mut surround=Ring::default();
        for n in 0..N {
            let phase=std::f32::consts::TAU*250.0*n as f32/48000.0;
            let (left,right)=(phase.sin()*0.5,phase.sin()*0.3);
            stereo.push(frame_mean([left,right].into_iter(),2));
            surround.push(frame_mean([left,right,0.0,0.0,0.0,0.0,0.0,0.0].into_iter(),8));
        }
        let (st,sw)=(stereo.spectrum(48000),surround.spectrum(48000));
        assert_eq!(st,sw);
        assert_eq!((0..BANDS).max_by(|x,y|st[*x].total_cmp(&st[*y])),Some(1));
        let mut ds=Dance::default(); let mut dw=Dance::default();
        for _ in 0..90 {assert_eq!(ds.step(st),dw.step(sw));}
    }
    #[test]
    fn tones_light_their_own_band() {
        for (hz,band) in [(90.0,0),(250.0,1),(700.0,2),(2000.0,3),(6000.0,4)] {
            let mut r=Ring::default();
            for n in 0..N {r.push((std::f32::consts::TAU*hz*n as f32/48000.0).sin()*0.5);}
            let b=r.spectrum(48000);
            assert_eq!((0..BANDS).max_by(|x,y|b[*x].total_cmp(&b[*y])).unwrap(),band,"{hz}: {b:?}");
        }
    }
    #[test]
    fn quiet_and_loud_beats_move_but_silence_settles_once() {
        let swing=|level:f32| {
            let mut d=Dance{top:[0.;BANDS],..Default::default()};
            let heights:Vec<_>=(0..900).filter_map(|i|d.step([level-(i%15) as f32*0.8;BANDS])).skip(600).map(|v|v[0]).collect();
            heights.iter().copied().fold(0.0,f32::max)-heights.iter().copied().fold(1.0,f32::min)
        };
        let (loud,quiet)=(swing(-6.),swing(-26.));
        assert!(loud>0.25&&(loud-quiet).abs()<0.05,"{loud} {quiet}");
        let mut d=Dance::default();
        let whisper=(0..90).filter_map(|_|d.step([-55.;BANDS])).last().unwrap();
        assert!(whisper[0]<0.3);
        for _ in 0..5 {d.step([-8.;BANDS]);}
        let sent:Vec<_>=(0..40).filter_map(|_|d.step([SILENCE;BANDS])).collect();
        assert_eq!(sent.last().copied(),Some([0.;BANDS]));
        assert_eq!(sent.iter().filter(|v|**v==[0.;BANDS]).count(),1);
        assert_eq!(d.step([f32::NAN;BANDS]),None);
    }
}
