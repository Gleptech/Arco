// Port of the user-supplied macOS HarmonicAudio.swift and HarmonicAscent.swift.
// Scalar DSP and visual kernel only; platform audio/window glue is elsewhere.
use std::f64::consts::PI;
use std::time::Instant;

fn unit(v: f64) -> f64 { v.clamp(0.0, 1.0) }
fn ease(v: f64) -> f64 { let t=unit(v); t*t*(3.0-2.0*t) }
// Palette-only chroma control. Neutral 100 preserves the original colors
// bit for bit; opacity, motion, and the premultiplied alpha field are unchanged.
fn saturate(rgb:[f32;3],amount:u8)->[f32;3]{
    if amount==100{return rgb}
    let gray=rgb[0]*0.2126+rgb[1]*0.7152+rgb[2]*0.0722;
    let gain=amount.min(200) as f32/100.0;
    rgb.map(|c|(gray+(c-gray)*gain).clamp(0.0,1.0))
}
fn approach(old:f64,target:f64,dt:f64,tau:f64)->f64 { old+(target-old)*(1.0-(-dt/tau).exp()) }

#[derive(Clone,Copy,Default,Debug)]
pub struct Energy { pub bass:f64,pub mid:f64,pub treble:f64,pub rms:f64 }
impl Energy {
    pub fn add(&mut self,other:Self) {
        self.bass+=other.bass;self.mid+=other.mid;self.treble+=other.treble;self.rms+=other.rms;
    }
    pub fn rms(self,n:f64)->Self { Self{bass:(self.bass/n).sqrt(),mid:(self.mid/n).sqrt(),
        treble:(self.treble/n).sqrt(),rms:(self.rms/n).sqrt()} }
}
#[derive(Clone,Copy)]
struct Biquad { b0:f64,b1:f64,b2:f64,a1:f64,a2:f64,z1:f64,z2:f64 }
impl Biquad {
    fn new(rate:f64,cutoff:f64,high:bool)->Self {
        let w=2.0*PI*cutoff.max(10.0).min(rate*0.45)/rate;
        let c=w.cos();let alpha=w.sin()/(2.0*0.5_f64.sqrt());let inv=1.0/(1.0+alpha);
        let b=if high{(1.0+c)*0.5}else{(1.0-c)*0.5};
        Self{b0:b*inv,b1:if high{-2.0*b*inv}else{2.0*b*inv},b2:b*inv,
            a1:-2.0*c*inv,a2:(1.0-alpha)*inv,z1:0.0,z2:0.0}
    }
    fn process(&mut self,x:f64)->f64 {
        let y=self.b0*x+self.z1;self.z1=self.b1*x-self.a1*y+self.z2;self.z2=self.b2*x-self.a2*y;y
    }
}
#[derive(Clone,Copy)]
struct Filter { high:Biquad,low:Biquad }
impl Filter {
    fn new(rate:f64,lower:f64,upper:f64)->Self {Self{high:Biquad::new(rate,lower,true),low:Biquad::new(rate,upper,false)}}
    fn process(&mut self,x:f64)->f64 {let y=self.high.process(x);self.low.process(y)}
}
#[derive(Clone,Copy)]
pub struct Channel {bass:Filter,mid:Filter,treble:Filter}
impl Channel {
    pub fn new(rate:f64)->Self {Self{bass:Filter::new(rate,30.0,180.0),mid:Filter::new(rate,180.0,2500.0),treble:Filter::new(rate,2500.0,12000.0)}}
    pub fn process(&mut self,x:f64)->Energy {
        let x=if x.is_finite(){x.clamp(-4.0,4.0)}else{0.0};
        let b=self.bass.process(x);let m=self.mid.process(x);let h=self.treble.process(x);
        Energy{bass:b*b,mid:m*m,treble:h*h,rms:x*x}
    }
}
#[derive(Clone,Copy,Debug,Default)]
pub struct Reading {pub bass:f64,pub mid:f64,pub treble:f64,pub rms:f64,pub serial:u64,pub impact:f64,
    pub adaptive_bass:f64,pub adaptive_serial:u64,pub adaptive_impact:f64,
    pub bass_hit_serial:u64,pub bass_hit_impact:f64,pub bass_hit_confidence:f64,pub bass_hit_drop:bool,
    pub accent_serial:[u64;2],pub accent_impact:[f64;2],
    pub surge_serial:u64,pub surge_impact:f64,pub surge_confidence:f64,pub timestamp:Option<Instant>}
impl Reading {pub fn active(self)->bool{self.timestamp.is_some_and(|t|t.elapsed().as_secs_f64()<0.30)&&self.rms>0.0008}}
// The continuous adaptive envelope and the visual onset detector are deliberately
// separate. A sustained low note may animate the steady glow but does not
// repeatedly launch the discrete awakening crest.
const HIT_INTERVAL:f64=0.22;
#[derive(Debug)]
struct BassDetector{armed:bool,peak:f64,release:f64,last:f64}
impl Default for BassDetector{fn default()->Self{Self{armed:true,peak:0.0,release:0.0,last:-10.0}}}
impl BassDetector{
    fn detect(&mut self,energy:Energy,baseline:f64,previous:f64,adaptive:f64,dt:f64,now:f64)->Option<(f64,f64)>{
        let raw=if energy.rms>0.0008&&energy.bass.is_finite(){energy.bass.max(0.0)}else{0.0};
        // Rearm only after a real trough, not small changes in a sustained
        // note. A notably stronger transient can still interrupt a held note.
        let stronger=!self.armed&&raw>self.peak*1.45;
        if !self.armed{
            if raw<=self.peak*0.76{
                self.release+=dt;
                if self.release>=0.035{self.armed=true;self.peak=0.0;self.release=0.0;}
            }else{self.release=0.0;}
        }
        let ratio=raw/energy.rms.max(raw).max(0.0008);
        let power=raw*raw;
        let share=power/(power+energy.mid.powi(2)+energy.treble.powi(2)).max(0.000000001);
        let spectral=unit((ratio-0.18)/0.52)*0.65+unit((share-0.10)/0.65)*0.35;
        let rise=raw/previous.max(0.0007);
        let relative=raw/baseline.max(0.0007);
        let novelty=0.65*unit((relative-1.18)/1.25)+0.35*unit((rise-1.08)/0.65);
        let confidence=unit(0.70*spectral+0.30*novelty);
        // Absolute floor, genuine low-band energy and onset contrast prevent
        // normalization of near-zero bass leakage into a powerful hit.
        if raw>=0.0008&&ratio>=0.20&&share>=0.09&&raw>baseline*1.20&&rise>1.08
            &&confidence>=0.30&&(self.armed||stronger)&&now-self.last>=HIT_INTERVAL{
            self.armed=false;self.peak=raw;self.release=0.0;self.last=now;
            // Preserve the original adaptive impact shaping; confidence
            // decides whether to launch, not how fast the crest travels.
            let impact=(0.78*adaptive+0.22*unit((raw/baseline.max(0.00035)-1.0)/2.0)).clamp(0.10,1.0);
            return Some((confidence,impact));
        }
        if !self.armed{self.peak=self.peak.max(raw);}
        None
    }
}
// A drop is a special onset following an actual bass-light musical break,
 // not silence or a regular rhythmic trough. This is a signal heuristic,
 // not a claim to identify song structure or instruments.
const DROP_COOLDOWN:f64=12.0;
struct DropDetector{quiet:f64,active:f64,last:f64}
impl Default for DropDetector{
    fn default()->Self{Self{quiet:0.0,active:0.0,last:-100.0}}
}
impl DropDetector{
    fn observe(&mut self,energy:Energy,hit:Option<(f64,f64)>,baseline:f64,peak:f64,typical:f64,dt:f64,now:f64)->bool{
        let rms=energy.rms;let raw=energy.bass.max(0.0);
        let music=rms>=0.003&&rms.is_finite();
        self.active=(self.active+dt*if music{1.0}else{-3.0}).clamp(0.0,20.0);
        let ratio=raw/rms.max(raw).max(0.0008);
        let power=raw*raw;
        let share=power/(power+energy.mid.powi(2)+energy.treble.powi(2)).max(0.000000001);
        let context=typical.max(peak*0.80).max(0.006);
        let strong_ratio=if self.quiet>=2.0{0.85}else{1.25};
        let drop=music&&self.active>=3.0&&self.quiet>=1.15&&now-self.last>=DROP_COOLDOWN
            &&hit.is_some_and(|(confidence,impact)|confidence>=0.78&&impact>=0.70)
            &&ratio>=0.55&&share>=0.50&&raw>=0.009
            &&raw>=context*strong_ratio&&raw>=baseline.max(0.003)*2.0;
        if drop{self.last=now;self.quiet=0.0;}
        else if music&&ratio<=0.30&&raw<=(peak*0.35).max(0.008){
            self.quiet=(self.quiet+dt).min(8.0);
        }else if music&&hit.is_some()&&ratio>=0.45&&share>=0.40{
            // Previously verified: ordinary kick gaps cannot accumulate as a drop break.
            self.quiet=0.0;
        }else if music{self.quiet=(self.quiet-dt*8.0).max(0.0);}
        else{self.quiet=0.0;}
        drop
    }
}

// Exceptional bass is measured against recent actual peaks, not the
// auto-normalized impact (which can saturate on ordinary kicks). A short
// probe captures the peak after a real onset before comparing it with the
// pre-onset musical context. Stable repeated kicks cannot pass this gate.
#[derive(Default)]
struct SurgeDetector{recent_peak:f64,typical_hit:f64,active_time:f64,pending:Option<SurgeProbe>}
struct SurgeProbe{birth:f64,reference:f64,typical:f64,baseline:f64,previous:f64,peak:f64,confidence:f64,warmed:bool}
impl SurgeDetector{
    fn observe(&mut self,energy:Energy,hit:Option<(f64,f64)>,baseline:f64,previous:f64,dt:f64,now:f64)->Option<(f64,f64)>{
        let active=energy.rms>0.0008&&energy.rms.is_finite();
        let raw=if active&&energy.bass.is_finite(){energy.bass.max(0.0)}else{0.0};
        self.active_time=(self.active_time+dt*if active{1.0}else{-2.0}).clamp(0.0,20.0);
        self.typical_hit*=(-dt/20.0).exp();
        if let Some((confidence,_))=hit{
            self.pending=Some(SurgeProbe{birth:now,reference:self.recent_peak,typical:self.typical_hit,
                baseline,previous,peak:0.0,confidence,warmed:self.active_time>=3.0});
        }
        let mut result=None;
        if let Some(p)=self.pending.as_mut(){
            let age=now-p.birth;
            let power=raw*raw;
            let share=power/(power+energy.mid.powi(2)+energy.treble.powi(2)).max(0.000000001);
            let ratio=raw/energy.rms.max(raw).max(0.0008);
            if age<=0.13&&ratio>=0.50&&share>=0.45{p.peak=p.peak.max(raw);}
            if age>=0.075{
                let p=self.pending.take().unwrap();
                if age<=0.30&&active&&p.warmed&&p.confidence>=0.78&&p.peak>=0.009
                    &&p.peak>p.reference.max(0.004)*1.23&&p.peak>p.typical.max(0.004)*1.55
                    &&p.peak>p.baseline.max(0.003)*1.70&&p.peak>p.previous.max(0.003)*1.35{
                    let extra=unit((p.peak/p.reference.max(0.004)-1.23)/1.5);
                    result=Some((p.confidence,0.78+0.22*extra));
                }
                if p.peak>0.0{
                    self.typical_hit=if self.typical_hit<0.0008{p.peak}else{self.typical_hit*0.80+p.peak*0.20};
                }
            }
        }
        self.recent_peak=raw.max(self.recent_peak*(-dt/9.0).exp());
        result
    }
}

// Mid and high accents are independent of the stricter bass gate. Use raw
// band transients rather than a periodic animation or the bass reference.
struct AccentDetector{baseline:f64,previous:f64,peak:f64,armed:bool,last:f64}
impl Default for AccentDetector{
    fn default()->Self{Self{baseline:0.0,previous:0.0,peak:0.0,armed:true,last:-10.0}}
}
impl AccentDetector{
    fn detect(&mut self,raw:f64,rms:f64,high:bool,dt:f64,now:f64)->Option<f64>{
        let raw=if rms>0.0008&&raw.is_finite(){raw.max(0.0)}else{0.0};
        let floor=if high{0.0012}else{0.0025};
        let interval=if high{0.065}else{0.12};
        let ratio=if high{0.08}else{0.13};
        if raw<=self.peak*0.82{self.armed=true;self.peak=0.0;}
        let rise=raw/self.previous.max(floor*0.5);
        let novelty=raw/self.baseline.max(floor*0.5);
        let mut impact=None;
        if raw>=floor&&raw>=rms*ratio&&rise>=1.10&&novelty>=1.14
            &&now-self.last>=interval&&(self.armed||raw>self.peak*1.30){
            self.peak=raw;self.armed=false;self.last=now;
            impact=Some(unit(0.65*normalized(raw,if high{-60.0}else{-56.0},if high{-17.0}else{-15.0})
                +0.35*unit((novelty-1.14)/1.5)));
        }
        if !self.armed{self.peak=self.peak.max(raw);}
        self.previous=raw;self.baseline=approach(self.baseline,raw,dt,if high{0.32}else{0.55});
        impact
    }
}
pub struct Meter {pub reading:Reading,baseline:f64,previous:f64,last_onset:f64,reference:f64,last_adaptive:f64,bass_detector:BassDetector,accent_detectors:[AccentDetector;2],surge_detector:SurgeDetector,drop_detector:DropDetector}
impl Default for Meter {fn default()->Self {Self{reading:Reading::default(),baseline:0.0,previous:0.0,last_onset:-10.0,reference:0.003,last_adaptive:-10.0,bass_detector:BassDetector::default(),accent_detectors:Default::default(),surge_detector:SurgeDetector::default(),drop_detector:DropDetector::default()}}}
fn normalized(rms:f64,floor:f64,ceiling:f64)->f64 {
    if !rms.is_finite()||rms<=0.0{return 0.0} unit((20.0*rms.max(0.0000001).log10()-floor)/(ceiling-floor))
}
fn envelope(old:f64,target:f64,dt:f64)->f64 {approach(old,target,dt,if target>old{0.040}else{0.185})}
impl Meter {
    pub fn update(&mut self,energy:Energy,duration:f64,now:f64) {
        let dt=duration.clamp(0.001,0.25);let gate=energy.rms>0.0008;
        let b=if gate{normalized(energy.bass,-53.0,-14.0)}else{0.0};
        let m=if gate{normalized(energy.mid,-56.0,-15.0)}else{0.0};
        let h=if gate{normalized(energy.treble,-60.0,-17.0)}else{0.0};
        let raw=if gate{energy.bass}else{0.0};
        if raw>0.0025_f64.max(self.baseline*1.22).max(self.previous*1.045)&&now-self.last_onset>=0.13 {
            self.reading.serial=self.reading.serial.wrapping_add(1);
            let relative=raw/self.baseline.max(0.0025);
            let boost=((relative-1.15)*0.16).clamp(0.0,0.25);
            self.reading.impact=(b*1.10+0.10+boost).clamp(0.12,1.0);self.last_onset=now;
        }
        self.reference=0.003_f64.max(raw).max(self.reference*(-dt/6.0).exp());
        let relative=(raw/self.reference).sqrt().min(1.0);
        let adaptive=if gate{0.64*relative+0.36*b}else{0.0};
        self.reading.adaptive_bass=envelope(self.reading.adaptive_bass,adaptive,dt);
        if raw>0.00035_f64.max(self.baseline*1.18).max(self.previous*1.055)&&now-self.last_adaptive>=0.13{
            let novelty=unit((raw/self.baseline.max(0.00035)-1.0)/2.0);
            self.reading.adaptive_impact=(0.78*adaptive+0.22*novelty).clamp(0.10,1.0);
            self.reading.adaptive_serial=self.reading.adaptive_serial.wrapping_add(1);self.last_adaptive=now;
        }
        let bass_candidate=self.bass_detector.detect(energy,self.baseline,self.previous,adaptive,dt,now);
        let drop=self.drop_detector.observe(energy,bass_candidate,self.baseline,
            self.surge_detector.recent_peak,self.surge_detector.typical_hit,dt,now);
        if let Some((confidence,impact))=bass_candidate{
            self.reading.bass_hit_serial=self.reading.bass_hit_serial.wrapping_add(1);
            self.reading.bass_hit_confidence=confidence;self.reading.bass_hit_impact=impact;self.reading.bass_hit_drop=drop;
        }
        if let Some((confidence,impact))=self.surge_detector.observe(energy,if drop{None}else{bass_candidate},self.baseline,self.previous,dt,now){
            self.reading.surge_serial=self.reading.surge_serial.wrapping_add(1);
            self.reading.surge_confidence=confidence;self.reading.surge_impact=impact;
        }
        for (i,band) in [energy.mid,energy.treble].into_iter().enumerate(){
            if let Some(impact)=self.accent_detectors[i].detect(band,energy.rms,i==1,dt,now){
                self.reading.accent_serial[i]=self.reading.accent_serial[i].wrapping_add(1);
                self.reading.accent_impact[i]=impact;
            }
        }
        self.baseline=approach(self.baseline,raw,dt,0.60);self.previous=raw;
        self.reading.bass=envelope(self.reading.bass,b,dt);self.reading.mid=envelope(self.reading.mid,m,dt);
        self.reading.treble=envelope(self.reading.treble,h,dt);self.reading.rms=energy.rms;
        self.reading.timestamp=Some(Instant::now());
    }
}

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub struct Settings {pub top:bool,pub inset:u8,pub bloom:u8,pub travel:u8,pub intensity:u8,
    pub profile:u8,pub responsiveness:u8,pub side_reach:u8,pub diffusion:u8,pub bass_awakening:bool,pub edge_dissolve:u8,pub bass_threshold:u8,pub saturation:u8,
    pub trail_resonance:bool,pub trail_bass:u8,pub trail_high:u8,pub silk_undulation:bool}
impl Default for Settings {fn default()->Self{Self{top:false,inset:2,bloom:7,travel:2,intensity:40,profile:1,responsiveness:45,side_reach:75,diffusion:65,bass_awakening:true,edge_dissolve:75,bass_threshold:60,saturation:100,trail_resonance:false,trail_bass:52,trail_high:42,silk_undulation:false}}}
impl Settings {
    fn gain(self)->f64{[0.78,1.0,1.18][self.profile.min(2) as usize]}
    fn brightness(self)->f64{[0.68,0.86,1.0][self.profile.min(2) as usize]}
}
#[derive(Clone,Copy)]
struct Across{front:f64,width:f64,opacity:f64}
impl Across{
    fn value(self,position:f64)->f64{
        let lobe=|d:f64|(1.0-(d/self.width).powi(2)).max(0.0).powi(3);
        let a=lobe(position-self.front);let b=lobe(position+self.front);
        self.opacity*(a+b-a*b)
    }
}
#[derive(Clone,Copy)]
struct Pulse{birth:f64,impact:f64}
impl Pulse{
    fn reach(self)->f64{(0.12+self.impact*0.94).clamp(0.2,1.0)}
    fn duration(self)->f64{0.36+self.reach()*0.50}
    fn across_travel(self)->f64{0.40+self.reach()*0.36}
    fn lifetime(self)->f64{self.duration().max(self.across_travel()+0.29)}
    fn across(self,now:f64)->Option<Across>{
        let elapsed=now-self.birth;let travel=self.across_travel();let duration=travel+0.29;
        if elapsed<0.0||elapsed>=duration{return None}
        let reach=self.reach();let progress=ease((elapsed-0.035)/(travel+0.075));
        Some(Across{front:reach*(1.0+0.08*reach)*progress,width:0.065+(0.04+0.05*reach)*progress,
            opacity:self.impact*ease(elapsed/0.065)*ease((duration-elapsed)/0.29)})
    }
    fn value(self,position:f64,now:f64)->f64{
        let elapsed=now-self.birth;let duration=self.duration();let reach=self.reach();
        if elapsed<0.0||elapsed>=duration||position<0.0||position>reach{return 0.0}
        let phase=(elapsed/(duration*0.78)).min(1.0);
        let front=reach*(1.0-(1.0-phase).powf(1.7));let d=front-position;
        let width=reach*(if d>=0.0{0.30}else{0.055});
        (-(d/width.max(0.008)).powi(2)).exp()*self.impact*(elapsed/0.045).min(1.0)*((duration-elapsed)/0.16).min(1.0)
    }
}
struct Wave{impact:f64,age:f64,front:f64,velocity:f64,impulse:f64,width:f64,opacity:f64,boost:f64}
impl Wave{
    fn new(impact:f64,drive:f64)->Self{Self{impact,age:0.0,front:0.0,velocity:0.0,impulse:drive*68.0,width:0.055,opacity:0.0,boost:0.0}}
    fn advance(&mut self,dt:f64,sustain:f64,cadence:f64,diffusion:f64){
        self.age+=dt;let drag=1.75+0.52*ease((self.front-0.82)/0.6)+0.68*cadence-0.30*sustain;
        let launch=self.impulse*(-self.age/0.09).exp();
        self.velocity=(self.velocity+(launch+self.boost)*dt)*(-drag*dt).exp();self.boost*=(-dt/0.13).exp();
        self.front+=self.velocity*dt;self.width+=dt*(0.055+0.17*diffusion)*(-self.age/1.1).exp();
        let attack=ease(self.age/0.085);let release=(-self.age/(0.40+0.53*self.impact+0.12*sustain)).exp();
        let dilution=(0.055/self.width.max(0.055)).sqrt();
        self.opacity=self.impact*attack*release*(0.60+0.40*dilution)*ease((3.0-self.age)/0.38);
    }
}
#[derive(Default)]
struct Intelligence{waves:Vec<Wave>,sustain:f64,cadence:f64,time_since_hit:Option<f64>}
impl Intelligence{
    fn advance(&mut self,dt:f64,bass:f64,hit:Option<f64>,settings:Settings,reduced:bool){
        let target=unit(bass);
        self.sustain=approach(self.sustain,target,dt,if target>self.sustain{0.22}else{0.28});
        let since=self.time_since_hit.unwrap_or(10.0)+dt;self.time_since_hit=Some(since);
        if let Some(impact)=hit {
            let density=1.0-ease((since-0.13)/0.65);self.cadence+=(density-self.cadence)*0.42;self.time_since_hit=Some(0.0);
            if !reduced{
                let strength=unit(impact*settings.gain()*(0.76+0.52*settings.responsiveness as f64/100.0));
                if strength>0.0 {
                    for w in self.waves.iter_mut().filter(|w|w.front<0.36){
                        w.boost+=3.6*strength*(1.0-ease(w.front/0.36));
                    }
                    self.waves.push(Wave::new(strength,strength.powf(1.38)*(1.0-0.16*self.cadence)));
                }
            }
        }
        self.cadence*=(-dt/1.1).exp();
        if reduced {self.waves.clear();return}
        let steps=(dt*120.0).ceil().max(1.0) as usize;
        for _ in 0..steps{for w in &mut self.waves{w.advance(dt/steps as f64,self.sustain,self.cadence,settings.diffusion as f64/100.0);}}
        self.waves.retain(|w|w.age<3.0);
    }
}

// Coordinates are logical points (Windows DIP). The Windows compositor
// samples this field at actual backing pixels, using premultiplied BGRA.
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Geometry {pub width:f64,pub height:f64,pub radius:f64,pub inset:f64,pub bloom:f64,pub top:bool,pub far:f64,pub softness:f64,pub corner_fill:bool}
#[derive(Clone,Copy,Default)]
pub struct Pixel {index:usize,fraction:f32,opacity:f32,bleed:f32,
    loop_along:f32,loop_opacity:f32,loop_bleed:f32,loop_right:bool,
    // Quantized slopes fit the existing x64 struct padding (40-byte lookup).
    silk_slope:u16,loop_silk_slope:u16}
impl Pixel{
    pub fn steady_index(self)->Option<usize>{
        (self.opacity>0.0||self.bleed>0.0).then_some(self.index)
    }
}
impl Geometry{
    pub fn new(width:f64,height:f64,radius:f64,settings:Settings)->Self {
        let inset=settings.inset as f64;let bloom=settings.bloom as f64;
        Self{width,height,inset,bloom,top:settings.top,softness:settings.edge_dissolve as f64/100.0,corner_fill:true,radius:(radius.max(inset+bloom+1.0)).min(width/2.0).min(height/2.0),
            far:(height/3.0).min((if settings.top{18.0_f64}else{28.0_f64}).max(radius+5.0))}
    }
    // The complete feather support is included in every backing surface.
    pub fn feather(self)->f64{24.0+32.0*self.softness}
    fn center(self)->f64{self.inset+self.bloom/2.0}
    fn curve(self)->f64{(self.radius-self.center()).max(0.01)}
    pub fn half_arc(self)->f64{self.curve()*PI/4.0}
    pub fn horizontal(self)->f64{(self.half_arc()+self.width/2.0-self.radius).max(1.0)}
    pub fn vertical(self)->f64{(self.half_arc()+(self.height-self.radius-self.far).max(0.0)).max(1.0)}
    pub fn samples(self)->usize{((self.horizontal()+self.vertical()).ceil() as usize+1).max(2)}
    pub fn coord(self,i:usize)->f64{-self.horizontal()+i as f64*(self.horizontal()+self.vertical())/(self.samples()-1) as f64}
    // Half of the complete perimeter; each mirrored front owns exactly one half.
    pub fn loop_length(self)->f64{
        (2.0*self.horizontal()+2.0*self.half_arc()+(self.height-2.0*self.radius).max(0.0)).max(1.0)
    }
    fn loop_ratio(self)->f64{self.loop_length()/(self.horizontal()+self.vertical())}
    #[cfg(test)]
    fn project(self,x:f64,y:f64)->Option<(f64,f64,f64)>{
        self.project_with_silk(x,y).map(|(s,p,b,_)|(s,p,b))
    }
    fn project_with_silk(self,x:f64,y:f64)->Option<(f64,f64,f64,f64)>{
        let radius=self.radius;
        let support=self.inset+self.bloom+self.feather();
        let dx=x-radius;let dy=y-radius;
        let curve=self.curve();let half=self.bloom/2.0;
        if dx>=0.0&&dy>=0.0&&x.min(y)>=support{return None}
        let (inward,s)=if dx<0.0&&dy<0.0{
            let radial=dx.hypot(dy);let angle=(-dy).atan2(-dx);
            // Match the straight-edge tangent derivative at every feather
            // depth, while preserving the exact arc coordinate on its core.
            (curve-radial,(PI/4.0-angle)*curve+(curve-radial)*(4.0*angle).sin()/4.0)
        }else if dy>=0.0&&dx<0.0{
            (x-self.center(),self.half_arc()+dy)
        }else if dy<0.0{
            (y-self.center(),-self.half_arc()-dx)
        }else{
            // The deep interior is handled by the common field below.
            (x.min(y)-self.center(),0.0)
        };
        // The angular projection is singular at the rounding center. Ease
        // into a symmetric, bounded-gradient coordinate in the inner feather.
        // Both straight runs recover their exact projection outside this join.
        let blend=if dx>=0.0&&dy>=0.0{1.0}else{ease((inward-half)/(curve-half).max(0.01))};
        let (inward,s,feather_depth)=if blend>0.0{
            let join=(curve*0.8).max(1.0).min(self.feather());
            let w=ease(0.5+(dy-dx)/(2.0*join));
            let deep_s=(-self.half_arc()-dx)*(1.0-w)+(self.half_arc()+dy)*w;
            // Round the diagonal distance ridge without extending the support
            // or brightening a pixel. The compact cubic is C1 at both ends.
            let d=(dx-dy).abs();
            let smooth_d=if d<join{let t=d/join;d*t*(2.0-t)}else{d};
            let deep_inward=((x+y-smooth_d)*0.5-self.center()).max(inward);
            let depth=inward+(deep_inward-inward)*blend;
            // The old smoothed distance pushes the feather away from the
            // inner diagonal, where the two edge shoulders should overlap.
            // Keep the approved contour projection/core exactly unchanged.
            // A compact C1 soft-min brightens only the inner feather, and
            // fades before the existing backing-window support boundary.
            // Evaluated once per cached pixel, not in the animation loop.
            let feather_depth=if self.corner_fill&&depth>half&&d<join{
                let h=1.0-d/join;
                let soft_min=(x+y-d)*0.5-self.center()-join*0.25*h*h;
                let margin=half+self.feather()-deep_inward;
                let fill=(deep_inward-soft_min).max(0.0)*ease(margin/(join*0.5))*blend;
                (depth-fill).max(half)
            }else{depth};
            (depth,s+(deep_s-s)*blend,feather_depth)
        }else{(inward,s,inward)};
        let u=inward.abs()/half;let profile=(1.0-u*u).max(0.0).powf(1.65);
        // Smooth, Gaussian-like inward falloff with zero slope and alpha at
        // its support boundary. No visible straight edge at a tile boundary.
        let t=unit(feather_depth.max(0.0)/(half+self.feather()));
        let ramp=ease((inward+half)/half);
        let gaussian=(-2.4*t*t).exp();
        let falloff=1.0-ease(t);
        let bleed=gaussian*falloff*ramp;
        // Cache the local derivative of the inward feather: a positive
        // displacement makes the shoulder thicker, a negative one thinner.
        // The corrected corner depth is used here, never the unfilled field.
        // Taper at the core and support so neither boundary can move or clip.
        let slope=gaussian*(4.8*t*falloff+6.0*t*(1.0-t))*ramp
            *(1.0-profile)*(1.0-t)/(half+self.feather());
        Some((s,profile,bleed,slope))
    }
    pub fn sample(self,x:f64,y:f64)->Pixel{
        let right=x>=self.width*0.5;
        let x=x.min(self.width-x);let y=if self.top{y}else{self.height-y};
        let mut pixel=Pixel{loop_right:right,..Pixel::default()};
        // Preserve the old anchor field and its physical opposite-edge margin.
        // Unlike that field, the transient can continue over the opposite corners.
        if y<self.height-self.far{
            if let Some((s,profile,bleed,slope))=self.project_with_silk(x,y){
                let loc=(s.clamp(-self.horizontal(),self.vertical())+self.horizontal())*(self.samples()-1) as f64/(self.horizontal()+self.vertical());
                let i=(loc.floor() as usize).min(self.samples()-2);
                pixel.index=i;pixel.fraction=unit(loc-i as f64) as f32;
                pixel.opacity=profile as f32;pixel.bleed=bleed as f32;pixel.silk_slope=(slope*65535.0).round() as u16;
            }
        }
        // Mirror the exact same rounded field about the side midpoint. The
        // contour distance is continuous from the chosen center, around
        // each adjacent corner, along each side, around the opposite
        // corner and into the opposite center. No overlapping alpha layers.
        let opposite=y>self.height*0.5;let near_y=if opposite{self.height-y}else{y};
        if let Some((s,profile,bleed,slope))=self.project_with_silk(x,near_y){
            let d=self.horizontal()+s;
            let distance=if opposite{self.loop_length()-d}else{d};
            pixel.loop_along=(distance.clamp(0.0,self.loop_length())/(self.horizontal()+self.vertical())) as f32;
            pixel.loop_opacity=profile as f32;pixel.loop_bleed=bleed as f32;pixel.loop_silk_slope=(slope*65535.0).round() as u16;
        }
        pixel
    }
}

// Four disjoint backing rectangles cover a single rounded perimeter.
// In steady state an entirely transparent opposite band can be hidden.
pub fn tile_rects(g:Geometry,w:i32,h:i32,scale:f64)->[(i32,i32,i32,i32);4]{
    let depth=(((g.inset+g.bloom+g.feather()).max(g.radius)*scale).ceil() as i32).clamp(0,h/2);
    let wide=(((g.inset+g.bloom+g.feather()).max(g.radius)*scale).ceil() as i32).clamp(0,w/2);
    let center_w=(w-2*wide).max(0);
    // Keep each side and both of its rounded corners in one layered window.
    // Independent Windows surface updates can otherwise expose a horizontal
    // join through the bright corner shoulder. Join on the flat anchor
    // instead, past the entire rounded feather; no overlapping alpha.
    [(wide,if g.top{0}else{h-depth},center_w,depth),(0,0,wide,h),
        (w-wide,0,wide,h),(wide,if g.top{h-depth}else{0},center_w,depth)]
}

// The startup wave and each bass wave share this exact crest and soft echo.
fn awakening_shape(along:f32,front:f32)->f32{
    let smooth=|x:f32|{let x=x.clamp(0.0,1.0);x*x*(3.0-2.0*x)};
    let wave=(1.0-(along-front).abs()/0.13).max(0.0);
    let echo=(1.0-(along-(front-0.14).max(0.0)).abs()/0.16).max(0.0);
    smooth(wave)+0.35*smooth(echo)
}

const ORIGINAL_SWEEP:f64=1.6;
const ORIGINAL_BLOOM:f64=2.2;
const LOOP_RELEASE:f64=0.60;
const SIDE_SETTLE:f64=6.0;

// The startup remains one continuous mirrored contour. Vary only how far
// its front travels on each genuine activation, never on individual beats.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum AwakeningKind{Perimeter,Midpoint,HighSides}
impl AwakeningKind{
    fn next(self)->Self{match self{Self::Perimeter=>Self::Midpoint,Self::Midpoint=>Self::HighSides,Self::HighSides=>Self::Perimeter}}
    fn target(self,g:Geometry)->f64{
        if self==Self::Perimeter{return g.loop_ratio()}
        let fraction=if self==Self::Midpoint{0.46}else{0.78};
        (g.horizontal()+g.half_arc()+(g.height-2.0*g.radius).max(0.0)*fraction)/(g.horizontal()+g.vertical())
    }
    fn feather(self,g:Geometry)->f64{
        if self==Self::Perimeter{0.0}else{((g.height-2.0*g.radius).max(1.0)*0.15/(g.horizontal()+g.vertical())).max(0.001)}
    }
}

#[derive(Clone,Copy,Debug)]
struct AwakeningEnvelope{front:f64,bloom:f64,side_boost:f64}
impl AwakeningEnvelope{
    #[cfg(test)]
    fn new(g:Geometry,age:Option<f64>,reduced:bool)->Self{Self::for_kind(g,age,reduced,AwakeningKind::Perimeter)}
    fn for_kind(g:Geometry,age:Option<f64>,reduced:bool,kind:AwakeningKind)->Self{
        let Some(age)=age.filter(|_|!reduced) else{return Self{front:g.loop_ratio(),bloom:0.0,side_boost:0.0}};
        let ratio=kind.target(g);
        // Keep precisely the original quadratic front for every point on
        // the old path. Continue it, without a jump, through the far corners.
        let front=(age/ORIGINAL_SWEEP).powi(2).min(ratio);
        let close=ORIGINAL_SWEEP*ratio.sqrt();
        let end=close+LOOP_RELEASE;
        let peak=ORIGINAL_BLOOM*0.5;
        let bloom=if age<=peak{(PI*age/ORIGINAL_BLOOM).sin().max(0.0)}
            else if age<end{(PI*0.5*unit((age-peak)/(end-peak).max(0.001))).cos().max(0.0)}
            else{0.0};
        Self{front,bloom,side_boost:1.0-ease((age-end)/SIDE_SETTLE)}
    }
    fn side_limit(self,g:Geometry,preference:f64)->f64{
        let half=g.half_arc();let vertical=g.vertical();
        let target=half+(vertical-half).max(0.0)*unit(preference);
        // The temporary shoulder centers the fade at each physical side
        // midpoint; a preference above the midpoint is never shortened.
        let shoulder=((55.0+96.0*g.softness)*0.5).min((vertical-half).max(0.0)*0.18);
        let mid=(half+(g.height*0.5-g.radius).max(0.0)+shoulder).min(vertical);
        (target+(mid-target).max(0.0)*self.side_boost).min(vertical)
    }
}

// Sustained energy extends only the steady silk trace. It cannot launch a
// crest or change the user's stored reach. Three qualified hits within two
// seconds keep it raised; loud RMS needs a duration, not just a peak.
#[derive(Debug)]
struct EnergyReach{hits:[f64;3],rhythm_until:f64,loud_charge:f64,loud:bool,phase:f64}
impl Default for EnergyReach{
    fn default()->Self{Self{hits:[-10.0;3],rhythm_until:-10.0,loud_charge:0.0,loud:false,phase:0.0}}
}
impl EnergyReach{
    fn advance(&mut self,dt:f64,now:f64,active:bool,rms:f64,hit:bool,enabled:bool){
        if !enabled{*self=Self::default();return}
        if active&&hit{
            self.hits.rotate_left(1);self.hits[2]=now;
            if now-self.hits[0]<=2.0{self.rhythm_until=now+1.2;}
        }
        let high=active&&rms.is_finite()&&rms>=0.14;
        self.loud_charge=(self.loud_charge+dt*if high{1.0}else{-1.5}).clamp(0.0,0.85);
        if self.loud_charge>=0.65{self.loud=true}
        else if self.loud_charge<=0.20{self.loud=false}
        let raised=active&&(self.loud||now<self.rhythm_until);
        self.phase=unit(self.phase+dt*if raised{1.0/1.35}else{-1.0/SIDE_SETTLE});
        if !active{self.hits=[-10.0;3];self.rhythm_until=-10.0;}
    }
    fn boost(&self)->f64{ease(self.phase)}
}

// Two different local shapes: broad vocal-range silk swells and finer
// high-frequency shimmers gliding inward from the corners. Repeated real
// onsets overlap by maximum, never by summing flashes.
#[derive(Clone,Copy,Debug)]
struct BandAccent{birth:f64,impact:f64,high:bool}
impl BandAccent{
    fn lifetime(self)->f64{if self.high{0.46}else{1.04}}
    fn level(self,now:f64,along:f64)->f64{
        let age=now-self.birth;let duration=self.lifetime();
        if age<0.0||age>=duration{return 0.0}
        let phase=ease(age/duration);
        let (front,width,attack,release)=if self.high{
            (1.06-0.70*phase,0.105+0.060*phase,0.035,0.29)
        }else{
            (0.18+0.92*phase,0.29+0.17*phase,0.11,0.48)
        };
        let lobe=(1.0-((along-front)/width).powi(2)).max(0.0).powi(2);
        let echo_front=if self.high{front+0.18}else{front-0.30};
        let echo=(1.0-((along-echo_front)/(width*0.83)).powi(2)).max(0.0).powi(2);
        self.impact*unit(lobe+0.30*echo)*ease(age/attack)*ease((duration-age)/release)
    }
}

// The nominal reach is the beginning of the final feather rather than a
// clipping boundary. The low-opacity outer shoulder has zero slope at its
// ends; blending it with the core avoids a rectangular-looking bloom tip.
fn side_dissolve(s:f64,limit:f64,fade:f64,end:f64,opacity:f64)->f64{
    let core=ease((limit-s)/fade.max(1.0));
    let outer=if end>limit{
        opacity*ease((end-s)/(end-limit+0.48*fade).max(1.0))
    }else{0.0};
    core+(1.0-core)*outer
}

// A real bass onset launches the original crest. After the original travel
// time its SAME front continues into a much dimmer, wider outer feather,
// rather than hitting a fixed boundary and launching a second pulse.
const BASS_OVERFLOW_TIME:f64=0.42;
#[derive(Clone,Copy,Debug)]
struct BassAwakening{birth:f64,power:f64,travel:f64}
#[derive(Clone,Copy,Debug)]
struct BassField{front:f32,opacity:f64,limit:f64,fade:f64,end:f64,corner:f64}
impl BassField{
    fn value(self,s:f64,along:f64)->f64{
        let contour=side_dissolve(s,self.limit,self.fade,self.end,0.34);
        // The crest starts transparent at the center and progressively
        // emerges to its full configured intensity at the physical corner.
        // The same smooth gain is applied on each half of the contour.
        let emergence=ease(along/self.corner.max(0.000001));
        unit(awakening_shape(along as f32,self.front) as f64*self.opacity)*contour*emergence
    }
}
impl BassAwakening{
    fn new(birth:f64,impact:f64,settings:Settings)->Self{
        let power=unit(impact*settings.gain()*(0.65+0.65*settings.responsiveness as f64/100.0));
        Self{birth,power,travel:1.02-0.27*power}
    }
    fn lifetime(self)->f64{self.travel+0.18+BASS_OVERFLOW_TIME}
    fn field(self,now:f64,horizontal:f64,length:f64,limit:f64,fade:f64,max_end:f64)->Option<BassField>{
        let age=now-self.birth;
        if age<0.0||age>=self.lifetime(){return None}
        let end=limit+(max_end-limit).max(0.0)*(0.45+0.55*self.power);
        let phase=unit(age/self.travel);
        let tail_age=(age-self.travel).max(0.0);
        // Exactly the original quadratic travel up to the selected reach.
        // The remaining distance is traveled with a decelerating continuation.
        let tail_phase=1.0-(1.0-unit(tail_age/BASS_OVERFLOW_TIME)).powi(2);
        let front=((horizontal+limit)*phase*phase+(end-limit)*0.82*tail_phase)/length;
        let attack=ease(age/0.055);
        let release=if age<=self.travel{
            ease((self.travel+0.18-age)/0.30)
        }else{
            ease(0.18/0.30)*ease((self.lifetime()-age)/(0.18+BASS_OVERFLOW_TIME))
        };
        Some(BassField{front:front as f32,opacity:self.power*attack*release,limit,fade,end,corner:horizontal/length.max(0.000001)})
    }
}

// Rare perimeter accents are independent of the startup and ordinary
// bass waves. Three fluid crest/trail personalities rotate ONLY on verified
// exceptional hits; no timer creates a beat. Mirrored contour coordinates
// let both fronts close the opposite center without overlapping layers.
const SURGE_COOLDOWN:f64=14.0;
#[derive(Clone,Copy,Debug)]
struct Surge{birth:f64,power:f64,style:u8}
#[derive(Clone,Copy,Debug)]
struct SurgeField{front:f32,opacity:f32,width:f32,echo:f32}
impl Surge{
    fn travel(self)->f64{
        [1.55,1.82,1.65][self.style.min(2) as usize]+0.12*(1.0-self.power)
    }
    fn lifetime(self)->f64{self.travel()+0.55}
    fn field(self,now:f64,strength:f64)->Option<SurgeField>{
        let age=now-self.birth;
        if age<0.0||age>=self.lifetime(){return None}
        let t=unit(age/self.travel());
        let front=0.24*t+0.76*t*t;
        let (width,echo)=[(0.085,0.28),(0.145,0.40),(0.105,0.58)][self.style.min(2) as usize];
        let opacity=self.power*strength*0.82*ease(age/0.065)*ease((self.lifetime()-age)/0.55);
        Some(SurgeField{front:front as f32,opacity:opacity as f32,width,echo})
    }
}
impl SurgeField{
    fn value(self,along:f32)->f32{
        let smooth=|v:f32|{let t=v.clamp(0.0,1.0);t*t*(3.0-2.0*t)};
        let main=smooth(1.0-(along-self.front).abs()/self.width);
        let trail_at=(self.front-self.width*1.15).max(0.0);
        let trail=smooth(1.0-(along-trail_at).abs()/(self.width*1.65));
        self.opacity*(main+self.echo*trail).min(1.0)
    }
}

// The beat-drop exception travels AWAY from both selected-edge corners,
 // along the anchor edge toward its center and up the adjacent sides.
 // Geometry is mirrored for Top/Bottom, so the origin always follows
 // the chosen edge. It replaces (rather than duplicates) that hit's crest.
#[derive(Clone,Copy,Debug)]
struct CornerDrop{birth:f64,power:f64}
#[derive(Clone,Copy,Debug)]
struct CornerDropField{front:f32,opacity:f64,horizontal:f64,limit:f64,fade:f64,end:f64}
impl CornerDrop{
    fn lifetime(self)->f64{1.60}
    fn field(self,now:f64,horizontal:f64,limit:f64,fade:f64,end:f64)->Option<CornerDropField>{
        let age=now-self.birth;
        if age<0.0||age>=self.lifetime(){return None}
        let phase=unit(age/1.18);
        let front=0.24*phase+0.76*phase*phase;
        Some(CornerDropField{front:front as f32,
            opacity:self.power*ease(age/0.055)*ease((self.lifetime()-age)/0.42),
            horizontal,limit,fade,end})
    }
}
impl CornerDropField{
    fn value(self,s:f64)->f64{
        let along=if s<0.0{-s/self.horizontal}else{s/self.end.max(1.0)};
        let contour=if s<=0.0{1.0}else{
            // Bright at the corner, progressively dimmer above the preference.
            side_dissolve(s,self.limit,self.fade,self.end,0.34)
        };
        unit(awakening_shape(along as f32,self.front) as f64*self.opacity)*contour
    }
}

// Trail Resonance is a separate, opt-in transient layer. Distances are
// measured on the existing continuous rounded contour in logical pixels.
#[derive(Clone,Copy,Debug)]
enum TrailKind{Bass,Drop,High(u64)}
#[derive(Clone,Copy,Debug)]
struct Trail{birth:f64,impact:f64,kind:TrailKind}
impl Trail{
    fn high(self)->bool{matches!(self.kind,TrailKind::High(_))}
    fn life(self)->f64{match self.kind{TrailKind::Bass=>0.78+0.22*self.impact,TrailKind::Drop=>1.20,TrailKind::High(_)=>0.20+0.08*self.impact}}
    fn field(self,now:f64,g:Geometry,settings:Settings,activation:f64)->Option<TrailField>{
        let age=now-self.birth;let life=self.life();
        if age<0.0||age>=life{return None}
        let high=self.high();let drop=matches!(self.kind,TrailKind::Drop);
        let gain=(if high{settings.trail_high}else{settings.trail_bass}) as f64/100.0;
        let gain=unit(gain);if gain<=0.0||settings.intensity==0{return None}
        let power=unit(self.impact);
        let half=g.loop_length();let across=g.horizontal();let side=(g.height-2.0*g.radius).max(0.0);
        let (reach,travel,origin,dir,width,tail)=match self.kind{
            TrailKind::Bass=>( (across*(0.67+0.33*power)+g.half_arc()+side*0.72*power.powf(1.4)).min(half),
                0.48+0.22*power,0.0,1.0,9.0+13.0*power,(across*0.57).clamp(36.0,600.0)),
            TrailKind::Drop=>(half,0.84,0.0,1.0,22.0,(across*0.83).clamp(45.0,850.0)),
            TrailKind::High(serial)=>{
                // Spread launches over the opposite flat edge, changing
                // direction on each actual treble onset, never on a timer.
                let flat=(g.width/2.0-g.radius).max(1.0);
                let phase=[-0.65,0.24,0.63,-0.20,0.0][(serial%5) as usize];
                let dir=if serial%2==0{1.0}else{-1.0};
                let reach=(flat*(0.18+0.16*power)).clamp(14.0,200.0);
                (reach,0.14+0.06*power,half+phase*flat,dir,3.0+3.5*power,(flat*0.14).clamp(16.0,110.0))
            }
        };
        let u=unit(age/travel);
        let moved=reach*(1.0-(1.0-u).powf(1.55));
        let attack=ease(age/if high{0.014}else{0.035});
        let release=1.0-ease((age-life*0.20)/(life*0.80));
        // Gain controls the two layers separately. The head remains much
        // brighter than the tail; a single pulse can never saturate the ring.
        let master=unit(settings.intensity as f64/100.0*2.25);
        let amp=unit((0.50+0.50*power)*gain*1.70*master*activation*attack*release);
        Some(TrailField{high,drop,half,origin,dir,head:moved,width,tail:tail.min(moved),amp})
    }
}
fn push_trail(trails:&mut Vec<Trail>,trail:Trail){
    // At most six bass events and six treble events. Repeated hits keep
    // their own birth times; the oldest in the same band is evicted.
    if trails.iter().filter(|p|p.high()==trail.high()).count()>=6{
        if let Some(index)=trails.iter().position(|p|p.high()==trail.high()){trails.remove(index);}
    }
    trails.push(trail);
}
#[derive(Clone,Copy)]
struct TrailField{high:bool,drop:bool,half:f64,origin:f64,dir:f64,head:f64,width:f64,tail:f64,amp:f64}
impl TrailField{
    fn level(self,pos:f64)->f64{
        let behind=if self.high{
            let period=self.half*2.0;
            ((self.origin+self.dir*self.head-pos)*self.dir+self.half).rem_euclid(period)-self.half
        }else{self.head-pos.abs()};
        let head=1.0-ease(behind.abs()/self.width);
        let tail=if behind>=0.0&&behind<self.tail&&self.tail>0.0{
            (1.0-behind/self.tail).powf(2.5)*if self.high{0.32}else if self.drop{0.43}else{0.39}
        }else{0.0};
        self.amp*head.max(tail)
    }
}
// Per-frame one-dimensional lookup: no per-event loops, powf or trig in
// the trail raster itself. The final entry closes the loop exactly.
#[derive(Default)]
struct TrailMap{levels:Vec<[f32;2]>}
impl TrailMap{
    fn new(trails:&[Trail],now:f64,g:Geometry,settings:Settings,activation:f64)->Self{
        let fields:Vec<_>=trails.iter().filter_map(|p|p.field(now,g,settings,activation))
            .filter(|f|f.amp>0.001).collect();
        if fields.is_empty(){return Self::default()}
        let half=g.loop_length();
        let count=((half*2.0).ceil() as usize).clamp(2,32768);
        let count=(count+1)&!1; // even: exact sample at the center launch
        let corner=g.horizontal().max(0.000001);
        let mut levels=Vec::with_capacity(count+1);
        for i in 0..=count{
            let pos=(i as f64/count as f64*2.0-1.0)*half;
            let mut value=[0.0_f64;2];
            for field in &fields{
                let band=field.high as usize;
                // Use a maximum, not additive stacking, to preserve headroom.
                value[band]=value[band].max(field.level(pos));
            }
            // The regular bass crest and its alternate trail both emerge
            // from 0% at the origin to 100% at the rounded corner.
            // Treble remains independent; no extra per-pixel envelope.
            value[0]*=ease(pos.abs()/corner);
            levels.push([value[0] as f32,value[1] as f32]);
        }
        levels[count]=levels[0];
        Self{levels}
    }
    fn sample(&self,signed:f32)->[f32;2]{
        let loc=(signed.clamp(-1.0,1.0)*0.5+0.5)*(self.levels.len()-1) as f32;
        let i=(loc.floor() as usize).min(self.levels.len()-2);
        let f=(loc-i as f32).clamp(0.0,1.0);
        std::array::from_fn(|j|self.levels[i][j]+(self.levels[i+1][j]-self.levels[i][j])*f)
    }
}

// Silk Undulation is a secondary cross-section deformation, never a new
// onset detector or a source of light. Meter bands have independent attack
// and release; the existing crest, trail and activation clocks are untouched.
#[derive(Default)]
struct SilkMotion{bands:[f64;3]}
impl SilkMotion{
    fn advance(&mut self,reading:Reading,active:bool,dt:f64,enabled:bool){
        if !enabled{self.bands=[0.0;3];return}
        let targets=if active{[reading.bass,reading.mid,reading.treble]}else{[0.0;3]};
        for (value,target) in self.bands.iter_mut().zip(targets){
            let target=if target.is_finite(){unit(target)}else{0.0};
            *value=approach(*value,target,dt,if target>*value{0.050}else{0.350});
            if *value<0.001{*value=0.0}
        }
    }
}
#[derive(Default)]
struct SilkField{displacement:Vec<f32>}
impl SilkField{
    fn new(g:Geometry,now:f64,bands:[f64;3])->Self{
        // Maximum combined displacement is 3 logical pixels. The original
        // support remains fixed; the derivative above shifts only the feather.
        let amplitudes=[1.50*bands[0],1.00*bands[1],0.50*bands[2]];
        if amplitudes.iter().sum::<f64>()<0.001{return Self::default()}
        let perimeter=g.loop_length()*2.0;
        let count=((perimeter/4.0).ceil() as usize).clamp(32,8192);
        // Integer spatial harmonics close the ring exactly at both centers.
        // Long wavelengths travel slowly; treble adds a finer, smaller ripple.
        let motion=[(300.0,65.0),(215.0,-90.0),(110.0,115.0)];
        let harmonics=motion.map(|(wavelength,speed)|{
            let cycles=(perimeter/wavelength).round().max(1.0);
            (cycles,(now*speed*cycles/perimeter).rem_euclid(1.0))
        });
        let mut displacement=Vec::with_capacity(count+1);
        for i in 0..count{
            let u=i as f64/count as f64;
            let mut shift=0.0;
            for j in 0..3{
                let (cycles,phase)=harmonics[j];
                shift+=amplitudes[j]*(2.0*PI*(cycles*u-phase)).sin();
            }
            displacement.push(shift as f32);
        }
        displacement.push(displacement[0]);
        Self{displacement}
    }
    fn sample(&self,signed:f32)->f32{
        let loc=(signed.clamp(-1.0,1.0)*0.5+0.5)*(self.displacement.len()-1) as f32;
        let i=(loc.floor() as usize).min(self.displacement.len()-2);
        let f=loc-i as f32;
        self.displacement[i]+(self.displacement[i+1]-self.displacement[i])*f
    }
    fn deform(&self,p:&mut Pixel,loop_ratio:f32){
        if self.displacement.is_empty()||p.silk_slope==0&&p.loop_silk_slope==0{return}
        let d=(p.loop_along/loop_ratio).clamp(0.0,1.0);
        let shift=self.sample(if p.loop_right{d}else{-d})/65535.0;
        // No additional alpha layer, no moving core, no new tile coverage.
        p.bleed=(p.bleed+p.silk_slope as f32*shift).clamp(0.0,1.0);
        p.loop_bleed=(p.loop_bleed+p.loop_silk_slope as f32*shift).clamp(0.0,1.0);
    }
}

pub struct Motion {silk:SilkMotion,trails:Vec<Trail>,trail_mode:bool,corner_drop:Option<CornerDrop>,last_corner_drop:f64,surge:Option<Surge>,surge_seen:u64,last_surge:f64,next_surge_style:u8,pulses:Vec<Pulse>,bass_awakenings:Vec<BassAwakening>,accents:Vec<BandAccent>,accent_seen:[u64;2],energy_reach:EnergyReach,intelligence:Intelligence,seen:u64,adaptive_seen:u64,bass_hit_seen:u64,last_bass_wave:f64,bass:f64,mid:f64,treble:f64,
    activation:f64,awakening_start:Option<f64>,awakening_kind:AwakeningKind,next_awakening:AwakeningKind,now:f64,mix:f64,side_reach:f64,color_phase:f64,spread:f64,bloom:f64,reduced:bool,
    initialized:bool}
impl Default for Motion{fn default()->Self{Self{silk:SilkMotion::default(),trails:Vec::new(),trail_mode:false,corner_drop:None,last_corner_drop:-100.0,surge:None,surge_seen:0,last_surge:-100.0,next_surge_style:0,pulses:vec![],bass_awakenings:vec![],accents:vec![],accent_seen:[0;2],energy_reach:EnergyReach::default(),intelligence:Intelligence::default(),seen:0,adaptive_seen:0,bass_hit_seen:0,last_bass_wave:-10.0,bass:0.0,mid:0.0,treble:0.0,
    activation:0.0,awakening_start:None,awakening_kind:AwakeningKind::Perimeter,next_awakening:AwakeningKind::Perimeter,now:0.0,mix:0.0,side_reach:0.75,color_phase:0.0,spread:1.0,bloom:0.0,reduced:false,initialized:false}}}
impl Motion{
    pub fn restart(&mut self){let next=self.next_awakening;let style=self.next_surge_style;*self=Self::default();self.next_awakening=next;self.next_surge_style=style;}
    pub fn visible(&self)->bool {!self.trails.is_empty()||self.corner_drop.is_some()||self.surge.is_some()||self.activation>=0.001||!self.pulses.is_empty()||!self.intelligence.waves.is_empty()||!self.bass_awakenings.is_empty()||!self.accents.is_empty()}
    pub fn advance(&mut self,reading:Reading,dt:f64,intelligence:bool,settings:Settings,reduced:bool){
        let dt=dt.clamp(0.0,0.20);self.now+=dt;let now=self.now;
        let active=reading.active();let target=if active{1.0}else{0.0};self.reduced=reduced;
        self.silk.advance(reading,active,dt,intelligence&&settings.silk_undulation&&!reduced);
        if !self.initialized{self.mix=if intelligence{1.0}else{0.0};self.side_reach=settings.side_reach as f64/100.0;self.initialized=true;}
        self.activation=if reduced{target}else{approach(self.activation,target,dt,if active{0.20}else{0.60})};
        if !active&&self.activation<0.03{self.awakening_start=None}
        if active&&self.awakening_start.is_none(){
            self.awakening_start=Some(now);
            if intelligence&&!reduced{
                self.awakening_kind=self.next_awakening;
                self.next_awakening=self.next_awakening.next();
            }else{self.awakening_kind=AwakeningKind::Perimeter;}
        }
        let time=self.awakening_start.map(|t|(now-t).max(0.0)).unwrap_or(2.2);
        self.trail_mode=intelligence&&settings.trail_resonance&&!reduced;
        if self.trail_mode{self.trails.retain(|p|now-p.birth<p.life());}else{self.trails.clear();}
        let progress=(time/1.6).min(1.0);
        self.spread=if reduced||!active{1.0}else{progress*progress};
        self.bloom=if reduced||!active{0.0}else{(PI*(time/2.2).min(1.0)).sin().max(0.0)};
        let decay=(-dt/(if reduced{0.15}else{0.45})).exp();
        self.bass=if active{reading.bass}else{self.bass*decay};
        self.mid=if active{reading.mid}else{self.mid*decay};self.treble=if active{reading.treble}else{self.treble*decay};
        let legacy_hit=active&&reading.serial!=self.seen;
        if legacy_hit{self.seen=reading.serial;}
        let mut hit=None;
        if active&&reading.adaptive_serial!=self.adaptive_seen{self.adaptive_seen=reading.adaptive_serial;if self.adaptive_seen!=0{hit=Some(reading.adaptive_impact);}}
        // Consume each event once even if rejected, while disabled, or while
        // configuring the slider. Lowering the threshold never replays
        // a stale hit. The normal adaptive envelope above remains unchanged.
        let mut qualified=None;
        if reading.bass_hit_serial!=self.bass_hit_seen{
            self.bass_hit_seen=reading.bass_hit_serial;
            if active&&!reduced&&reading.bass_hit_serial!=0
                &&reading.bass_hit_confidence>=settings.bass_threshold as f64/100.0
                &&now-self.last_bass_wave>=HIT_INTERVAL{
                qualified=Some(reading.bass_hit_impact);
                self.last_bass_wave=now;
            }
        }
        // Consume the independent confirmed peak event once. Ordinary hits
        // and the user-facing bass threshold remain exactly as before.
        let new_surge=reading.surge_serial!=self.surge_seen;
        self.surge_seen=reading.surge_serial;
        if reduced||!intelligence||!settings.bass_awakening{
            self.surge=None;
        }else{
            if self.surge.is_some_and(|p|now-p.birth>=p.lifetime()){self.surge=None;}
            if new_surge&&reading.surge_serial!=0&&active&&time>=3.2
                &&reading.surge_confidence>=(settings.bass_threshold as f64/100.0).max(0.78)
                &&reading.surge_impact>=0.78&&now-self.last_surge>=SURGE_COOLDOWN&&self.surge.is_none(){
                self.surge=Some(Surge{birth:now,power:unit(reading.surge_impact),style:self.next_surge_style});
                self.next_surge_style=(self.next_surge_style+1)%3;self.last_surge=now;
            }
        }
        self.energy_reach.advance(dt,now,active,reading.rms,qualified.is_some(),intelligence&&!reduced);
        // Consume the independent mid/high serials even when not rendering
        // Intelligence. The startup crest remains untouched.
        for i in 0..2{
            if reading.accent_serial[i]!=self.accent_seen[i]{
                self.accent_seen[i]=reading.accent_serial[i];
                if active&&intelligence&&!reduced&&time>=2.2&&reading.accent_serial[i]!=0{
                    let impact=unit(reading.accent_impact[i]*settings.gain()*(0.70+0.60*settings.responsiveness as f64/100.0));
                    if self.trail_mode&&i==1{
                        if settings.trail_high>0{push_trail(&mut self.trails,Trail{birth:now,impact,kind:TrailKind::High(reading.accent_serial[i])});}
                    }else{self.accents.push(BandAccent{birth:now,impact,high:i==1});}
                }
            }
        }
        if reduced||!intelligence{self.accents.clear()}
        else{self.accents.retain(|a|now-a.birth<a.lifetime()&&(!self.trail_mode||!a.high));}
        if self.trail_mode&&active&&time>=2.2&&settings.trail_bass>0{
            if let Some(impact)=qualified{
                let drop=reading.bass_hit_drop&&time>=3.2;
                push_trail(&mut self.trails,Trail{birth:now,impact:unit(impact),kind:if drop{TrailKind::Drop}else{TrailKind::Bass}});
            }
        }
        // Ascent's legacy pulse and Intelligence's separate crest keep
        // their original motion curves, but both require a qualified hit.
        if let Some(impact)=qualified{
            self.pulses.push(Pulse{birth:now,impact:if legacy_hit&&reading.serial!=0{reading.impact}else{impact}});
        }
        if self.trail_mode || reduced || !settings.bass_awakening || !intelligence{
            self.bass_awakenings.clear();self.corner_drop=None;
        }else{
            if self.corner_drop.is_some_and(|p|now-p.birth>=p.lifetime()){self.corner_drop=None;}
            if active&&time>=1.6{
                if let Some(impact)=qualified{
                    let corner=reading.bass_hit_drop&&time>=3.2&&now-self.last_corner_drop>=DROP_COOLDOWN;
                    if corner{
                        let power=unit(impact*settings.gain()*(0.80+0.55*settings.responsiveness as f64/100.0));
                        self.corner_drop=Some(CornerDrop{birth:now,power});self.last_corner_drop=now;
                    }else{
                        self.bass_awakenings.push(BassAwakening::new(now,impact,settings));
                    }
                }
            }
            self.bass_awakenings.retain(|p|now-p.birth<p.lifetime());
        }
        self.intelligence.advance(dt,if active{reading.adaptive_bass}else{0.0},hit,settings,reduced);
        let target_mix=if intelligence{1.0}else{0.0};
        self.mix=if reduced{target_mix}else{approach(self.mix,target_mix,dt,0.095)};
        if (self.mix-target_mix).abs()<0.001{self.mix=target_mix}
        self.side_reach=approach(self.side_reach,settings.side_reach as f64/100.0,dt,0.12);
        self.pulses.retain(|p|now-p.birth<p.lifetime());
        if reduced{self.pulses.clear()}else{
            self.color_phase=(self.color_phase+dt*unit(self.bass*0.6+self.mid*0.3+self.treble*0.1)*1.2).rem_euclid(2.0*PI);
        }
    }
    pub fn frame(&self,g:Geometry,settings:Settings)->Frame{
        let strength=(settings.intensity as f64/100.0*self.activation*1.5).min(0.88);
        let bounce=if self.reduced{0.0}else{self.pulses.iter().map(|p|p.impact*(-(self.now-p.birth).max(0.0)/0.18).exp()).fold(0.0,f64::max)};
        let across_enabled=settings.travel!=0;let side_enabled=settings.travel!=1;
        let half=g.half_arc();let horizontal=g.horizontal();let vertical=g.vertical();
        let waves:Vec<Across>=if self.mix<0.999&&across_enabled&&!self.reduced {self.pulses.iter().filter_map(|p|p.across(self.now)).collect()}else{vec![]};
        let envelope=AwakeningEnvelope::for_kind(g,self.awakening_start.map(|t|(self.now-t).max(0.0)),self.reduced,self.awakening_kind);
        let preferred_limit=half+(vertical-half).max(0.0)*self.side_reach;
        let side_limit=preferred_limit+(envelope.side_limit(g,self.side_reach)-preferred_limit)*self.mix;
        let fade_length=(side_limit*0.24).clamp(12.0,55.0+42.0*g.softness);
        // A wider soft shoulder retreats as the temporary extent returns.
        let preference_fade=(preferred_limit*0.24).clamp(12.0,55.0+42.0*g.softness);
        let settle_fade=fade_length+54.0*g.softness*envelope.side_boost*self.mix;
        let energy_boost=self.energy_reach.boost()*self.mix;
        let energy_limit=AwakeningEnvelope{side_boost:energy_boost,..envelope}.side_limit(g,self.side_reach);
        let energy_fade=(energy_limit*0.24).clamp(12.0,55.0+42.0*g.softness)+54.0*g.softness*energy_boost;
        let energy_opacity=if energy_limit>preferred_limit+0.001{0.40*energy_boost*(1.0-envelope.side_boost)}else{0.0};
        let mut values=Vec::with_capacity(g.samples());let mut color=Vec::with_capacity(g.samples());
        let mut bass_bloom=Vec::with_capacity(g.samples());
        let mut accent_bloom=Vec::with_capacity(g.samples());
        let length=horizontal+vertical;
        // The steady trace gets a modest residual feather. A strong bass
        // crest can overflow farther, toward the midpoint, while the tip
        // fades to a fraction of the core intensity. A saved higher reach
        // is never shortened, and no overflow enters the opposite edge.
        let steady_end=(side_limit+24.0+52.0*g.softness).min(vertical);
        let midpoint=AwakeningEnvelope{side_boost:1.0,..envelope}.side_limit(g,self.side_reach);
        let bass_end=midpoint.max((preferred_limit+48.0+60.0*g.softness).min(vertical));
        let bass_fade=preference_fade.max((preferred_limit*0.38).clamp(24.0,90.0+42.0*g.softness));
        let bass_fields:Vec<_>=self.bass_awakenings.iter().filter_map(|p|
            p.field(self.now,horizontal,length,preferred_limit,bass_fade,bass_end)).collect();
        let corner_field=self.corner_drop.and_then(|p|p.field(self.now,horizontal,
            preferred_limit.max(half+30.0).min(bass_end),bass_fade,bass_end));
        for i in 0..g.samples(){
            let s=g.coord(i);let d=s.abs();let from_center=(s+horizontal)/horizontal;
            let side_pos=(d/vertical).min(1.0);let enabled=if s>=0.0{side_enabled}else{across_enabled};
            let corner_bass=if side_enabled{self.bass*0.59*(-(d/39.0).powi(2)).exp()}else{0.0};
            let center_bass=if across_enabled{self.bass*0.22*(-((s+horizontal)/48.0).powi(2)).exp()}else{0.0};
            let local_fade=(1.0-d/88.0).max(0.0).powi(2);
            let mid_wave=if self.reduced{0.55}else{0.55+0.45*(s*0.17-self.now*4.0).sin()};
            let high_wave=if self.reduced{0.50}else{0.50+0.50*(s*0.40-self.now*8.2).sin()};
            let detail=local_fade*(self.mid*(0.29+0.32*mid_wave)).max(self.treble*(0.10+0.29*high_wave));
            let corner_exit=1.0-ease((s-half)/32.0);
            let across=waves.iter().map(|w|w.value(from_center)*corner_exit).fold(0.0,f64::max);
            let far=ease((1.0-side_pos)*14.0);let entry=1.0-ease(-s/(half+10.0).max(12.0));
            let side=if self.mix<0.999&&!self.reduced&&side_enabled&&entry>0.0{
                self.pulses.iter().map(|p|p.value(s.max(0.0)/vertical,self.now)).fold(0.0,f64::max)*entry*far
            }else{0.0};
            let allow=if enabled{1.0}else{1.0-ease(d/(half+10.0).max(1.0))};
            let local=(corner_bass*entry).max(detail*allow)*(if s>=0.0{far}else{1.0});
            let legacy=local.max(center_bass).max(across).max(side);
            let mut adaptive=0.0;let mut beat=0.0;let mut accent=0.0;
            if self.mix>0.001{
                let old_exit=ease((side_limit-s)/settle_fade);
                // Do not alter the full-perimeter startup: blend in this
                // longer tail only as its temporary shoulder settles.
                let feathered=side_dissolve(s,side_limit,settle_fade,steady_end,0.18);
                let exit=old_exit+(feathered-old_exit)*(1.0-envelope.side_boost);
                let beat_exit=ease((preferred_limit-s)/preference_fade);
                // Current source uses a broad current-audio swell, not a trailing history.
                let center=self.intelligence.sustain*0.16*(-((s+horizontal)/54.0).powi(2)).exp();
                // Preserve startup brightness and the configured steady glow.
                // Beyond that field, only a dim trace can extend, not the
                // startup bloom, bass crest, or mid/high accent brightness.
                let soft_extension=energy_opacity*ease((energy_limit-s)/energy_fade);
                let trace_exit=exit+(1.0-exit)*soft_extension;
                let trace=if self.reduced{0.0}else{(self.bass*0.45+self.mid*0.30+self.treble*0.20)*(0.8+0.2*(from_center*6.28-self.color_phase).cos())*trace_exit};
                let texture=local_fade*(self.mid*0.19).max(self.treble*0.12)*exit;
                let live_swells=(settings.bass_awakening||self.trail_mode)&&!self.reduced;
                // Keep the original broad bounce when the new feature is off.
                // With the feature on, the bass transient moves as a crest
                // instead of brightening the entire contour at once.
                let broad_bounce=if live_swells{if self.spread<1.0{bounce*0.35}else{0.0}}else{bounce*0.35};
                adaptive=if self.reduced{center.max(texture)}else{(center.max(texture)*0.55+trace*1.25+(self.bloom*0.55+broad_bounce)*exit).min(1.0)};
                if live_swells{
                    let along=(s+horizontal)/length;
                    beat=bass_fields.iter().map(|p|p.value(s,along)).fold(0.0,f64::max);
                    if let Some(corner)=corner_field{beat=beat.max(corner.value(s));}
                    // Bounded headroom keeps overlapping crests from washing
                    // out to white; each crest opens only its local region.
                    adaptive+=(1.0-adaptive)*beat*0.80;
                }
                if !self.reduced&&!self.accents.is_empty(){
                    let mut levels=[0.0_f64;2];
                    for a in &self.accents{
                        let i=a.high as usize;
                        levels[i]=levels[i].max(a.level(self.now,from_center));
                    }
                    accent=(0.36*levels[0]+0.30*levels[1]).min(0.48)*beat_exit;
                    adaptive+=(1.0-adaptive)*accent;
                }
                adaptive*=settings.brightness();
            }
            values.push((strength*(legacy*(1.0-self.mix)+adaptive*self.mix)).min(0.88) as f32);
            bass_bloom.push((beat*strength*self.mix*settings.brightness()) as f32);
            accent_bloom.push((accent*strength*self.mix*settings.brightness()) as f32);
            let t=i as f32/(g.samples()-1) as f32*9.42-self.color_phase as f32;
            color.push(if self.trail_mode{[1.0;3]}else{saturate([0.72+0.28*t.cos(),0.58+0.26*(t+2.2).cos(),0.78+0.22*(t-2.1).cos()],settings.saturation)});
        }
        let trails=if self.trail_mode{TrailMap::new(&self.trails,self.now,g,settings,self.activation*self.mix)}else{TrailMap::default()};
        let silk=if settings.silk_undulation&&!self.reduced{
            SilkField::new(g,self.now,self.silk.bands)
        }else{SilkField::default()};
        Frame{silk,values,color,bass_bloom,accent_bloom,trails,surge:self.surge.and_then(|p|p.field(self.now,strength*self.mix*settings.brightness())),mix:if self.reduced{0.0}else{self.mix as f32},spread:self.spread as f32,
            loop_bloom:(envelope.bloom*self.mix*strength) as f32,loop_front:envelope.front as f32,
            loop_end:self.awakening_kind.target(g) as f32,loop_feather:self.awakening_kind.feather(g) as f32,
            loop_ratio:g.loop_ratio() as f32,length:(horizontal+vertical) as f32,softness:g.softness as f32}
    }
}
pub struct Frame{silk:SilkField,trails:TrailMap,surge:Option<SurgeField>,values:Vec<f32>,color:Vec<[f32;3]>,bass_bloom:Vec<f32>,accent_bloom:Vec<f32>,mix:f32,spread:f32,
    loop_bloom:f32,loop_front:f32,loop_end:f32,loop_feather:f32,loop_ratio:f32,length:f32,softness:f32}
impl Frame{
    // The opposite band is not rasterized every steady frame when it has
    // no remaining light. The same check also cheaply hides unused sides.
    pub fn tile_visible(&self,first_steady:usize)->bool{
        !self.trails.levels.is_empty() || self.surge.is_some() || self.loop_bloom>0.0001 || (first_steady<self.values.len()&&
            (self.values[first_steady..].iter().any(|v|*v>0.0001)||self.bass_bloom[first_steady..].iter().any(|v|*v>0.0001)))
    }
    pub fn pixel(&self,mut p:Pixel)->[u8;4]{
        self.silk.deform(&mut p,self.loop_ratio);
        let base=self.base_pixel(p);
        if self.trails.levels.is_empty()||p.loop_opacity<=0.0&&p.loop_bleed<=0.0{return base}
        let d=(p.loop_along/self.loop_ratio).clamp(0.0,1.0);
        let levels=self.trails.sample(if p.loop_right{d}else{-d});
        // Separate cross sections: wide soft bass and a narrower,
        // concentrated high-frequency core. The alpha is composited once.
        let bass=levels[0]*(p.loop_opacity*0.90+p.loop_bleed*0.40);
        let high=levels[1]*(p.loop_opacity*p.loop_opacity*p.loop_opacity+p.loop_bleed*0.15);
        let alpha=bass.max(high).clamp(0.0,0.96);
        if alpha<0.001{return base}
        let over=|value:u8|(255.0*alpha+value as f32*(1.0-alpha)).round().clamp(0.0,255.0) as u8;
        [over(base[0]),over(base[1]),over(base[2]),over(base[3])]
    }
    fn base_pixel(&self,p:Pixel)->[u8;4]{
        let base_present=p.opacity>0.0||p.bleed>0.0;
        let loop_present=(self.loop_bloom>0.0||self.surge.is_some())&&(p.loop_opacity>0.0||p.loop_bleed>0.0);
        if !base_present&&!loop_present{return [0;4]}
        let interp=|v:&[f32]|v[p.index]+(v[p.index+1]-v[p.index])*p.fraction;
        let smooth=|x:f32|{let x=x.clamp(0.0,1.0);x*x*(3.0-2.0*x)};
        let mut base=0.0;let mut local=0.0;
        if base_present{
            let beat=interp(&self.bass_bloom);let v=interp(&self.values);
            let flow=(v*2.0).clamp(0.0,1.0);
            let along=(p.index as f32+p.fraction)/(self.values.len()-1) as f32;
            let front=(self.spread*1.3-along+0.12)/0.24;
            let reveal=smooth(front)*smooth((1.0-along)*self.length/(100.0+40.0*self.softness));
            let profile=p.opacity*(1.0-self.mix)+(p.opacity.powi(3)*(0.30-0.15*flow)+p.opacity.sqrt()*(0.70+0.15*flow))*self.mix;
            let veil=v*p.bleed*(1.0-p.opacity)*(0.055+0.18*self.softness);
            base=(v*profile+veil)*reveal;
            // Same steady bass crest, same alpha headroom and timing.
            let bass_local=(p.opacity*0.55+p.bleed*1.5)*beat*0.26;
            let accent_local=(p.opacity*0.50+p.bleed*1.0)*interp(&self.accent_bloom)*0.38;
            local=bass_local.max(accent_local)*reveal;
        }
        let mut transient=0.0;
        if loop_present{
            let reveal=smooth((self.loop_front*1.3-p.loop_along+0.12)/0.24);
            let awakening=awakening_shape(p.loop_along,self.loop_front);
            // No fade at the opposite center; the fronts are one shared
            // field there and meet without double compositing or a seam.
            let stop=if self.loop_feather>0.0{smooth((self.loop_end+self.loop_feather-p.loop_along)/self.loop_feather)}else{1.0};
            transient=(p.loop_bleed+(p.loop_opacity+p.loop_bleed*1.5)*awakening)*self.loop_bloom*0.25*reveal*stop;
            if let Some(surge)=self.surge{
                let level=surge.value((p.loop_along/self.loop_ratio).clamp(0.0,1.0));
                let glow=(p.loop_opacity*0.86+p.loop_bleed*0.85)*level;
                // Only the moving accent uses the remaining alpha headroom.
                // The ordinary trace and launch wave are untouched.
                transient=transient.max(glow.clamp(0.0,0.85)*(1.0-base.clamp(0.0,1.0)));
            }
        }
        let joined=base+transient;
        let a=((joined+(1.0-joined.clamp(0.0,1.0))*local)*255.0).round().clamp(0.0,255.0) as u8;
        if a==0{return [0;4]}
        let share=(transient/(base+transient+local).max(0.000001)).clamp(0.0,1.0);
        let opacity=p.opacity*(1.0-share)+p.loop_opacity*share;
        let tint=(self.mix*(0.35+0.55*(1.0-opacity))).clamp(0.0,1.0);
        if share<=0.0{
            // Exactly the previous steady-state color interpolation.
            let c=|i:usize|{
                let c=self.color[p.index][i]+(self.color[p.index+1][i]-self.color[p.index][i])*p.fraction;
                (a as f32*(1.0-tint+tint*c)).round().clamp(0.0,a as f32) as u8};
            return [c(2),c(1),c(0),a];
        }
        let loop_loc=(p.loop_along/self.loop_ratio).clamp(0.0,1.0)*(self.color.len()-1) as f32;
        let li=(loop_loc.floor() as usize).min(self.color.len()-2);
        let lf=(loop_loc-li as f32).clamp(0.0,1.0);
        let c=|i:usize|{
            let old=self.color[p.index][i]+(self.color[p.index+1][i]-self.color[p.index][i])*p.fraction;
            let ring=self.color[li][i]+(self.color[li+1][i]-self.color[li][i])*lf;
            let c=old*(1.0-share)+ring*share;
            (a as f32*(1.0-tint+tint*c)).round().clamp(0.0,a as f32) as u8};
        [c(2),c(1),c(0),a] // Windows DIB BGRA
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    #[test]fn silk_is_bounded_and_closes_the_perimeter(){
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<Pixel>(),40);
        let g=Geometry::new(1536.0,864.0,28.0,Settings::default());
        let a=SilkField::new(g,1.37,[1.0;3]);
        let b=SilkField::new(g,1.57,[1.0;3]);
        assert_eq!(a.sample(-1.0),a.sample(1.0));
        assert!((a.sample(-0.00001)-a.sample(0.00001)).abs()<0.02);
        assert!((a.sample(-0.99999)-a.sample(0.99999)).abs()<0.02);
        assert!(a.displacement.iter().all(|v|v.abs()<=3.0));
        assert!(a.displacement.iter().zip(&b.displacement).any(|(x,y)|(x-y).abs()>0.25));
        assert!(SilkField::new(g,1.0,[0.0;3]).displacement.is_empty());
    }

    #[test]fn silk_preserves_core_and_fixed_support_including_corrected_corners(){
        for dissolve in [0,9,10,75,100]{
            let settings=Settings{top:true,inset:0,bloom:5,edge_dissolve:dissolve,..Settings::default()};
            let g=Geometry::new(1536.0,864.0,28.0,settings);
            let field=SilkField{displacement:vec![3.0,3.0]};
            let narrow=SilkField{displacement:vec![-3.0,-3.0]};
            let ratio=g.loop_ratio() as f32;
            let mut changed=0;
            for py in 0..100{for px in 0..100{
                let p=g.sample((px as f64+0.5)/1.25,(py as f64+0.5)/1.25);
                let mut wide=p;let mut thin=p;
                field.deform(&mut wide,ratio);narrow.deform(&mut thin,ratio);
                assert_eq!(wide.opacity,p.opacity);assert_eq!(wide.loop_opacity,p.loop_opacity);
                assert_eq!(thin.opacity,p.opacity);
                assert_eq!(wide.index,p.index);assert_eq!(wide.fraction,p.fraction);
                assert!(wide.bleed>=p.bleed&&thin.bleed<=p.bleed);
                assert!(wide.bleed<=1.0&&thin.bleed>=0.0);
                if p.bleed==0.0{assert_eq!(wide.bleed,0.0);assert_eq!(thin.bleed,0.0);}
                if wide.bleed>p.bleed+0.0001{changed+=1;}
            }}
            assert!(changed>0);
            let core=g.sample(g.width*0.5,g.center());
            assert_eq!(core.silk_slope,0);
            let outside=g.sample(g.width*0.5,g.inset+g.bloom+g.feather()+0.1);
            assert_eq!(outside.silk_slope,0);
            let mut p=outside;field.deform(&mut p,ratio);assert_eq!(p.bleed,0.0);
            // Both sides of the existing corner tangent must remain continuous.
            for depth in [0.0,g.bloom/2.0,g.curve()*0.9]{
                let x=g.center()+depth;
                let mut a=g.sample(x,g.radius-0.001);
                let mut b=g.sample(x,g.radius+0.001);
                field.deform(&mut a,ratio);field.deform(&mut b,ratio);
                assert!((a.bleed-b.bleed).abs()<0.001);
            }
        }
    }

    #[test]fn silk_changes_the_visible_shoulder_without_changing_trail_timing(){
        let on=Settings{silk_undulation:true,trail_resonance:true,intensity:100,..Settings::default()};
        let off=Settings{silk_undulation:false,..on};
        let g=Geometry::new(1536.0,864.0,28.0,on);
        let mut m=Motion::default();
        m.activation=1.0;m.mix=1.0;m.spread=1.0;m.now=0.4;
        m.bass=0.8;m.mid=0.8;m.treble=0.8;m.trail_mode=true;
        m.silk.bands=[1.0;3];
        m.trails.push(Trail{birth:0.0,impact:1.0,kind:TrailKind::Bass});
        let a=m.frame(g,on);let b=m.frame(g,off);
        assert_eq!(a.values,b.values);assert_eq!(a.bass_bloom,b.bass_bloom);
        assert_eq!(a.accent_bloom,b.accent_bloom);assert_eq!(a.trails.levels,b.trails.levels);
        let mut changed=0;
        for x in (80..1450).step_by(5){
            let core=g.sample(x as f64,g.height-g.center());
            assert_eq!(a.pixel(core),b.pixel(core));
            for depth in 10..35{
                let p=g.sample(x as f64,g.height-depth as f64);
                if a.pixel(p)!=b.pixel(p){changed+=1;}
            }
        }
        assert!(changed>0,"Silk must alter the rendered inward shoulder");
    }

    #[test]fn silk_releases_to_zero_and_respects_opt_out_and_reduced_motion(){
        let mut m=Motion::default();
        let on=Settings{silk_undulation:true,..Settings::default()};
        let mut reading=Reading{bass:0.9,mid:0.7,treble:0.6,rms:0.04,..Reading::default()};
        let g=Geometry::new(1536.0,864.0,28.0,on);
        for _ in 0..10{
            reading.timestamp=Some(Instant::now());m.advance(reading,0.016,true,on,false);
        }
        assert!(m.silk.bands[0]>0.5);
        assert!(!m.frame(g,on).silk.displacement.is_empty());
        let off=Settings{silk_undulation:false,..on};
        assert!(m.frame(g,off).silk.displacement.is_empty());
        // With the same frame and a disabled field, the old renderer is exact.
        let f=m.frame(g,off);
        for x in [20.0,40.0,400.0,768.0]{
            let p=g.sample(x,g.height-12.0);
            assert_eq!(f.pixel(p),f.base_pixel(p));
        }
        let peak=m.silk.bands[0];m.advance(Reading::default(),0.05,true,on,false);
        assert!(m.silk.bands[0]<peak&&m.silk.bands[0]>0.0);
        for _ in 0..100{m.advance(Reading::default(),0.05,true,on,false);}
        assert_eq!(m.silk.bands,[0.0;3]);assert!(m.frame(g,on).silk.displacement.is_empty());
        reading.timestamp=Some(Instant::now());m.advance(reading,0.05,true,on,true);
        assert!(m.frame(g,on).silk.displacement.is_empty());
        m.advance(reading,0.05,false,on,false);
        assert!(m.frame(g,on).silk.displacement.is_empty());
    }

    #[test]fn center_out_bass_emerges_to_full_corner_strength(){
        let settings=Settings::default();
        let horizontal=950.0_f64;let length=1600.0_f64;let limit=450.0_f64;
        let p=BassAwakening::new(0.0,1.0,settings);
        let corner=horizontal/length;
        let age=p.travel*(horizontal/(horizontal+limit)).sqrt();
        let field=p.field(age,horizontal,length,limit,80.0,550.0).unwrap();
        assert_eq!(field.value(-horizontal,0.0),0.0);
        // At its corner arrival, the gain is 100% and the previous
        // contour intensity is preserved, including the side feather.
        let original=unit(awakening_shape(corner as f32,field.front) as f64*field.opacity)
            *side_dissolve(0.0,field.limit,field.fade,field.end,0.34);
        assert!((field.value(0.0,corner)-original).abs()<0.000001);
        assert!(original>0.20);
        let mut prior=0.0;
        for i in 0..=100{
            let f=i as f64/100.0;
            let gain=ease(f);
            assert!(gain>=prior);prior=gain;
        }
        assert_eq!(prior,1.0);
        // Early center-adjacent launch should be barely visible.
        let early=p.field(0.14,horizontal,length,limit,80.0,550.0).unwrap();
        assert!(early.value(-horizontal+30.0,30.0/length)<0.01);
    }

    #[test]fn trail_bass_uses_the_same_spatial_emergence_without_dimming_treble(){
        let settings=Settings{trail_resonance:true,..Settings::default()};
        let g=Geometry::new(1536.0,864.0,28.0,settings);
        let bass=Trail{birth:0.0,impact:1.0,kind:TrailKind::Bass};
        let high=Trail{birth:0.10,impact:0.9,kind:TrailKind::High(2)};
        let now=0.20;
        let bass_field=bass.field(now,g,settings,1.0).unwrap();
        let high_field=high.field(now,g,settings,1.0).unwrap();
        let map=TrailMap::new(&[bass,high],now,g,settings,1.0);
        assert_eq!(map.sample(0.0)[0],0.0);
        assert_eq!(map.sample(-1.0),map.sample(1.0));
        let count=map.levels.len()-1;
        assert_eq!(count%2,0);
        let mut seen_bass=false;let mut seen_high=false;
        for i in 0..count{
            let pos=(i as f64/count as f64*2.0-1.0)*g.loop_length();
            let raw=bass_field.level(pos);
            let expected=raw*ease(pos.abs()/g.horizontal());
            assert!((map.levels[i][0] as f64-expected).abs()<0.000001);
            assert!((map.levels[i][1] as f64-high_field.level(pos)).abs()<0.000001);
            seen_bass|=expected>0.1;seen_high|=high_field.level(pos)>0.1;
        }
        assert!(seen_bass&&seen_high);
    }

    #[test] fn trail_heads_outshine_tails_and_bass_reach_tracks_impact(){
        let settings=Settings{trail_resonance:true,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,32.0,settings);
        let strong=Trail{birth:0.0,impact:1.0,kind:TrailKind::Bass};
        let weak=Trail{impact:0.2,..strong};
        let field=strong.field(0.35,g,settings,1.0).unwrap();
        let low=weak.field(0.35,g,settings,1.0).unwrap();
        assert!(field.head>low.head);
        assert!(field.level(field.head)>field.level(field.head-field.tail*0.4)*2.0);
        assert_eq!(field.level(field.head),field.level(-field.head));
        assert_eq!(field.level(field.head+field.width*2.0),0.0);
        assert!(strong.field(strong.life(),g,settings,1.0).is_none());
        assert!(strong.field(0.35,g,Settings{trail_bass:0,..settings},1.0).is_none());
        let drop=Trail{kind:TrailKind::Drop,..strong}.field(0.84,g,settings,1.0).unwrap();
        assert!((drop.head-g.loop_length()).abs()<0.00001);
    }
    #[test] fn treble_trail_uses_opposite_edge_and_closes_ring(){
        let settings=Settings{trail_resonance:true,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,32.0,settings);
        let high=Trail{birth:0.0,impact:0.95,kind:TrailKind::High(2)};
        let f=high.field(0.08,g,settings,1.0).unwrap();
        let pos=(f.origin+f.dir*f.head+f.half).rem_euclid(f.half*2.0)-f.half;
        assert!(pos.abs()>f.half-g.width*0.5);
        assert!(f.level(pos)>0.1);
        assert_eq!(f.level(0.0),0.0);
        assert!(f.width<10.0&&high.life()<0.30);
        let map=TrailMap::new(&[high],0.08,g,settings,1.0);
        assert_eq!(map.sample(-1.0),map.sample(1.0));
        assert!(map.sample((pos/f.half) as f32)[1]>0.10);
        assert!(map.levels.iter().all(|v|v[0]==0.0));
        assert!(high.field(0.08,g,Settings{trail_high:0,..settings},1.0).is_none());
        // Position the actual Windows lookup on the opposite flat edge.
        let x=if pos>=0.0{g.width*0.5+f.half-pos}else{g.width*0.5-f.half-pos};
        let p=g.sample(x,g.center());
        let signed=p.loop_along/g.loop_ratio() as f32*if p.loop_right{1.0}else{-1.0};
        assert!((signed-pos as f32/f.half as f32).abs()<0.001);
        assert!(map.sample(signed)[1]>0.10);
    }
    #[test] fn live_trail_mode_keeps_events_independent_and_respects_motion_preferences(){
        let mut m=Motion::default();
        let settings=Settings{trail_resonance:true,..Settings::default()};
        let mut reading=Reading{rms:0.1,bass:0.5,adaptive_bass:0.5,bass_hit_impact:0.9,bass_hit_confidence:0.95,
            accent_impact:[0.7,0.9],..Reading::default()};
        let step=|m:&mut Motion,r:&mut Reading,s:Settings,reduced:bool|{
            r.timestamp=Some(Instant::now());m.advance(*r,1.0/60.0,true,s,reduced);
        };
        for _ in 0..150{step(&mut m,&mut reading,settings,false);}
        assert!(m.trails.is_empty()); // no synthetic beat timer
        reading.bass_hit_serial=1;reading.accent_serial[1]=1;
        step(&mut m,&mut reading,settings,false);
        assert_eq!(m.trails.len(),2);assert!(m.bass_awakenings.is_empty());
        for _ in 0..15{step(&mut m,&mut reading,settings,false);}
        let birth=m.trails[0].birth;
        reading.bass_hit_serial=2;step(&mut m,&mut reading,settings,false);
        assert_eq!(m.trails.iter().filter(|p|!p.high()).count(),2);
        assert_eq!(m.trails[0].birth,birth);
        let g=Geometry::new(1920.0,1080.0,32.0,settings);
        let frame=m.frame(g,settings);assert!(!frame.trails.levels.is_empty());
        assert!(frame.tile_visible(usize::MAX));
        let p=frame.pixel(g.sample(g.width*0.5,g.height-g.center()));
        assert_eq!(p[0],p[1]);assert_eq!(p[1],p[2]);assert!(p[2]<=p[3]);
        assert_eq!(frame.pixel(g.sample(g.width*0.5,g.height*0.5)),[0;4]);
        step(&mut m,&mut reading,settings,true);assert!(m.trails.is_empty());
        step(&mut m,&mut reading,settings,false);assert!(m.trails.is_empty());
        reading.bass_hit_serial=3;reading.accent_serial[1]=2;
        step(&mut m,&mut reading,Settings{trail_resonance:false,..settings},false);
        assert!(m.trails.is_empty());
        step(&mut m,&mut reading,settings,false);assert!(m.trails.is_empty());
        for _ in 0..300{m.advance(Reading::default(),1.0/60.0,true,settings,false);}
        assert!(!m.visible());
    }
    #[test] fn trail_budget_is_separate_per_band(){
        let mut trails=Vec::new();
        for i in 0..20{
            push_trail(&mut trails,Trail{birth:i as f64,impact:0.8,kind:TrailKind::Bass});
            push_trail(&mut trails,Trail{birth:i as f64,impact:0.8,kind:TrailKind::High(i)});
        }
        assert_eq!(trails.len(),12);
        assert_eq!(trails.iter().filter(|p|p.high()).count(),6);
        assert!(trails.iter().all(|p|p.birth>=14.0));
    }
    #[test]fn filter_separation(){
        for (f,band) in [(80.0,0),(900.0,1),(6500.0,2)]{
            let mut c=Channel::new(48000.0);let mut e=Energy::default();
            for i in 0..24000{let x=c.process(0.2*(2.0*PI*f*i as f64/48000.0).sin());if i>=12000{e.add(x)}}
            let a=[e.bass,e.mid,e.treble];assert!(a[band]>8.0*a[(band+1)%3].max(a[(band+2)%3]));
        }
    }
    #[test]fn real_onset_not_periodic(){
        let mut m=Meter::default();m.update(Energy::default(),0.05,0.0);assert_eq!(m.reading.serial,0);
        let hit=Energy{bass:0.2,rms:0.2,..Energy::default()};m.update(hit,0.05,1.0);
        assert_eq!(m.reading.serial,1);assert!(m.reading.impact>0.9);
        for i in 1..100{m.update(hit,0.05,1.0+i as f64*0.05)}
        assert_eq!(m.reading.serial,1);assert_eq!(m.reading.adaptive_serial,1);assert_eq!(m.reading.bass_hit_serial,1);
    }
    #[test]fn geometry_continuous_and_mirrored(){
        let o=Settings{top:true,..Settings::default()};let g=Geometry::new(1440.0,900.0,25.0,o);
        let x=g.center();let a=g.sample(x,g.radius-0.001);let b=g.sample(x,g.radius+0.001);
        assert!((a.opacity-b.opacity).abs()<0.001);assert!((a.index as f32+a.fraction-b.index as f32-b.fraction).abs()<0.01);
        let bottom=Geometry{top:false,..g};let p=bottom.sample(x,g.height-g.radius+0.001);assert_eq!(a.index,p.index);
    }
    #[test]fn activation_and_release(){
        let mut motion=Motion::default();let settings=Settings::default();
        let reading=Reading{rms:0.1,bass:0.8,mid:0.4,treble:0.2,timestamp:Some(Instant::now()),serial:1,impact:0.8,..Reading::default()};
        motion.advance(reading,1.0/60.0,true,settings,false);assert_eq!(motion.spread,0.0);
        for _ in 0..96{motion.advance(reading,1.0/60.0,true,settings,false);}
        assert!(motion.spread>0.99);
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let frame=motion.frame(g,settings);let pixel=frame.pixel(g.sample(960.0,1080.0-g.center()));
        assert!(pixel[3]>0&&pixel[..3].iter().all(|&v|v<=pixel[3]));
        for _ in 0..420{motion.advance(Reading::default(),1.0/60.0,true,settings,false);}
        assert!(!motion.visible());
    }
    #[test] fn bass_awakening_crest_accelerates_and_dissolves(){
        let p=BassAwakening::new(0.0,1.0,Settings::default());
        let field=|age:f64|p.field(age,1000.0,2000.0,450.0,80.0,650.0).unwrap();
        let a=field(0.35*p.travel);let b=field(0.75*p.travel);
        assert!((a.front as f64-(1450.0/2000.0)*0.35_f64.powi(2)).abs()<0.000001);
        assert!(b.front>a.front+0.25);
        assert_eq!(field(0.0).opacity,0.0);
        assert!(p.field(p.lifetime()+0.01,1000.0,2000.0,450.0,80.0,650.0).is_none());
    }
    #[test] fn bass_awakening_repeats_real_hits_without_restarting_activation(){
        let mut m=Motion::default();let settings=Settings::default();
        let mut reading=Reading{rms:0.1,bass:0.5,adaptive_bass:0.5,adaptive_impact:0.8,bass_hit_impact:0.8,bass_hit_confidence:0.9,..Reading::default()};
        let step=|m:&mut Motion,r:&mut Reading,s:Settings,reduced:bool|{
            r.timestamp=Some(Instant::now());m.advance(*r,1.0/60.0,true,s,reduced);
        };
        for _ in 0..140{step(&mut m,&mut reading,settings,false);}
        assert_eq!(m.spread,1.0);assert!(m.bass_awakenings.is_empty());
        reading.adaptive_serial=1;reading.bass_hit_serial=1;step(&mut m,&mut reading,settings,false);
        let birth=m.bass_awakenings[0].birth;
        for _ in 0..18{step(&mut m,&mut reading,settings,false);}
        assert_eq!(m.bass_awakenings.len(),1);assert_eq!(m.spread,1.0);
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let frame=m.frame(g,settings);
        assert!(frame.bass_bloom.iter().any(|v|*v>0.005));
        assert_eq!(frame.bass_bloom[0],0.0); // transparent launch, not an immediate bright pulse
        assert!(frame.bass_bloom[g.samples()-1]<0.001);
        reading.adaptive_serial=2;reading.bass_hit_serial=2;step(&mut m,&mut reading,settings,false);
        assert_eq!(m.bass_awakenings.len(),2);assert_eq!(m.bass_awakenings[0].birth,birth);
        assert_eq!(m.spread,1.0);
        step(&mut m,&mut reading,settings,true);assert!(m.bass_awakenings.is_empty());
        reading.adaptive_serial=3;reading.bass_hit_serial=3;step(&mut m,&mut reading,Settings{bass_awakening:false,..settings},false);
        assert!(m.bass_awakenings.is_empty());
    }

    #[test] fn feather_tiles_are_disjoint_and_cover_the_corner(){
        for scale in [1.0,1.25,1.5,2.0]{
            for top in [true,false]{
                let settings=Settings{top,..Settings::default()};
                let g=Geometry::new(1920.0/scale,1080.0/scale,16.0,settings);
                let tiles=tile_rects(g,1920,1080,scale);
                for (i,&(x,y,w,h)) in tiles.iter().enumerate(){
                    assert!(x>=0&&y>=0&&x+w<=1920&&y+h<=1080);
                    for &(xx,yy,ww,hh) in &tiles[i+1..]{
                        assert!(x+w<=xx||xx+ww<=x||y+h<=yy||yy+hh<=y);
                    }
                }
                let (x,y,w,h)=tiles[0];
                assert_eq!((x,w),(tiles[1].2,1920-2*tiles[1].2));
                assert!(h as f64/scale>=g.radius);
                assert_eq!(if top{y}else{y+h},if top{0}else{1080});
                // No horizontal window boundary crosses either corner or
                // side feather, whether the active anchor is top or bottom.
                for &(sx,sy,sw,sh) in &tiles[1..3]{
                    assert_eq!((sy,sh),(0,1080));
                    assert!(sw as f64/scale>=g.radius.max(g.inset+g.bloom+g.feather()));
                    assert!(sx==0||sx+sw==1920);
                }
                // Each point with nonzero feather support has a single tile, now including both anchor bands.
                for py in (0..1080).step_by(5){
                    for px in (0..100).step_by(3){
                        let p=g.sample((px as f64+0.5)/scale,(py as f64+0.5)/scale);
                        if p.opacity>0.0||p.bleed>0.0||p.loop_opacity>0.0||p.loop_bleed>0.0{
                            assert_eq!(tiles.iter().filter(|&&(x,y,w,h)|px>=x&&px<x+w&&py>=y&&py<y+h).count(),1);
                        }
                    }
                }
            }
        }
    }
    #[test] fn feather_is_smooth_and_zero_at_outer_support(){
        let g=Geometry::new(1920.0,1080.0,25.0,Settings{top:true,..Settings::default()});
        let mut last=1.0;
        for i in 0..=100{
            let p=g.sample(960.0,g.center()+i as f64*(g.bloom/2.0+g.feather())/100.0);
            assert!(p.bleed<=last+0.00001);last=p.bleed;
        }
        assert!(last<0.000001);
        let a=g.sample(g.radius+20.0,g.radius+20.0-0.001);
        let b=g.sample(g.radius+20.0,g.radius+20.0+0.001);
        assert!((a.bleed-b.bleed).abs()<0.001);
        assert!((a.index as f32+a.fraction-b.index as f32-b.fraction).abs()<0.02);
    }

    #[test]fn inner_corner_feather_has_no_projection_pinch(){
        for (radius,inset,bloom,dissolve) in [(12.0,0,3,0),(25.0,2,7,75),(32.0,4,10,100)]{
            let g=Geometry::new(1920.0,1080.0,radius,Settings{top:true,inset,bloom,edge_dissolve:dissolve,..Settings::default()});
            let r=g.radius;let eps=0.001;
            let (center,_,alpha)=g.project(r,r).unwrap();
            assert!(center.abs()<1e-9);
            // All directions must converge to the same corner coordinate.
            for dx in [-eps,0.0,eps]{for dy in [-eps,0.0,eps]{
                let (s,_,bleed)=g.project(r+dx,r+dy).unwrap();
                assert!((s-center).abs()<0.02);
                assert!((bleed-alpha).abs()<0.001);
            }}
            // At the arc/straight tangent, compare first derivatives on
            // both sides at multiple depths, including the inner feather.
            for depth in [0.0,g.bloom/2.0,g.curve()*0.5,g.curve()*0.9]{
                let x=g.center()+depth;
                let (a,_,aa)=g.project(x,r-eps).unwrap();
                let (b,_,bb)=g.project(x,r).unwrap();
                let (c,_,cc)=g.project(x,r+eps).unwrap();
                assert!(((c-b)-(b-a)).abs()/eps<0.01);
                assert!(((cc-bb)-(bb-aa)).abs()/eps<0.001);
            }
            let (a,_,aa)=g.project(r+2.0,r+2.0-eps).unwrap();
            let (b,_,bb)=g.project(r+2.0,r+2.0).unwrap();
            let (c,_,cc)=g.project(r+2.0,r+2.0+eps).unwrap();
            assert!(((c-b)-(b-a)).abs()/eps<0.01);
            assert!(((cc-bb)-(bb-aa)).abs()/eps<0.001);
            for (x,y) in [(r-eps,r-eps),(r+2.0,r+3.0),(r-3.0,r+2.0),(g.center(),r+100.0)]{
                let (s,p,a)=g.project(x,y).unwrap();
                let (mirror,mp,ma)=g.project(y,x).unwrap();
                assert!((s+mirror).abs()<1e-8&&(p-mp).abs()<1e-8&&(a-ma).abs()<1e-8);
                let pixel=g.sample(x,y);
                let steady=(pixel.index as f64+pixel.fraction as f64)/(g.samples()-1) as f64;
                assert!((steady-pixel.loop_along as f64).abs()<1e-6);
                assert_eq!(pixel.bleed,pixel.loop_bleed);
            }
            // The straight edge and the physical arc centerline stay exact.
            assert!((g.project(g.center(),r+100.0).unwrap().0-(g.half_arc()+100.0)).abs()<1e-9);
            let angle=PI/8.0;
            let (s,p,_)=g.project(r-g.curve()*angle.cos(),r-g.curve()*angle.sin()).unwrap();
            assert!((s-(PI/4.0-angle)*g.curve()).abs()<1e-9&&p>0.999999);
        }
    }

    #[test]fn corner_dissolve_fills_only_the_cached_inner_feather(){
        // Reproduce the reported 1920x1080 display at 125% DPI.
        for dissolve in [0,9,10,25,75,100]{
            let g=Geometry::new(1536.0,864.0,28.0,Settings{top:true,inset:0,bloom:5,
                edge_dissolve:dissolve,..Settings::default()});
            let legacy=Geometry{corner_fill:false,..g};
            let r=g.radius;
            let mut changed=0;
            for py in 0..100{for px in 0..100{
                let x=(px as f64+0.5)/1.25;let y=(py as f64+0.5)/1.25;
                match (g.project(x,y),legacy.project(x,y)){
                    (Some((s,p,b)),Some((old_s,old_p,old_b)))=>{
                        assert_eq!(s,old_s);assert_eq!(p,old_p);
                        assert!(b>=old_b-1e-12,"dissolve {dissolve} at ({x},{y})");
                        if p>0.0||((x-y).abs()>=(g.curve()*0.8).max(1.0).min(g.feather())){
                            assert_eq!(b,old_b);
                        }else if b>old_b+1e-6{changed+=1;}
                    },
                    (None,None)=>{},
                    _=>panic!("corner fill must not expand the existing perimeter support"),
                }
            }}
            if dissolve>=10{
                assert!(g.project(r,r).unwrap().2>legacy.project(r,r).unwrap().2);
                assert!(changed>0);
            }
            let limit=g.inset+g.bloom+g.feather();
            assert!(g.project(limit,limit).is_none());
            let (_,_,fade)=g.project(limit-0.001,limit-0.001).unwrap();
            assert!(fade<0.00001);
        }
    }

    #[test]fn perimeter_connects_both_fronts_at_opposite_center(){
        let settings=Settings{top:false,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let y=g.center();let start=g.sample(g.width*0.5,g.height-y);
        let center=g.sample(g.width*0.5,y);
        assert!(start.loop_along<0.001);
        assert!((center.loop_along-g.loop_ratio() as f32).abs()<0.001);
        assert!(center.loop_opacity>0.99&&center.opacity==0.0);
        let left=g.sample(y,g.height*0.5-0.001);let right=g.sample(y,g.height*0.5+0.001);
        assert!((left.loop_along-right.loop_along).abs()<0.0001);
        let feather_a=g.sample(g.radius+6.0,g.height*0.5-0.001);
        let feather_b=g.sample(g.radius+6.0,g.height*0.5+0.001);
        assert!((feather_a.loop_along-feather_b.loop_along).abs()<0.0001);
        let (mut m,reading)=(Motion::default(),Reading{rms:0.1,bass:0.65,adaptive_bass:0.65,mid:0.5,treble:0.3,..Reading::default()});
        let advance=|m:&mut Motion|m.advance(Reading{timestamp:Some(Instant::now()),..reading},1.0/60.0,true,settings,false);
        advance(&mut m);assert_eq!(m.frame(g,settings).pixel(center)[3],0);
        let duration=ORIGINAL_SWEEP*g.loop_ratio().sqrt();
        for _ in 0..(duration*60.0).ceil() as usize{advance(&mut m);}
        let crest=m.frame(g,settings);let p=crest.pixel(center);
        assert!(p[3]>20&&p[..3].iter().all(|&c|c<=p[3]));
        let a=crest.pixel(g.sample(g.width*0.5-0.1,y));
        let b=crest.pixel(g.sample(g.width*0.5+0.1,y));assert_eq!(a,b);
        for _ in 0..240{advance(&mut m);}
        assert_eq!(m.frame(g,settings).pixel(center),[0;4]);
    }
    #[test]fn midpoint_settles_smoothly_to_preferences(){
        let settings=Settings{side_reach:22,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let close=ORIGINAL_SWEEP*g.loop_ratio().sqrt();
        let end=close+LOOP_RELEASE;
        let preferred=g.half_arc()+(g.vertical()-g.half_arc())*0.22;
        let early=AwakeningEnvelope::new(g,Some(0.80),false);
        assert!((early.front-0.25).abs()<1e-8); // original 1.6 s quadratic front
        let hold=AwakeningEnvelope::new(g,Some(end),false);
        assert!(hold.side_limit(g,0.22)>=g.half_arc()+g.height*0.5-g.radius);
        let mut old=hold.side_limit(g,0.22);
        for i in 1..=120{
            let frame=AwakeningEnvelope::new(g,Some(end+SIDE_SETTLE*i as f64/120.0),false);
            let limit=frame.side_limit(g,0.22);assert!(limit<=old+0.00001&&limit>=preferred-0.00001);old=limit;
        }
        assert!((old-preferred).abs()<0.00001);
        let high=AwakeningEnvelope::new(g,Some(0.2),false).side_limit(g,0.85);
        assert!((high-(g.half_arc()+(g.vertical()-g.half_arc())*0.85)).abs()<0.00001);
        let reduced=AwakeningEnvelope::new(g,Some(0.4),true);
        assert_eq!(reduced.bloom,0.0);assert_eq!(reduced.side_boost,0.0);
        assert!((reduced.side_limit(g,0.22)-preferred).abs()<0.00001);
    }

    #[test]fn midpoint_glow_is_visible_then_returns_to_saved_reach(){
        let settings=Settings{side_reach:22,intensity:44,profile:2,inset:0,bloom:5,edge_dissolve:100,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let mut m=Motion::default();
        let advance=|m:&mut Motion|m.advance(Reading{timestamp:Some(Instant::now()),rms:0.1,bass:0.75,adaptive_bass:0.75,mid:0.5,treble:0.3,..Reading::default()},1.0/60.0,true,settings,false);
        let close=ORIGINAL_SWEEP*g.loop_ratio().sqrt()+LOOP_RELEASE;
        advance(&mut m);for _ in 0..(close*60.0).ceil() as usize{advance(&mut m);}
        let mid=g.sample(g.center(),g.height*0.5);
        let a=m.frame(g,settings).pixel(mid)[3];
        assert!(a>12);
        // Once the transient has finished, the original preference is
        // reached smoothly and remains the same saved value.
        for _ in 0..((SIDE_SETTLE*60.0).ceil() as usize+5){advance(&mut m);}
        assert_eq!(m.frame(g,settings).pixel(mid)[3],0);
        assert!((m.side_reach-0.22).abs()<0.000001);
        assert_eq!(settings.side_reach,22);
    }

    #[test]fn bass_gate_rejects_mid_treble_leakage_and_held_note_fluctuations(){
        let mut meter=Meter::default();
        // Level changes in a mid/high-heavy signal may trigger the old
        // adaptive reference, but they have no genuine bass significance.
        for i in 0..100{
            let raw=if i%10==0{0.006}else{0.001};
            meter.update(Energy{bass:raw,mid:0.07,treble:0.05,rms:0.09},0.02,i as f64*0.02);
        }
        assert_eq!(meter.reading.bass_hit_serial,0);
        let strong=Energy{bass:0.075,mid:0.025,treble:0.015,rms:0.085};
        meter.update(strong,0.02,2.1);
        assert_eq!(meter.reading.bass_hit_serial,1);
        assert!(meter.reading.bass_hit_confidence>=0.60);
        for i in 1..100{
            let raw=if i%5==0{0.075}else{0.065};
            meter.update(Energy{bass:raw,..strong},0.02,2.1+i as f64*0.02);
        }
        assert_eq!(meter.reading.bass_hit_serial,1);
        for i in 0..4{
            meter.update(Energy{bass:0.003,mid:0.03,treble:0.015,rms:0.035},0.02,4.2+i as f64*0.02);
        }
        meter.update(strong,0.02,4.3);
        assert_eq!(meter.reading.bass_hit_serial,2);
    }
    #[test]fn adjustable_threshold_consumes_each_hit_and_leaves_steady_meter_live(){
        let mut m=Motion::default();let mut settings=Settings{bass_threshold:65,..Settings::default()};
        let mut r=Reading{rms:0.09,bass:0.55,mid:0.50,treble:0.30,adaptive_bass:0.55,
            bass_hit_confidence:0.58,bass_hit_impact:0.72,..Reading::default()};
        let step=|m:&mut Motion,r:&mut Reading,s:Settings|{r.timestamp=Some(Instant::now());m.advance(*r,1.0/60.0,true,s,false);};
        for _ in 0..120{step(&mut m,&mut r,settings);}
        r.bass_hit_serial=1;r.adaptive_serial=1;r.adaptive_impact=0.7;step(&mut m,&mut r,settings);
        assert!(m.bass_awakenings.is_empty()&&m.pulses.is_empty());
        assert!(m.intelligence.sustain>0.5);
        settings.bass_threshold=50;step(&mut m,&mut r,settings);
        assert!(m.bass_awakenings.is_empty()); // no retroactive wave
        r.bass_hit_serial=2;step(&mut m,&mut r,settings);assert_eq!(m.bass_awakenings.len(),1);
        r.bass_hit_serial=3;step(&mut m,&mut r,settings);assert_eq!(m.bass_awakenings.len(),1);
        for _ in 0..15{step(&mut m,&mut r,settings);}
        r.bass_hit_serial=4;r.bass_hit_confidence=0.9;step(&mut m,&mut r,settings);
        assert_eq!(m.bass_awakenings.len(),2);
    }
    #[test]fn fast_separate_kicks_keep_their_own_events(){
        let mut meter=Meter::default();
        let hit=Energy{bass:0.08,mid:0.035,treble:0.015,rms:0.09};
        let quiet=Energy{bass:0.003,mid:0.04,treble:0.02,rms:0.05};
        // 240 ms spacing is real rhythmic bass, not periodic synthesized
        // pulses. A trough and the 220 ms refractory period separate hits.
        for i in 0..12{
            let t=i as f64*0.24;
            meter.update(hit,0.02,t);
            for j in 1..12{meter.update(quiet,0.02,t+j as f64*0.02);}
        }
        assert_eq!(meter.reading.bass_hit_serial,12);
    }

    #[test]fn loudness_requires_sustained_energy_and_releases_gradually(){
        let mut e=EnergyReach::default();let mut now=0.0;
        let mut step=|e:&mut EnergyReach,rms:f64,hit:bool|{
            now+=0.02;e.advance(0.02,now,true,rms,hit,true);
        };
        // A single strong peak, or ordinary loudness, does not lift the sides.
        step(&mut e,0.9,false);
        for _ in 0..30{step(&mut e,0.10,false);}
        assert_eq!(e.boost(),0.0);
        for _ in 0..25{step(&mut e,0.18,false);}
        assert_eq!(e.boost(),0.0);
        for _ in 0..100{step(&mut e,0.18,false);}
        assert!(e.boost()>0.999);
        for _ in 0..80{step(&mut e,0.10,false);}
        assert!(e.boost()>0.80&&e.boost()<1.0);
        for _ in 0..300{step(&mut e,0.10,false);}
        assert_eq!(e.boost(),0.0);
    }
    #[test]fn repeated_bass_lifts_only_a_dim_steady_trace(){
        let settings=Settings{side_reach:22,intensity:44,inset:0,bloom:5,edge_dissolve:100,profile:2,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let mid=g.sample(g.center(),g.height/2.0);
        let anchor=g.sample(g.width/2.0,g.height-g.center());
        let opposite=g.sample(g.width/2.0,g.center());
        let mut m=Motion::default();
        let mut r=Reading{rms:0.09,bass:0.70,adaptive_bass:0.70,mid:0.55,treble:0.40,bass_hit_confidence:0.90,bass_hit_impact:0.80,..Reading::default()};
        let step=|m:&mut Motion,r:&mut Reading|{
            r.timestamp=Some(Instant::now());m.advance(*r,1.0/60.0,true,settings,false);
        };
        for _ in 0..600{step(&mut m,&mut r);}
        assert_eq!(m.frame(g,settings).pixel(mid)[3],0);
        r.bass_hit_serial=1;step(&mut m,&mut r);
        for _ in 0..30{step(&mut m,&mut r);}
        assert_eq!(m.energy_reach.boost(),0.0);
        r.bass_hit_serial=2;step(&mut m,&mut r);
        for _ in 0..30{step(&mut m,&mut r);}
        assert_eq!(m.energy_reach.boost(),0.0);
        for i in 3..8{
            r.bass_hit_serial=i;
            for _ in 0..30{step(&mut m,&mut r);}
        }
        assert!(m.energy_reach.boost()>0.99);
        let frame=m.frame(g,settings);let a=frame.pixel(mid)[3];
        assert!(a>3&&a<(frame.pixel(anchor)[3] as f64*0.40) as u8);
        assert_eq!(frame.pixel(opposite)[3],0);
        assert!(frame.bass_bloom[mid.index]<0.045); // only a faint overflow can reach this far
        let baseline=settings.side_reach;
        for _ in 0..120{step(&mut m,&mut r);}
        assert!(m.energy_reach.boost()>0.75&&m.energy_reach.boost()<1.0);
        for _ in 0..360{step(&mut m,&mut r);}
        assert_eq!(m.frame(g,settings).pixel(mid)[3],0);
        assert_eq!(settings.side_reach,baseline);
        m.energy_reach.phase=1.0;
        m.advance(Reading{timestamp:Some(Instant::now()),..r},1.0/60.0,true,settings,true);
        assert_eq!(m.energy_reach.boost(),0.0);
    }
    #[test]fn higher_saved_reach_is_never_changed_by_energy_extension(){
        let settings=Settings{side_reach:85,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let mut m=Motion::default();
        let r=Reading{timestamp:Some(Instant::now()),rms:0.10,mid:0.6,bass:0.6,treble:0.5,..Reading::default()};
        for _ in 0..600{m.advance(Reading{timestamp:Some(Instant::now()),..r},1.0/60.0,true,settings,false);}
        let baseline=m.frame(g,settings).values;
        m.energy_reach.phase=1.0;
        assert_eq!(m.frame(g,settings).values,baseline);
    }
    #[test]fn mid_and_high_onsets_repeat_independently_without_false_bass(){
        let mut m=Meter::default();
        let rest=Energy{bass:0.0002,mid:0.005,treble:0.002,rms:0.008};
        for i in 0..100{
            let mut e=rest;
            if i%15==0{e.mid=0.07;e.rms=0.075;}
            if i%5==0{e.treble=0.04;e.rms=e.rms.max(0.05);}
            m.update(e,0.02,i as f64*0.02);
        }
        assert_eq!(m.reading.accent_serial,[7,20]);
        assert_eq!(m.reading.bass_hit_serial,0);
        let held=Energy{bass:0.0002,mid:0.08,treble:0.03,rms:0.09};
        m.update(held,0.02,2.0);
        let before=m.reading.accent_serial;
        for i in 1..150{
            m.update(Energy{mid:0.075+0.003*(i as f64).sin(),..held},0.02,2.0+i as f64*0.02);
        }
        assert_eq!(m.reading.accent_serial,before);
    }
    #[test]fn mid_and_high_accents_have_distinct_bounded_motion(){
        let settings=Settings{side_reach:22,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let mut m=Motion::default();
        let mut r=Reading{rms:0.08,bass:0.35,mid:0.65,treble:0.55,..Reading::default()};
        let step=|m:&mut Motion,r:&mut Reading,reduced:bool|{
            r.timestamp=Some(Instant::now());m.advance(*r,1.0/60.0,true,settings,reduced);
        };
        for _ in 0..600{step(&mut m,&mut r,false);}
        r.accent_serial=[1,1];r.accent_impact=[0.9,0.9];
        for _ in 0..8{step(&mut m,&mut r,false);}
        assert_eq!(m.accents.len(),2);
        assert!(m.bass_awakenings.is_empty()&&m.pulses.is_empty());
        assert_eq!(m.energy_reach.boost(),0.0);
        let mid=m.accents[0];let high=m.accents[1];
        assert!(mid.level(m.now,0.23)>mid.level(m.now,0.90));
        assert!(high.level(m.now,0.90)>high.level(m.now,0.23));
        let accented=m.frame(g,settings).values;
        let accents=std::mem::take(&mut m.accents);
        let base=m.frame(g,settings).values;
        assert!(accented.iter().zip(&base).any(|(a,b)|a-b>0.015));
        assert!(accented.iter().zip(&base).all(|(a,b)|a-b<=0.48&&a>=b));
        m.accents=accents;
        r.accent_serial=[2,2];step(&mut m,&mut r,false);
        assert_eq!(m.accents.len(),4);
        step(&mut m,&mut r,true);assert!(m.accents.is_empty());
        step(&mut m,&mut r,false);assert!(m.accents.is_empty()); // never replay an old event
    }

    #[test]fn soft_side_shoulder_has_no_cliff_at_the_old_reach(){
        for limit in [12.0,36.0,80.0,230.0,750.0]{
            let fade=(limit*0.38_f64).clamp(24.0,132.0);
            let end=limit+100.0;
            let v=|s:f64|side_dissolve(s,limit,fade,end,0.34);
            assert!(v(limit)>0.10&&v(limit)<0.34);
            assert!(v(limit+20.0)>0.0);
            assert_eq!(v(end),0.0);
            let eps=0.001;
            assert!((v(limit-eps)-v(limit+eps)).abs()<0.0001);
            assert!(v(end-eps)<0.000001);
            let mut previous=1.0;
            for i in 0..300{
                let s=limit-fade+(fade+100.0)*i as f64/299.0;
                let level=v(s);assert!(level<=previous+0.000001);previous=level;
            }
        }
    }
    #[test]fn single_bass_crest_continues_softly_past_the_preference(){
        let settings=Settings{side_reach:15,intensity:44,profile:2,edge_dissolve:100,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let h=g.horizontal();let length=h+g.vertical();
        let limit=g.half_arc()+(g.vertical()-g.half_arc())*0.15;
        let max_end=AwakeningEnvelope{front:0.0,bloom:0.0,side_boost:1.0}.side_limit(g,0.15);
        let p=BassAwakening::new(0.0,1.0,settings);
        let f=|age:f64|p.field(age,h,length,limit,70.0,max_end).unwrap();
        let before=f(p.travel-0.001);let at=f(p.travel);let after=f(p.travel+0.001);
        assert!(before.front<at.front&&at.front<after.front);
        assert!((before.opacity-after.opacity).abs()<0.006);
        let beyond=f(p.travel+0.16);
        assert!(beyond.front>at.front);
        let position=limit+60.0;
        let v=beyond.value(position,(h+position)/length);
        assert!(v>0.04&&v<=0.34);
        assert_eq!(beyond.value(beyond.end,(h+beyond.end)/length),0.0);
        let late=f(p.lifetime()-0.001);
        assert!(late.opacity<0.0001);
        let mut m=Motion::default();
        let step=|m:&mut Motion,serial:u64|{
            m.advance(Reading{timestamp:Some(Instant::now()),rms:0.08,bass:0.65,mid:0.45,treble:0.3,
                bass_hit_serial:serial,bass_hit_impact:1.0,bass_hit_confidence:0.95,..Reading::default()},
                1.0/60.0,true,settings,false);
        };
        for _ in 0..600{step(&mut m,0);}
        let sample=g.sample(g.center(),g.height-g.radius-(position-g.half_arc()));
        let before=m.frame(g,settings).pixel(sample)[3];
        step(&mut m,1);
        let mut peak=before;
        for _ in 0..100{
            step(&mut m,1);let frame=m.frame(g,settings);
            peak=peak.max(frame.pixel(sample)[3]);
            assert_eq!(frame.pixel(g.sample(g.width/2.0,g.center()))[3],0);
        }
        assert!(peak>before+3);
        assert!(m.bass_awakenings.is_empty());
        assert_eq!(m.energy_reach.boost(),0.0); // isolated hit still cannot hold the side extension
        assert_eq!(settings.side_reach,15);
    }

    #[test]fn saturation_changes_only_palette_chroma(){
        let rgb=[0.8,0.45,0.65];
        assert_eq!(saturate(rgb,100),rgb);
        let neutral=saturate(rgb,0);
        assert_eq!(neutral[0],neutral[1]);assert_eq!(neutral[1],neutral[2]);
        let vivid=saturate(rgb,200);
        assert!(vivid[0]-vivid[1]>rgb[0]-rgb[1]);
        let settings=Settings::default();
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let mut m=Motion::default();
        for _ in 0..180{
            m.advance(Reading{timestamp:Some(Instant::now()),rms:0.1,bass:0.6,mid:0.4,treble:0.3,..Reading::default()},
                1.0/60.0,true,settings,false);
        }
        let normal=m.frame(g,settings);
        let gray=m.frame(g,Settings{saturation:0,..settings});
        let vivid=m.frame(g,Settings{saturation:200,..settings});
        assert_eq!(normal.values,gray.values);assert_eq!(normal.values,vivid.values);
        assert_eq!(normal.bass_bloom,vivid.bass_bloom);
        let mut changed=false;
        for x in (10..1910).step_by(5){
            let p=g.sample(x as f64,g.height-g.center());
            let (a,b,c)=(normal.pixel(p),gray.pixel(p),vivid.pixel(p));
            assert_eq!(a[3],b[3]);assert_eq!(a[3],c[3]);
            assert_eq!(b[0],b[1]);assert_eq!(b[1],b[2]);
            assert!(c[..3].iter().all(|v|*v<=c[3]));
            changed|=a!=c;
        }
        assert!(changed);
    }

    #[test]fn startup_variations_keep_speed_and_cycle_only_on_activation(){
        let settings=Settings{side_reach:22,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let mut m=Motion::default();
        let r=Reading{rms:0.08,bass:0.5,mid:0.4,treble:0.3,..Reading::default()};
        let step=|m:&mut Motion|m.advance(Reading{timestamp:Some(Instant::now()),..r},1.0/60.0,true,settings,false);
        let mut previous=0.0;
        for kind in [AwakeningKind::Midpoint,AwakeningKind::HighSides,AwakeningKind::Perimeter]{
            let target=kind.target(g);
            assert!(target>previous);previous=target;
            let early=AwakeningEnvelope::for_kind(g,Some(0.8),false,kind);
            assert!((early.front-0.25).abs()<0.000001);
            let close=ORIGINAL_SWEEP*target.sqrt();
            let crest=AwakeningEnvelope::for_kind(g,Some(close),false,kind);
            assert!((crest.front-target).abs()<0.000001);
            assert_eq!(crest.side_boost,1.0);
            let end=AwakeningEnvelope::for_kind(g,Some(close+LOOP_RELEASE+SIDE_SETTLE+0.01),false,kind);
            assert_eq!(end.bloom,0.0);assert_eq!(end.side_boost,0.0);
        }
        for kind in [AwakeningKind::Perimeter,AwakeningKind::Midpoint,AwakeningKind::HighSides,AwakeningKind::Perimeter]{
            step(&mut m);assert_eq!(m.awakening_kind,kind);
            for _ in 0..180{step(&mut m);assert_eq!(m.awakening_kind,kind);}
            let opposite=g.sample(g.width/2.0,g.center());
            m.now=m.awakening_start.unwrap()+ORIGINAL_SWEEP*kind.target(g).sqrt();
            let a=m.frame(g,settings).pixel(opposite)[3];
            if kind==AwakeningKind::Perimeter{assert!(a>0)}else{assert_eq!(a,0)}
            for _ in 0..240{m.advance(Reading::default(),1.0/60.0,true,settings,false);}
        }
        m.restart();step(&mut m);assert_eq!(m.awakening_kind,AwakeningKind::Midpoint);
    }
    #[test]fn moderate_repeated_band_changes_get_accents_without_bass(){
        let mut m=Meter::default();
        // Softer, genuine changes in an otherwise active mix.
        for i in 0..150{
            let raised=i%15==0;let hat=i%6==0;
            m.update(Energy{bass:0.0003,mid:if raised{0.025}else{0.019},
                treble:if hat{0.015}else{0.010},rms:0.08},0.02,i as f64*0.02);
        }
        assert!(m.reading.accent_serial[0]>=8&&m.reading.accent_serial[1]>=15);
        assert_eq!(m.reading.bass_hit_serial,0);
    }

    #[test]fn rare_surge_requires_a_new_peak_not_repeated_kicks(){
        let mut m=Meter::default();
        let quiet=Energy{bass:0.007,mid:0.04,treble:0.025,rms:0.06};
        let hit=Energy{bass:0.055,mid:0.02,treble:0.012,rms:0.062};
        let mut t=0.0;
        for _ in 0..24{
            m.update(hit,0.02,t);t+=0.02;
            for _ in 0..24{m.update(quiet,0.02,t);t+=0.02;}
        }
        assert!(m.reading.bass_hit_serial>=20);
        assert_eq!(m.reading.surge_serial,0);
        // The first onset is ordinary sized, followed by a truly exceptional
        // measured low-band peak within the brief probe window.
        m.update(hit,0.02,t);t+=0.02;
        let exceptional=Energy{bass:0.16,mid:0.035,treble:0.015,rms:0.17};
        for _ in 0..4{m.update(exceptional,0.02,t);t+=0.02;}
        assert_eq!(m.reading.surge_serial,1);
        for _ in 0..24{m.update(quiet,0.02,t);t+=0.02;}
        m.update(exceptional,0.02,t);t+=0.02;
        for _ in 0..20{m.update(quiet,0.02,t);t+=0.02;}
        assert_eq!(m.reading.surge_serial,1);
        for _ in 0..80{
            m.update(Energy{bass:0.001,mid:0.12,treble:0.10,rms:0.17},0.02,t);t+=0.02;
        }
        assert_eq!(m.reading.surge_serial,1);
    }
    #[test]fn surge_travels_full_contour_and_respects_cooldown(){
        let settings=Settings{side_reach:22,intensity:44,profile:2,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let opposite=g.sample(g.width/2.0,g.center());
        let mut m=Motion::default();
        let mut r=Reading{rms:0.09,bass:0.65,mid:0.5,treble:0.3,surge_confidence:0.95,surge_impact:0.92,..Reading::default()};
        let step=|m:&mut Motion,r:&mut Reading,reduced:bool|{
            r.timestamp=Some(Instant::now());m.advance(*r,1.0/60.0,true,settings,reduced);
        };
        for _ in 0..600{step(&mut m,&mut r,false);}
        assert_eq!(m.frame(g,settings).pixel(opposite)[3],0);
        let original_start=m.awakening_start;
        r.surge_serial=1;step(&mut m,&mut r,false);
        let surge=m.surge.unwrap();
        assert_eq!(surge.style,0);assert_eq!(m.awakening_start,original_start);
        let mut max=0;
        for i in 0..160{
            if i==30{r.surge_serial=2;} // even another exceptional candidate cannot interrupt
            step(&mut m,&mut r,false);
            max=max.max(m.frame(g,settings).pixel(opposite)[3]);
        }
        assert!(max>20);
        assert!(m.surge.is_none());assert_eq!(m.frame(g,settings).pixel(opposite)[3],0);
        assert_eq!(m.last_surge,surge.birth);
        for _ in 0..900{step(&mut m,&mut r,false);}
        assert!(m.surge.is_none()); // no scheduled/replayed surge
        r.surge_serial=3;step(&mut m,&mut r,false);
        assert_eq!(m.surge.unwrap().style,1);
        step(&mut m,&mut r,true);assert!(m.surge.is_none());
    }

    #[test]fn corner_drop_requires_a_bass_light_musical_break(){
        let mut m=Meter::default();let mut t=0.0;
        let rest=Energy{bass:0.006,mid:0.06,treble:0.035,rms:0.075};
        let hit=Energy{bass:0.065,mid:0.025,treble:0.015,rms:0.075};
        for _ in 0..20{
            m.update(hit,0.02,t);t+=0.02;assert!(!m.reading.bass_hit_drop);
            for _ in 0..24{m.update(rest,0.02,t);t+=0.02;}
        }
        for _ in 0..130{m.update(rest,0.02,t);t+=0.02;}
        let before=m.reading.bass_hit_serial;
        let drop=Energy{bass:0.12,mid:0.035,treble:0.015,rms:0.13};
        m.update(drop,0.02,t);t+=0.02;
        assert_eq!(m.reading.bass_hit_serial,before+1);assert!(m.reading.bass_hit_drop);
        for _ in 0..6{m.update(drop,0.02,t);t+=0.02;}
        assert_eq!(m.reading.surge_serial,0); // drop does not also start a perimeter surge
        for _ in 0..140{m.update(Energy::default(),0.02,t);t+=0.02;}
        m.update(drop,0.02,t);
        assert!(!m.reading.bass_hit_drop);
    }
    #[test]fn corner_drop_replaces_center_wave_and_mirrors_selected_edge(){
        let settings=Settings{side_reach:22,intensity:44,profile:2,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,25.0,settings);
        let mut m=Motion::default();
        let mut r=Reading{rms:0.09,bass:0.7,mid:0.5,treble:0.3,bass_hit_confidence:0.95,bass_hit_impact:0.95,..Reading::default()};
        let step=|m:&mut Motion,r:&mut Reading,reduced:bool|{
            r.timestamp=Some(Instant::now());m.advance(*r,1.0/60.0,true,settings,reduced);
        };
        for _ in 0..600{step(&mut m,&mut r,false);}
        let start=m.awakening_start;
        r.bass_hit_serial=1;r.bass_hit_drop=true;step(&mut m,&mut r,false);
        assert!(m.corner_drop.is_some()&&m.bass_awakenings.is_empty());
        assert_eq!(m.awakening_start,start);
        for _ in 0..7{step(&mut m,&mut r,false);}
        let frame=m.frame(g,settings);
        let index=(0..g.samples()).min_by(|&a,&b|g.coord(a).abs().total_cmp(&g.coord(b).abs())).unwrap();
        assert!(frame.bass_bloom[index]>0.10);
        assert_eq!(frame.bass_bloom[0],0.0);
        let xy=g.radius-g.curve()/2.0_f64.sqrt();
        let bottom=frame.pixel(g.sample(xy,g.height-xy));
        let top_g=Geometry::new(g.width,g.height,25.0,Settings{top:true,..settings});
        let top=m.frame(top_g,Settings{top:true,..settings}).pixel(top_g.sample(xy,xy));
        assert_eq!(bottom,top);
        let mut center=0.0_f32;
        for _ in 0..90{
            step(&mut m,&mut r,false);
            center=center.max(m.frame(g,settings).bass_bloom[0]);
        }
        assert!(center>0.10);assert!(m.corner_drop.is_none());
        r.bass_hit_serial=2;r.bass_hit_drop=false;step(&mut m,&mut r,false);
        assert_eq!(m.bass_awakenings.len(),1);
        step(&mut m,&mut r,true);assert!(m.corner_drop.is_none());
    }

}
