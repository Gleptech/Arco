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

// Lightweight three-band filter bank. Each channel has independent filter
// history; the render worker publishes only normalized RMS energy, not PCM.
#[derive(Clone,Copy,Default)]
pub struct BandFilter {low:f32,upper:f32}
impl BandFilter {
    pub fn coefficients(rate:f32)->[f32;2] {
        [150.0f32,2500.0].map(|hz|1.0-(-std::f32::consts::TAU*hz.min(rate*0.45)/rate).exp())
    }
    pub fn sample(&mut self,value:f32,k:[f32;2])->[f32;3] {
        self.low+=k[0]*(value-self.low);
        self.upper+=k[1]*(value-self.upper);
        [self.low,self.upper-self.low,value-self.upper]
    }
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
// Each musical band owns a separate onset detector. Nothing is generated
// on a metronome: the moving pulses originate only from live audio energy.
#[derive(Default)]
pub struct Resonance {
    bands:[PolarEcho;3],
}
impl Resonance {
    pub fn clear(&mut self){*self=Self::default();}
    pub fn step(&mut self,levels:[f32;3],dt:f32,playing:bool,sensitivity:f32,mix:[f32;3]){
        for i in 0..3 {
            self.bands[i].step(levels[i],dt,playing && mix[i]>0.,sensitivity*mix[i]);
        }
    }
    pub fn ink(&self,softness:f32,sensitivity:f32,mix:[f32;3],corner:Option<CornerSpan>,emphasis:f32)->EchoInk {
        let mut energy=[0.0f32;ECHO_SAMPLES];
        let softness=softness.clamp(0.,1.);
        let emphasis=emphasis.clamp(0.,1.);
        for (band,detector) in self.bands.iter().enumerate(){
            let weight=mix[band].clamp(0.,1.)*[1.0,0.74,0.46][band];
            if weight==0.0{continue}
            for pulse in &detector.waves {
                let speed=(0.88+pulse.amplitude*0.35)*[1.0,1.05,1.24][band];
                for k in 0..[1,3,2][band] {
                    let age=pulse.age-k as f32*[0.13,0.11,0.065][band];
                    if !(0.0..2.2).contains(&age){continue}
                    let pos=age*speed;
                    let sigma=(0.025+softness*0.075)*[1.0,0.65,0.33][band]+k as f32*0.012;
                    let attack=(age/(if band==2{0.025}else{ATTACK})).clamp(0.,1.);
                    let gain=(-age*[1.1,1.4,2.9][band]).exp()*attack*pulse.amplitude*0.63f32.powi(k)*weight;
                    add_gaussian(&mut energy,pos,sigma,gain);
                }
                if let Some(c)=corner {
                    // Brief energy pooling exactly at the current curve,
                    // gated by the actual pulse's arrival, not a static arc.
                    let age=pulse.age-c.center/speed;
                    if age>=0.0 && emphasis>0.0 {
                        let attack=(age/0.045).clamp(0.,1.);
                        let gain=attack*(-age*4.0).exp()*pulse.amplitude*weight*emphasis*[1.4,0.95,0.55][band];
                        add_gaussian(&mut energy,c.center,(c.length*0.55).max(0.009),gain);
                    }
                }
            }
        }
        std::array::from_fn(|i|{
            let d=i as f32/(ECHO_SAMPLES-1) as f32;
            let e=(energy[i]*sensitivity.clamp(0.,1.)*2.7).clamp(0.,1.);
            // Dissolve down the last part of each rounded corner only.
            let end=if let Some(c)=corner {
                let f=((1.0-d)/(c.length*0.65).max(0.001)).clamp(0.,1.);
                f*f*(3.0-2.0*f)
            }else{1.0};
            let alpha=if e<0.004{0.0}else{e.powf(0.85)*end};
            let core=e.powf(0.75);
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

    #[test] fn frequency_bank_separates_three_bands(){
        let rate=48000.;
        let k=BandFilter::coefficients(rate);
        for (expected,hz) in [60.,800.,8000.].into_iter().enumerate(){
            let mut f=BandFilter::default();
            let mut energy=[0.;3];
            for i in 0..4800 {
                let v=(std::f32::consts::TAU*hz*i as f32/rate).sin();
                let band=f.sample(v,k);
                if i>=1000 {for j in 0..3 {energy[j]+=band[j]*band[j];}}
            }
            assert!(energy.iter().enumerate().all(|(i,e)|i==expected||energy[expected]>*e));
        }
    }
    #[test] fn corner_resonance_arrival_fade_and_zero_radius(){
        let span=corner_span(1920,32.,3.).unwrap();
        assert!(span.center<1.0 && span.center>0.9);
        assert!(corner_span(1920,0.,3.).is_none());
        let mut r=Resonance::default();
        // Inject an existing onset into the pure visual engine for geometry testing.
        r.bands[0].waves.push(Echo{age:span.center/1.23+0.18,amplitude:1.0});
        let silent=r.ink(0.75,1.,[0.;3],Some(span),0.8);
        assert!(silent.iter().all(|v|v.1==0.));
        let plain=r.ink(0.75,1.,[0.8,0.,0.],Some(span),0.);
        let emphasized=r.ink(0.75,1.,[0.8,0.,0.],Some(span),0.8);
        let index=(span.center*(ECHO_SAMPLES-1) as f32).round() as usize;
        assert!(emphasized[index].1>plain[index].1);
        assert_eq!(emphasized[ECHO_SAMPLES-1].1,0.);
        let mut empty=Resonance::default();
        for _ in 0..200 {empty.step([0.;3],0.01,true,1.,[0.8,0.65,0.5]);}
        assert!(empty.ink(0.75,1.,[0.8,0.65,0.5],Some(span),0.8).iter().all(|v|v.1==0.));
    }

}
