// Pure geometry and timing for Spectrum Flow (physical pixels).
pub const ENTER: f32 = 0.600;
pub const EXIT: f32 = 0.450;
pub const COLLAPSE: f32 = 0.120;
pub const LOOP: f32 = 4.0;
pub const ATTACK: f32 = 0.050;
pub const DECAY: f32 = 0.220;

#[derive(Clone, Copy, Default)]
pub struct Transition {
    pub target: bool,
    from: f32,
    from_width: f32,
    elapsed: f32,
    pub progress: f32,
    pub width: f32,
}
fn cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0*t*t*t } else { 1.0-(-2.0*t+2.0).powi(3)/2.0 }
}
impl Transition {
    pub fn step(&mut self, target: bool, dt: f32) {
        if target != self.target {
            self.target = target;
            self.from = self.progress;
            self.from_width = self.width;
            self.elapsed = 0.0;
            return;
        }
        self.elapsed += dt.max(0.0);
        let duration = if target { ENTER } else { EXIT };
        let to = if target { 1.0 } else { 0.0 };
        self.progress = self.from + (to-self.from)*cubic(self.elapsed/duration);
        self.width = if target {
            self.from_width + (1.0-self.from_width)*cubic(self.elapsed/0.120)
        } else {
            self.from_width * (1.0-((self.elapsed-(EXIT-COLLAPSE))/COLLAPSE).clamp(0.0,1.0).powi(3))
        };
        if self.elapsed >= duration { self.progress = to; self.width = to; }
    }
}
pub fn envelope(old: f32, sample: f32, dt: f32) -> f32 {
    let sample = sample.clamp(0.0,1.0);
    let tau = if sample > old { ATTACK } else { DECAY };
    old + (sample-old)*(1.0-(-dt.max(0.0)/tau).exp())
}

// Centerline of the top edge, inset by half the stroke so no part extends
// outside the display. Path distance is measured from the top center.
pub fn raster(pixels: &mut [u8], w: usize, h: usize, radius: f32, thickness: f32,
              progress: f32, phase: f32, intensity: f32, pulse: f32) {
    let phase = phase.rem_euclid(1.0);
    let gain = 1.0 - intensity.clamp(0.0,1.0)*0.55*(1.0-pulse.clamp(0.0,1.0));
    raster_edge(pixels,w,h,radius,thickness,progress,|distance|{
        (rainbow((distance*0.5+0.5-phase).rem_euclid(1.0)),gain)
    });
}

// Both styles use the exact same inset, rounded geometry and transport clip.
// Signed normalized distance runs from -1 at the left corner to +1 at right.
fn raster_edge(pixels:&mut [u8],w:usize,h:usize,radius:f32,thickness:f32,progress:f32,
               ink:impl Fn(f32)->([f32;3],f32)) {
    pixels.fill(0);
    if w == 0 || h == 0 || thickness <= 0.001 || progress <= 0.00001 { return; }
    let half = (thickness/2.0).min(w as f32/2.0);
    let mid = w as f32/2.0;
    let outer = radius.clamp(0.0, mid);
    let r = (outer-half).max(0.0);
    let straight = (mid-outer.max(half)).max(0.0);
    let length = straight + r*std::f32::consts::FRAC_PI_2;
    let reach = length*progress.clamp(0.0,1.0);
    for y in 0..h {
        let yy = y as f32+0.5;
        // Below the horizontal stroke only the corners can contain colour.
        let corner = (outer+half+1.0).ceil() as usize;
        let ranges = if yy <= thickness+1.0 {
            [(0,w),(0,0)]
        } else { [(0,corner.min(w/2)),(w-corner.min(w/2),w)] };
        for (lo,hi) in ranges {
            for x in lo..hi {
                let xx = x as f32+0.5;
                let u = (xx-mid).abs();
                let along = if u <= straight || r == 0.0 { u.min(straight) }
                    else { straight+r*((u-straight).atan2(outer-yy)).clamp(0.0,std::f32::consts::FRAC_PI_2) };
                let s = along.min(reach);
                let (cx,cy) = if s <= straight || r == 0.0 { (s,half) }
                    else { let angle=(s-straight)/r; (straight+r*angle.sin(),outer-r*angle.cos()) };
                let dist=(u-cx).hypot(yy-cy);
                let coverage = (half+0.5-dist).clamp(0.0,1.0) * (progress*20.0).min(1.0);
                if coverage <= 0.0 { continue; }
                let (color,gain)=ink((if xx<mid {-s} else {s})/length.max(1.0));
                let alpha=coverage*gain.clamp(0.0,1.0);
                if alpha<=0.0 {continue;}
                let i=(y*w+x)*4;
                for c in 0..3 { pixels[i+c]=(color[c]*alpha).round() as u8; }
                pixels[i+3]=(255.0*alpha).round() as u8;
            }
        }
    }
}
pub fn rainbow(hue: f32) -> [f32;3] {
    const STOPS: [[f32;3];7] = [
        [95.,55.,255.], [10.,159.,255.], [90.,227.,255.],
        [160.,209.,48.], [230.,173.,50.], [242.,90.,191.], [95.,55.,255.]
    ];
    let p=hue.rem_euclid(1.0)*6.0;
    let i=(p.floor() as usize).min(5);
    let f=p-i as f32;
    std::array::from_fn(|c| STOPS[i][c]+(STOPS[i+1][c]-STOPS[i][c])*f)
}

// Six actual frequency bands. Sixth-order high/low rolloffs reduce bass
// leakage into the vocal/presence bands. Double precision keeps the sub-bass
// filters stable even on high sample-rate endpoints. No FFT allocations or PCM
// history: each channel owns only its filter state.
pub const BAND_COUNT:usize=6;
pub const BAND_DEFAULTS:[u8;BAND_COUNT]=[80,80,85,90,80,75];
pub const BAND_EDGES:[f64;BAND_COUNT+1]=[20.,60.,250.,500.,2000.,4000.,20000.];

#[derive(Clone,Copy,Default)]
struct Biquad {z1:f64,z2:f64}
#[derive(Clone,Copy)]
struct Coeff {b0:f64,b1:f64,b2:f64,a1:f64,a2:f64}
impl Coeff {
    fn butterworth(hz:f64,rate:f64,high:bool,q:f64)->Self {
        let w=std::f64::consts::TAU*hz.min(rate*0.45)/rate;
        let (sin,cos)=w.sin_cos();
        let alpha=sin/(2.*q);
        let norm=1./(1.+alpha);
        let b0=if high{(1.+cos)*0.5}else{(1.-cos)*0.5};
        Self{b0:b0*norm,b1:(if high{-2.}else{2.})*b0*norm,b2:b0*norm,
             a1:-2.*cos*norm,a2:(1.-alpha)*norm}
    }
}
impl Biquad {
    #[inline]
    fn sample(&mut self,x:f64,c:Coeff)->f64 {
        let y=c.b0*x+self.z1;
        self.z1=c.b1*x-c.a1*y+self.z2;
        self.z2=c.b2*x-c.a2*y;
        // Avoid denormal slowdowns in long silent passages.
        if self.z1.abs()<1e-24{self.z1=0.;}
        if self.z2.abs()<1e-24{self.z2=0.;}
        y
    }
}
#[derive(Clone,Copy)]
struct BandPass {high:[Coeff;3],low:[Coeff;3],enabled:bool}
pub struct BandCoefficients {bands:[BandPass;BAND_COUNT],classic:f32}
#[derive(Clone,Copy,Default)]
pub struct BandFilter {states:[[Biquad;6];BAND_COUNT],classic_low:f32}
impl BandFilter {
    pub fn coefficients(rate:f32)->BandCoefficients {
        let rate=f64::from(rate.max(1000.));
        // Correct Q factors for a sixth-order Butterworth cascade.
        let q=[0.5176380902,0.7071067812,1.9318516526];
        BandCoefficients {
            bands:std::array::from_fn(|i|BandPass{
                high:q.map(|q|Coeff::butterworth(BAND_EDGES[i],rate,true,q)),
                low:q.map(|q|Coeff::butterworth(BAND_EDGES[i+1],rate,false,q)),
                enabled:BAND_EDGES[i]<rate*0.45,
            }),
            classic:(1.-(-std::f64::consts::TAU*150./rate).exp()) as f32,
        }
    }
    pub fn sample(&mut self,value:f32,k:&BandCoefficients)->[f32;BAND_COUNT] {
        self.classic_low+=k.classic*(value-self.classic_low);
        std::array::from_fn(|i|{
            let c=&k.bands[i];
            if !c.enabled{return 0.;}
            let s=&mut self.states[i];
            let mut x=f64::from(value);
            for j in 0..3 {x=s[j].sample(x,c.high[j]);}
            for j in 0..3 {x=s[j+3].sample(x,c.low[j]);}
            x as f32
        })
    }
    // Preserve the original Rainbow and Classic Polar audio drive.
    pub fn classic_low(&self)->f32 {self.classic_low}
}

// Match raster_edge's actual inset centerline. Values describe the midpoint
// and length of one rounded corner in normalized center-to-end distance.
#[derive(Clone,Copy,Debug)]
pub struct CornerSpan {pub center:f32,pub length:f32}
pub fn corner_span(w:usize,radius:f32,thickness:f32)->Option<CornerSpan>{
    let mid=w as f32/2.0;
    let half=(thickness/2.0).min(mid);
    let outer=radius.clamp(0.0,mid);
    let r=(outer-half).max(0.0);
    let straight=(mid-outer.max(half)).max(0.0);
    let arc=r*std::f32::consts::FRAC_PI_2;
    let length=straight+arc;
    if arc<=0.001 || length<=0.0 {return None;}
    Some(CornerSpan{center:(straight+arc*0.5)/length,length:arc/length})
}
// Silence never produces a synthetic beat. The detector follows actual
// loopback energy using an adaptive fast/slow envelope and a refractory gate.
#[derive(Clone, Copy)]
struct Echo { age:f32, amplitude:f32 }
#[derive(Default)]
pub struct PolarEcho {
    waves:Vec<Echo>,
    fast:f32,
    slow:f32,
    since_onset:f32,
    armed:bool,
    signal_seen:bool,
}
pub const ECHO_SAMPLES:usize=513;
pub type EchoInk=[([f32;3],f32);ECHO_SAMPLES];

impl PolarEcho {
    pub fn clear(&mut self) {*self=Self::default();}
    pub fn step(&mut self,sample:f32,dt:f32,playing:bool,sensitivity:f32){
        let dt=dt.clamp(0.0,0.1);
        for wave in &mut self.waves {wave.age+=dt;}
        self.waves.retain(|wave|wave.age<2.2);
        self.since_onset=(self.since_onset+dt).min(10.0);
        let sample=if playing && sample.is_finite(){sample.clamp(0.0,1.0)}else{0.0};
        let prev=self.fast;
        self.fast+=(sample-self.fast)*(1.0-(-dt/0.022).exp());
        self.slow+=(sample-self.slow)*(1.0-(-dt/0.32).exp());
        let sensitivity=sensitivity.clamp(0.,1.);
        let threshold=(0.10-0.075*sensitivity).max(self.slow*(0.42-0.20*sensitivity));
        let novelty=self.fast-self.slow;
        if novelty<threshold*0.45 || self.fast<0.009 {self.armed=true;}
        let first=!self.signal_seen && self.fast>threshold;
        let rising=self.fast-prev>0.001;
        if playing && sensitivity>0.0 && sample>0.009 && self.fast>0.018 &&
            (first || (self.armed && rising && novelty>threshold && self.since_onset>=0.13)) {
            // A stronger onset moves faster and has a brighter core.
            let amplitude=(self.fast*1.7+novelty.max(0.0)*2.2).clamp(0.18,1.0);
            if self.waves.len()>=16 {self.waves.remove(0);}
            self.waves.push(Echo{age:0.0,amplitude});
            self.armed=false;
            self.signal_seen=true;
            self.since_onset=0.0;
        }
        if !playing {
            // Permit a new onset when playback truly resumes, but leave
            // existing echoes alive through the transport's 450 ms retraction.
            self.signal_seen=false;
            self.armed=true;
        }
    }
    pub fn ink(&self,softness:f32,sensitivity:f32)->EchoInk {
        let softness=softness.clamp(0.0,1.0);
        let sensitivity=sensitivity.clamp(0.0,1.0);
        // Precompute the mirrored gradient once per animation frame, not
        // once per pixel or monitor. No colour or opacity floor in this style.
        let mut energy=[0.0f32;ECHO_SAMPLES];
        for wave in &self.waves {
            for k in 0..3 {
                let age=wave.age-k as f32*0.13;
                if !(0.0..2.2).contains(&age){continue;}
                let pos=age*(0.88+wave.amplitude*0.24);
                let sigma=0.025+softness*0.075+k as f32*0.012;
                let attack=(age/ATTACK).clamp(0.0,1.0);
                let fade=(-age*0.85).exp()*attack*wave.amplitude*0.54f32.powi(k);
                let lo=((pos-4.0*sigma)*(ECHO_SAMPLES-1) as f32).floor().clamp(0.,(ECHO_SAMPLES-1) as f32) as usize;
                let hi=((pos+4.0*sigma)*(ECHO_SAMPLES-1) as f32).ceil().clamp(0.,(ECHO_SAMPLES-1) as f32) as usize;
                for (i,e) in energy.iter_mut().enumerate().take(hi+1).skip(lo) {
                    let d=i as f32/(ECHO_SAMPLES-1) as f32;
                    *e+=(-0.5*((d-pos)/sigma).powi(2)).exp()*fade;
                }
            }
        }
        std::array::from_fn(|i|{
            let e=(energy[i]*sensitivity*2.7).clamp(0.0,1.0);
            let alpha=if e<0.004 {0.0}else{e.powf(0.85)};
            let core=e.powf(0.75);
            ([255.0,164.0+91.0*core,100.0+155.0*core],alpha)
        })
    }
}
// Each band owns an adaptive level reference, onset detector and a short
// history of *actual* audio energy. A moving envelope complements the existing
// transient echoes, so sustained instruments remain visible without fake beats.
const HISTORY:usize=120;
const HISTORY_STEP:f32=1./60.;
const REFERENCE:[f32;BAND_COUNT]=[0.23,0.20,0.085,0.060,0.035,0.022];
const SPEED:[f32;BAND_COUNT]=[0.85,1.0,1.13,1.38,1.62,1.85];
const WIDTH:[f32;BAND_COUNT]=[1.12,1.0,0.79,0.57,0.37,0.22];
const DECAY_RATE:[f32;BAND_COUNT]=[1.1,1.1,1.15,1.22,1.4,1.6];
const STRENGTH:[f32;BAND_COUNT]=[0.92,1.0,1.0,1.05,1.05,1.1];

struct BandMotion {
    detector:PolarEcho,
    reference:f32,
    presence:f32,
    history:[f32;HISTORY],
    head:usize,
    elapsed:f32,
    phase:f32,
}
impl Default for BandMotion {
    fn default()->Self {
        Self{detector:PolarEcho::default(),reference:0.,presence:0.,history:[0.;HISTORY],
             head:0,elapsed:0.,phase:0.}
    }
}
impl BandMotion {
    fn step(&mut self,raw:f32,dt:f32,playing:bool,band:usize){
        let dt=dt.clamp(0.,0.1);
        // Independent, slow gain adaptation preserves the dynamics of each
        // band even when the kick is much louder than the vocal or cymbal.
        let raw=if playing && raw.is_finite(){raw.clamp(0.,1.)}else{0.};
        let ref_tau=if raw>self.reference{0.45}else{3.5};
        self.reference+=(raw-self.reference)*(1.-(-dt/ref_tau).exp());
        let normalized=((raw-0.0007).max(0.)/
            REFERENCE[band].max(self.reference*1.35)).clamp(0.,1.).powf(0.62);
        let tau=if normalized>self.presence{[0.045,0.04,0.03,0.025,0.018,0.014][band]}
            else{[0.24,0.23,0.19,0.16,0.13,0.11][band]};
        self.presence+=(normalized-self.presence)*(1.-(-dt/tau).exp());
        if self.presence<0.001 {self.presence=0.;}
        self.detector.step(normalized,dt,playing,1.);
        // Sample the envelope at fixed time intervals, regardless of refresh
        // rate. Delay across the edge makes music-driven changes travel.
        self.elapsed+=dt;
        while self.elapsed>=HISTORY_STEP {
            self.elapsed-=HISTORY_STEP;
            self.head=(self.head+1)%HISTORY;
            self.history[self.head]=self.presence;
        }
        // This is a smooth carrier for sustained energy, not a beat clock.
        // It cannot draw any light without a nonzero envelope.
        self.phase=(self.phase+dt*self.presence*(0.85+band as f32*0.32)).rem_euclid(1.);
    }
    fn delayed(&self,seconds:f32)->f32{
        let t=(seconds/HISTORY_STEP).clamp(0.,(HISTORY-2) as f32);
        let i=t.floor() as usize;let f=t-i as f32;
        let a=self.history[(self.head+HISTORY-i)%HISTORY];
        let b=self.history[(self.head+HISTORY-i-1)%HISTORY];
        a+(b-a)*f
    }
}
#[derive(Default)]
pub struct Resonance {
    bands:[BandMotion;BAND_COUNT],
}
impl Resonance {
    pub fn clear(&mut self){*self=Self::default();}
    pub fn step(&mut self,levels:[f32;BAND_COUNT],dt:f32,playing:bool){
        for (i,band) in self.bands.iter_mut().enumerate(){
            band.step(levels[i],dt,playing,i);
        }
    }
    pub fn ink(&self,softness:f32,sensitivity:f32,mix:[f32;BAND_COUNT],corner:Option<CornerSpan>,emphasis:f32)->EchoInk {
        let mut bass=[0.0f32;ECHO_SAMPLES];
        let mut detail=[0.0f32;ECHO_SAMPLES];
        let softness=softness.clamp(0.,1.);
        let emphasis=emphasis.clamp(0.,1.);
        for (band,motion) in self.bands.iter().enumerate(){
            // Apply the user's gain once, at the ink stage. A 0% setting
            // is a true mute; a 100% treble setting is not secretly reduced.
            let weight=mix[band].clamp(0.,1.)*STRENGTH[band];
            if weight==0.0{continue}
            let energy=if band<2{&mut bass}else{&mut detail};
            for pulse in &motion.detector.waves {
                let speed=(0.88+pulse.amplitude*0.35)*SPEED[band];
                let layers=[1,1,2,3,2,2][band];
                for k in 0..layers {
                    let age=pulse.age-k as f32*[0.13,0.13,0.11,0.085,0.065,0.048][band];
                    if !(0.0..2.2).contains(&age){continue}
                    let pos=age*speed;
                    let sigma=(0.025+softness*0.075)*WIDTH[band]+k as f32*0.007;
                    let attack=(age/[0.050,0.050,0.038,0.03,0.022,0.018][band]).clamp(0.,1.);
                    let gain=(-age*DECAY_RATE[band]).exp()*attack*pulse.amplitude*0.63f32.powi(k)*weight;
                    add_gaussian(energy,pos,sigma,gain);
                }
                if let Some(c)=corner {
                    let age=pulse.age-c.center/speed;
                    if age>=0.0 && emphasis>0.0 {
                        let attack=(age/0.045).clamp(0.,1.);
                        let gain=attack*(-age*4.0).exp()*pulse.amplitude*weight*emphasis*
                            [1.4,1.4,1.15,1.05,0.95,0.85][band];
                        add_gaussian(energy,c.center,(c.length*0.55).max(0.009),gain);
                    }
                }
            }
            for (i,e) in energy.iter_mut().enumerate(){
                let d=i as f32/(ECHO_SAMPLES-1) as f32;
                let live=motion.delayed(d/SPEED[band]);
                if live<0.003{continue}
                // Different wavelengths: wide bass swells, rolling vocal
                // bands and narrow high-frequency ripples. Energy history
                // determines how much of each wave actually exists.
                let cycles=[0.90,1.15,1.65,2.25,3.25,4.6][band];
                let carrier=(0.5+0.5*(std::f32::consts::TAU*(d*cycles-motion.phase)).cos()).powi(2);
                let corner_gain=corner.map(|c|{
                    let sigma=(c.length*0.65).max(0.009);
                    1.+0.55*emphasis*(-0.5*((d-c.center)/sigma).powi(2)).exp()
                }).unwrap_or(1.);
                let amount=[0.16,0.18,0.31,0.38,0.36,0.34][band];
                *e+=live*weight*amount*carrier*corner_gain;
            }
        }
        let sensitivity=sensitivity.clamp(0.,1.);
        std::array::from_fn(|i|{
            let d=i as f32/(ECHO_SAMPLES-1) as f32;
            // Separate soft-knee layers keep the bass powerful without
            // letting a saturated bass pulse hide all vocal/treble detail.
            let low=0.88*(1.-(-bass[i]*2.9*sensitivity).exp());
            let high=1.-(-detail[i]*3.1*sensitivity).exp();
            let e=low+(1.-low)*high;
            let end=if let Some(c)=corner {
                let f=((1.0-d)/(c.length*0.65).max(0.001)).clamp(0.,1.);
                f*f*(3.0-2.0*f)
            }else{1.0};
            let alpha=if e<0.004{0.0}else{e.powf(0.85)*end};
            let core=(e.powf(0.75)+high*0.12).min(1.);
            ([255.,164.+91.*core,100.+155.*core],alpha)
        })
    }
}
fn add_gaussian(energy:&mut [f32;ECHO_SAMPLES],pos:f32,sigma:f32,gain:f32){
    let n=(ECHO_SAMPLES-1) as f32;
    let lo=((pos-4.*sigma)*n).floor().clamp(0.,n) as usize;
    let hi=((pos+4.*sigma)*n).ceil().clamp(0.,n) as usize;
    for (i,e) in energy.iter_mut().enumerate().take(hi+1).skip(lo){
        let d=i as f32/n;
        *e+=(-0.5*((d-pos)/sigma).powi(2)).exp()*gain;
    }
}
pub fn raster_polar(pixels:&mut [u8],w:usize,h:usize,radius:f32,thickness:f32,
                    progress:f32,ink:&EchoInk){
    raster_edge(pixels,w,h,radius,thickness,progress,|d|{
        let i=d.abs().clamp(0.0,1.0)*(ECHO_SAMPLES-1) as f32;
        let a=i.floor() as usize;
        let b=(a+1).min(ECHO_SAMPLES-1);
        let f=i-a as f32;
        (std::array::from_fn(|c|ink[a].0[c]+(ink[b].0[c]-ink[a].0[c])*f),
         ink[a].1+(ink[b].1-ink[a].1)*f)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn transitions_and_reversal() {
        let mut s=Transition::default();
        s.step(true,0.0); s.step(true,0.3);
        assert!((s.progress-0.5).abs()<1e-5);
        let before=s.progress; let width=s.width;
        s.step(false,0.01); assert_eq!(s.progress,before); assert_eq!(s.width,width);
        s.step(false,EXIT); assert_eq!(s.progress,0.0); assert_eq!(s.width,0.0);
        s.step(true,0.0); s.step(true,ENTER); assert_eq!(s.progress,1.0);
    }
    #[test] fn collapse_and_envelope() {
        let mut s=Transition::default();
        s.step(true,0.0); s.step(true,ENTER);
        s.step(false,0.0); s.step(false,EXIT-COLLAPSE);
        assert_eq!(s.width,1.0);
        s.step(false,COLLAPSE/2.0); assert!(s.width>0.0 && s.width<1.0);
        assert!((envelope(0.,1.,ATTACK)-0.63212).abs()<1e-4);
        assert!((envelope(1.,0.,DECAY)-0.36788).abs()<1e-4);
        assert_eq!(rainbow(0.),rainbow(1.));
    }
    #[test] fn geometry_and_alpha() {
        let mut buf=vec![0;200*40*4];
        for r in [0.,1.,11.,32.] {
            raster(&mut buf,200,40,r,3.,1.,0.,0.,0.);
            assert!(buf[(100*4)+3]>0);
            assert_eq!(buf[(39*200+100)*4+3],0);
            assert!(buf.chunks_exact(4).all(|p|p[..3].iter().all(|&c|c<=p[3])));
            if r>3. {assert_eq!(buf[3],0);}
        }
        raster(&mut buf,200,40,32.,1.,0.1,0.,0.,0.);
        assert_eq!(buf[3],0); assert!(buf[100*4+3]>0);
        raster(&mut buf,200,40,32.,1.,0.,0.,0.,0.);
        assert!(buf.iter().all(|&p|p==0));
    }
    #[test] fn polar_silence_and_real_onsets() {
        let mut e=PolarEcho::default();
        for _ in 0..200 {e.step(0.0,0.01,true,0.9);}
        assert!(e.waves.is_empty());
        for _ in 0..8 {e.step(0.35,0.01,true,0.9);}
        assert_eq!(e.waves.len(),1);
        let ink=e.ink(0.75,0.9);
        assert!(ink.iter().any(|v|v.1>0.5));
        for _ in 0..200 {e.step(0.35,0.01,true,0.9);}
        assert!(e.waves.len()<=1); // a steady tone is not a repeated synthetic beat
        for _ in 0..250 {e.step(0.,0.01,true,0.9);}
        assert!(e.ink(0.75,0.9).iter().all(|v|v.1==0.0));
        for _ in 0..8 {e.step(0.55,0.01,true,0.9);}
        assert_eq!(e.waves.len(),1);
        assert!(e.ink(0.75,0.0).iter().all(|v|v.1==0.0));
    }
    #[test] fn polar_is_symmetric_with_transparent_gaps() {
        let mut e=PolarEcho::default();
        e.waves.push(Echo{age:0.44,amplitude:1.0});
        let ink=e.ink(0.75,1.0);
        let mut pixels=vec![0;400*40*4];
        raster_polar(&mut pixels,400,40,32.0,3.0,1.0,&ink);
        assert!(pixels.chunks_exact(4).any(|p|p[3]>200));
        assert_eq!(pixels[3],0);
        for y in 0..40 {for x in 0..200 {
            let a=(y*400+x)*4;let b=(y*400+399-x)*4;
            assert_eq!(&pixels[a..a+4],&pixels[b..b+4]);
        }}
        assert!(pixels.chunks_exact(4).all(|p|p[..3].iter().all(|&c|c<=p[3])));
        let hard=e.ink(0.0,1.0);
        assert!(ink.iter().filter(|v|v.1>0.05).count()>hard.iter().filter(|v|v.1>0.05).count());
    }

    #[test] fn frequency_bank_separates_six_bands(){
        for rate in [44100.,48000.,96000.] {
            let k=BandFilter::coefficients(rate);
            for (expected,hz) in [38.,122.,355.,1000.,3000.,8500.].into_iter().enumerate(){
                let mut f=BandFilter::default();
                let mut energy=[0.;BAND_COUNT];
                let count=(rate*0.30) as usize;
                for i in 0..count {
                    let v=(std::f32::consts::TAU*hz*i as f32/rate).sin();
                    let band=f.sample(v,&k);
                    if i>=count/3 {for j in 0..BAND_COUNT {energy[j]+=band[j]*band[j];}}
                }
                assert!(energy.iter().enumerate().all(|(i,e)|i==expected||energy[expected]>*e),
                    "rate {rate}, frequency {hz}, energy {energy:?}");
            }
        }
    }
    #[test] fn quiet_vocal_and_treble_survive_loud_bass_in_capture(){
        let rate=48000.;
        let k=BandFilter::coefficients(rate);
        let measure=|mixed:bool|{
            let mut f=BandFilter::default();
            let mut power=[0.;BAND_COUNT];
            for i in 0..14400 {
                let t=std::f32::consts::TAU*i as f32/rate;
                let mut value=0.45*(122.*t).sin();
                if mixed{value+=0.025*(1000.*t).sin()+0.008*(8500.*t).sin();}
                let bands=f.sample(value,&k);
                if i>=4800 {for j in 0..BAND_COUNT {power[j]+=bands[j]*bands[j];}}
            }
            power.map(|p|(p/9600.).sqrt())
        };
        let bass=measure(false);
        let mixed=measure(true);
        assert!(bass[1]>0.28);
        assert!(bass[3]<0.0007 && bass[5]<0.0001);
        assert!(mixed[3]>0.012 && mixed[5]>0.004);
        assert!((mixed[1]-bass[1]).abs()<0.002);
    }
    #[test] fn quiet_high_band_stays_visible_under_bass(){
        let mut r=Resonance::default();
        // Bass much louder in RMS than the vocal and treble.
        let levels=[0.,0.35,0.,0.012,0.,0.006];
        for _ in 0..27 {r.step(levels,1./60.,true);}
        let mut bass_only=[0.;BAND_COUNT];bass_only[1]=0.8;
        let mut full=bass_only;full[3]=0.9;full[5]=0.75;
        let bass=r.ink(0.75,1.,bass_only,None,0.8);
        let music=r.ink(0.75,1.,full,None,0.8);
        assert!(bass.iter().any(|v|v.1>0.4));
        assert!(music.iter().zip(bass.iter()).any(|(m,b)|m.1>b.1+0.05));
        for band in [3,5] {
            let mut mix=[0.;BAND_COUNT];mix[band]=1.;
            let strong=r.ink(0.75,1.,mix,None,0.8);
            assert!(strong.iter().any(|v|v.1>0.15));
            mix[band]=0.2;
            let weak=r.ink(0.75,1.,mix,None,0.8);
            assert!(strong.iter().zip(weak.iter()).any(|(a,b)|a.1>b.1+0.08));
            mix[band]=0.;
            assert!(r.ink(0.75,1.,mix,None,0.8).iter().all(|v|v.1==0.));
        }
    }
    #[test] fn sustained_vocals_move_and_silence_recedes(){
        let mut r=Resonance::default();
        let mix=BAND_DEFAULTS.map(|v|f32::from(v)/100.);
        for _ in 0..210 {r.step([0.,0.,0.012,0.025,0.004,0.],1./60.,true);}
        let a=r.ink(0.75,1.,mix,None,0.8);
        for _ in 0..18 {r.step([0.,0.,0.012,0.025,0.004,0.],1./60.,true);}
        let b=r.ink(0.75,1.,mix,None,0.8);
        assert!(a.iter().any(|v|v.1>0.15));
        assert!(a.iter().zip(b.iter()).any(|(x,y)|(x.1-y.1).abs()>0.03));
        assert!(r.bands.iter().all(|b|b.detector.waves.is_empty()));
        for _ in 0..360 {r.step([0.;BAND_COUNT],1./60.,true);}
        assert!(r.ink(0.75,1.,mix,None,0.8).iter().all(|v|v.1==0.));
        assert!(r.ink(0.75,0.,mix,None,0.8).iter().all(|v|v.1==0.));
    }
    #[test] fn corner_resonance_arrival_fade_and_zero_radius(){
        let span=corner_span(1920,32.,3.).unwrap();
        assert!(span.center<1.0 && span.center>0.9);
        assert!(corner_span(1920,0.,3.).is_none());
        let mut r=Resonance::default();
        r.bands[1].detector.waves.push(Echo{age:span.center/1.23+0.18,amplitude:1.0});
        let silent=r.ink(0.75,1.,[0.;BAND_COUNT],Some(span),0.8);
        assert!(silent.iter().all(|v|v.1==0.));
        let mix=[0.,0.8,0.,0.,0.,0.];
        let plain=r.ink(0.75,1.,mix,Some(span),0.);
        let emphasized=r.ink(0.75,1.,mix,Some(span),0.8);
        let index=(span.center*(ECHO_SAMPLES-1) as f32).round() as usize;
        assert!(emphasized[index].1>plain[index].1);
        assert_eq!(emphasized[ECHO_SAMPLES-1].1,0.);
        let mut empty=Resonance::default();
        for _ in 0..200 {empty.step([0.;BAND_COUNT],0.01,true);}
        assert!(empty.ink(0.75,1.,mix,Some(span),0.8).iter().all(|v|v.1==0.));
    }

}
