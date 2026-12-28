// Port of the user-supplied macOS HarmonicAudio.swift and HarmonicAscent.swift.
// Scalar DSP and visual kernel only; platform audio/window glue is elsewhere.
use std::f64::consts::PI;
use std::time::Instant;

fn unit(v: f64) -> f64 { v.clamp(0.0, 1.0) }
fn ease(v: f64) -> f64 { let t=unit(v); t*t*(3.0-2.0*t) }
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
    pub adaptive_bass:f64,pub adaptive_serial:u64,pub adaptive_impact:f64,pub timestamp:Option<Instant>}
impl Reading {pub fn active(self)->bool{self.timestamp.is_some_and(|t|t.elapsed().as_secs_f64()<0.30)&&self.rms>0.0008}}
pub struct Meter {pub reading:Reading,baseline:f64,previous:f64,last_onset:f64,reference:f64,last_adaptive:f64}
impl Default for Meter {fn default()->Self {Self{reading:Reading::default(),baseline:0.0,previous:0.0,last_onset:-10.0,reference:0.003,last_adaptive:-10.0}}}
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
        self.baseline=approach(self.baseline,raw,dt,0.60);self.previous=raw;
        self.reading.bass=envelope(self.reading.bass,b,dt);self.reading.mid=envelope(self.reading.mid,m,dt);
        self.reading.treble=envelope(self.reading.treble,h,dt);self.reading.rms=energy.rms;
        self.reading.timestamp=Some(Instant::now());
    }
}

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub struct Settings {pub top:bool,pub inset:u8,pub bloom:u8,pub travel:u8,pub intensity:u8,
    pub profile:u8,pub responsiveness:u8,pub side_reach:u8,pub diffusion:u8}
impl Default for Settings {fn default()->Self{Self{top:false,inset:2,bloom:7,travel:2,intensity:40,profile:1,responsiveness:45,side_reach:75,diffusion:65}}}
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
pub struct Geometry {pub width:f64,pub height:f64,pub radius:f64,pub inset:f64,pub bloom:f64,pub top:bool,pub far:f64}
#[derive(Clone,Copy,Default)]
pub struct Pixel {index:usize,fraction:f32,opacity:f32,bleed:f32}
impl Geometry{
    pub fn new(width:f64,height:f64,radius:f64,settings:Settings)->Self {
        let inset=settings.inset as f64;let bloom=settings.bloom as f64;
        Self{width,height,inset,bloom,top:settings.top,radius:(radius.max(inset+bloom+1.0)).min(width/2.0).min(height/2.0),
            far:(height/3.0).min((if settings.top{18.0_f64}else{28.0_f64}).max(radius+5.0))}
    }
    fn center(self)->f64{self.inset+self.bloom/2.0}
    fn curve(self)->f64{(self.radius-self.center()).max(0.01)}
    pub fn half_arc(self)->f64{self.curve()*PI/4.0}
    pub fn horizontal(self)->f64{(self.half_arc()+self.width/2.0-self.radius).max(1.0)}
    pub fn vertical(self)->f64{(self.half_arc()+(self.height-self.radius-self.far).max(0.0)).max(1.0)}
    pub fn samples(self)->usize{((self.horizontal()+self.vertical()).ceil() as usize+1).max(2)}
    pub fn coord(self,i:usize)->f64{-self.horizontal()+i as f64*(self.horizontal()+self.vertical())/(self.samples()-1) as f64}
    pub fn sample(self,x:f64,y:f64)->Pixel{
        let x=x.min(self.width-x);let y=if self.top{y}else{self.height-y};let radius=self.radius;let extra=36.0;
        let (inward,s)=if x<radius&&y<radius{
            let rx=radius-x;let ry=radius-y;
            (self.curve()-rx.hypot(ry),(PI/4.0-ry.atan2(rx))*self.curve())
        }else if y>=radius&&x<=self.center()+self.bloom/2.0+extra{
            (x-self.center(),self.half_arc()+y-radius)
        }else if x>=radius&&y<=self.center()+self.bloom/2.0+extra{
            (y-self.center(),-self.half_arc()-(x-radius))
        }else{return Pixel::default()};
        let u=inward.abs()/(self.bloom/2.0);let profile=(1.0-u*u).max(0.0).powf(1.65);
        let fade=(1.0-inward.max(0.0)/(self.bloom/2.0+extra)).max(0.0);
        let ramp=unit((inward+self.bloom/2.0)/(self.bloom/2.0));
        let bleed=fade*fade*ramp;
        let loc=(s.clamp(-self.horizontal(),self.vertical())+self.horizontal())*(self.samples()-1) as f64/(self.horizontal()+self.vertical());
        let i=(loc.floor() as usize).min(self.samples()-2);
        Pixel{index:i,fraction:unit(loc-i as f64) as f32,opacity:profile as f32,bleed:bleed as f32}
    }
}

pub struct Motion {pulses:Vec<Pulse>,intelligence:Intelligence,seen:u64,adaptive_seen:u64,bass:f64,mid:f64,treble:f64,
    activation:f64,awakening_start:Option<f64>,now:f64,mix:f64,side_reach:f64,color_phase:f64,spread:f64,bloom:f64,reduced:bool,
    initialized:bool}
impl Default for Motion{fn default()->Self{Self{pulses:vec![],intelligence:Intelligence::default(),seen:0,adaptive_seen:0,bass:0.0,mid:0.0,treble:0.0,
    activation:0.0,awakening_start:None,now:0.0,mix:0.0,side_reach:0.75,color_phase:0.0,spread:1.0,bloom:0.0,reduced:false,initialized:false}}}
impl Motion{
    pub fn visible(&self)->bool {self.activation>=0.001||!self.pulses.is_empty()||!self.intelligence.waves.is_empty()}
    pub fn advance(&mut self,reading:Reading,dt:f64,intelligence:bool,settings:Settings,reduced:bool){
        let dt=dt.clamp(0.0,0.20);self.now+=dt;let now=self.now;
        let active=reading.active();let target=if active{1.0}else{0.0};self.reduced=reduced;
        if !self.initialized{self.mix=if intelligence{1.0}else{0.0};self.side_reach=settings.side_reach as f64/100.0;self.initialized=true;}
        self.activation=if reduced{target}else{approach(self.activation,target,dt,if active{0.20}else{0.60})};
        if !active&&self.activation<0.03{self.awakening_start=None}
        if active&&self.awakening_start.is_none(){self.awakening_start=Some(now)}
        let time=self.awakening_start.map(|t|(now-t).max(0.0)).unwrap_or(2.2);
        let progress=(time/1.6).min(1.0);
        self.spread=if reduced||!active{1.0}else{progress*progress};
        self.bloom=if reduced||!active{0.0}else{(PI*(time/2.2).min(1.0)).sin().max(0.0)};
        let decay=(-dt/(if reduced{0.15}else{0.45})).exp();
        self.bass=if active{reading.bass}else{self.bass*decay};
        self.mid=if active{reading.mid}else{self.mid*decay};self.treble=if active{reading.treble}else{self.treble*decay};
        if active&&reading.serial!=self.seen{self.seen=reading.serial;if !reduced&&reading.serial!=0{self.pulses.push(Pulse{birth:now,impact:reading.impact});}}
        let mut hit=None;
        if active&&reading.adaptive_serial!=self.adaptive_seen{self.adaptive_seen=reading.adaptive_serial;if self.adaptive_seen!=0{hit=Some(reading.adaptive_impact);}}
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
        let side_limit=half+(vertical-half).max(0.0)*self.side_reach;
        let fade_length=(side_limit*0.24).clamp(12.0,55.0);
        let mut values=Vec::with_capacity(g.samples());let mut color=Vec::with_capacity(g.samples());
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
            let mut adaptive=0.0;
            if self.mix>0.001{
                let exit=ease((side_limit-s)/fade_length);
                // Current source uses a broad current-audio swell, not a trailing history.
                let center=self.intelligence.sustain*0.16*(-((s+horizontal)/54.0).powi(2)).exp();
                let trace=if self.reduced{0.0}else{(self.bass*0.45+self.mid*0.30+self.treble*0.20)*(0.8+0.2*(from_center*6.28-self.color_phase).cos())*exit};
                let texture=local_fade*(self.mid*0.19).max(self.treble*0.12)*exit;
                adaptive=if self.reduced{center.max(texture)}else{(center.max(texture)*0.55+trace*1.25+(self.bloom*0.55+bounce*0.35)*exit).min(1.0)};
                adaptive*=settings.brightness();
            }
            values.push((strength*(legacy*(1.0-self.mix)+adaptive*self.mix)).min(0.88) as f32);
            let t=i as f32/(g.samples()-1) as f32*9.42-self.color_phase as f32;
            color.push([0.72+0.28*t.cos(),0.58+0.26*(t+2.2).cos(),0.78+0.22*(t-2.1).cos()]);
        }
        Frame{values,color,mix:if self.reduced{0.0}else{self.mix as f32},spread:self.spread as f32,
            bloom:if self.reduced{0.0}else{(self.bloom*self.mix*strength) as f32},length:(horizontal+vertical) as f32}
    }
}
pub struct Frame{values:Vec<f32>,color:Vec<[f32;3]>,mix:f32,spread:f32,bloom:f32,length:f32}
impl Frame{
    pub fn section_visible(&self,g:Geometry,section:usize)->bool{
        let half=g.half_arc();
        self.values.iter().enumerate().any(|(i,&v)|{
            let s=g.coord(i);
            v>0.002 && match section{0|1=>s>half,2|3=>s>=-half&&s<=half,_=>s< -half}
        })
    }
    pub fn pixel(&self,p:Pixel)->[u8;4]{
        if p.opacity<=0.0&&(p.bleed<=0.0||self.bloom<0.001){return [0;4]}
        let v=self.values[p.index]+(self.values[p.index+1]-self.values[p.index])*p.fraction;
        let flow=(v*2.0).clamp(0.0,1.0);
        let along=(p.index as f32+p.fraction)/(self.values.len()-1) as f32;
        let smooth=|x:f32|{let x=x.clamp(0.0,1.0);x*x*(3.0-2.0*x)};
        let front=(self.spread*1.3-along+0.12)/0.24;
        let wave=(1.0-(along-self.spread).abs()/0.13).max(0.0);
        let echo=(1.0-(along-(self.spread-0.14).max(0.0)).abs()/0.16).max(0.0);
        let awakening=smooth(wave)+0.35*smooth(echo);
        let reveal=smooth(front)*smooth((1.0-along)*self.length/100.0);
        let profile=p.opacity*(1.0-self.mix)+(p.opacity.powi(3)*(0.30-0.15*flow)+p.opacity.sqrt()*(0.70+0.15*flow))*self.mix;
        let a=((v*profile+(p.bleed+(p.opacity+p.bleed*1.5)*awakening)*self.bloom*0.25)*reveal*255.0).round().clamp(0.0,255.0) as u8;
        let tint=(self.mix*(0.35+0.55*(1.0-p.opacity))).clamp(0.0,1.0);
        let c=|i:usize|{let c=self.color[p.index][i]+(self.color[p.index+1][i]-self.color[p.index][i])*p.fraction;
            (a as f32*(1.0-tint+tint*c)).round().clamp(0.0,a as f32) as u8};
        [c(2),c(1),c(0),a] // Windows DIB BGRA
    }
}

#[cfg(test)]
mod tests{
    use super::*;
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
        assert_eq!(m.reading.serial,1);assert_eq!(m.reading.adaptive_serial,1);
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
}
