// Independent Spectrum Flow / Ambient Breath. Narrow, non-overlapping DIBs
// share one rounded path; existing corner masks and privacy overlays stay above.
use super::*;
use super::spectrum_audio::Worker;
use super::spectrum_math::{self, Transition, PolarEcho, EchoInk, Resonance, DissolveGeometry,
    BAND_COUNT, BAND_DEFAULTS, ECHO_SAMPLES, TOP_TILE, SIDE_TILE};
use std::sync::atomic::Ordering;
use std::time::Instant;
#[path = "harmonic_win.rs"]
mod harmonic_win;
#[path = "harmonic_onboarding.rs"]
mod harmonic_onboarding;
use crate::harmonic::{Settings as HarmonicSettings};

pub const POLL_TIMER:usize=55;
const TOGGLE:usize=220;
const OPEN_PANEL:usize=221;
const TOGGLE_AMBIENT:usize=222;
const MAC_ASCENT:usize=223;
const MAC_INTELLIGENCE:usize=224;
const BASS_AWAKENING:usize=225;
const OPEN_SETUP:usize=226;
const TRAIL_RESONANCE:usize=227;
const SILK_UNDULATION:usize=228;
const TRAIL_BASS:usize=230;
const TRAIL_HIGH:usize=250;
const TRAIL_LEVELS:[u8;13]=[0,10,20,30,40,42,50,52,60,70,80,90,100];
const BAND:usize=320;
const BAND_STRIDE:usize=32;
const BALANCE:usize=BAND+BAND_COUNT*BAND_STRIDE;

#[derive(Clone,Copy,PartialEq,Eq)]
enum Style {Rainbow,Polar,Corner,Ascent,Intelligence}
impl Style {
    fn label(self)->&'static str{match self{Self::Corner=>"Polar Echo",Self::Polar=>"Classic Polar",Self::Rainbow=>"Rainbow",Self::Ascent=>"Harmonic Ascent",Self::Intelligence=>"Harmonic Intelligence"}}
    fn harmonic(self)->bool{matches!(self,Self::Ascent|Self::Intelligence)}
    fn next(self)->Self{match self{Self::Corner=>Self::Polar,Self::Polar=>Self::Rainbow,Self::Rainbow=>Self::Ascent,Self::Ascent=>Self::Intelligence,Self::Intelligence=>Self::Corner}}
    fn prev(self)->Self{match self{Self::Corner=>Self::Intelligence,Self::Polar=>Self::Corner,Self::Rainbow=>Self::Polar,Self::Ascent=>Self::Rainbow,Self::Intelligence=>Self::Ascent}}
}
#[derive(Clone,Copy)]
struct Options {
    enabled:bool, thickness:u8, pulse:u8,style:Style,falloff:u8,emphasis:u8,bands:[u8;BAND_COUNT],
    ambient:bool, writing:bool, brightness:u8,extension:u8,breath_speed:u8,harmonic:HarmonicSettings,
}
impl Default for Options {
    fn default()->Self{Self{enabled:false,thickness:3,pulse:75,style:Style::Intelligence,falloff:65,emphasis:75,
        bands:BAND_DEFAULTS,ambient:false,writing:false,brightness:62,extension:35,breath_speed:40,harmonic:HarmonicSettings::default()}}
}
fn path()->Option<std::path::PathBuf>{Some(config_path()?.with_file_name("spectrum-flow.txt"))}
fn parse_options(text:&str)->Options{
    let defaults=Options::default();
    let mut it=text.lines();
    let enabled=it.next()==Some("true");
    let thickness=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.thickness).clamp(1,10);
    let pulse=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.pulse).min(100);
    let style=match it.next(){Some("rainbow")=>Style::Rainbow,Some("polar-classic")=>Style::Polar,Some("harmonic-ascent")=>Style::Ascent,Some("harmonic-intelligence")=>Style::Intelligence,_=>Style::Corner};
    let falloff=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.falloff).min(100);
    let emphasis=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.emphasis).min(100);
    let legacy=[80,65,50].map(|default|it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(default).min(100));
    let marker=it.next();
    let bands=if marker==Some("six-band-v2"){
        BAND_DEFAULTS.map(|default|it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(default).min(100))
    }else if legacy==[80,65,50]{BAND_DEFAULTS}else{[legacy[0],legacy[0],legacy[1],legacy[1],legacy[2],legacy[2]]};
    let v3=it.next()==Some("ambient-dissolve-v3");
    let mut opts=Options{enabled,thickness,pulse,style,falloff,emphasis,bands,..defaults};
    if v3 {
        opts.ambient=it.next()==Some("true");
        opts.writing=it.next()==Some("true");
        opts.brightness=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.brightness).min(100);
        opts.extension=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.extension).min(100);
        opts.breath_speed=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.breath_speed).min(100);
    }
    if it.next()==Some("harmonic-mac-v1"){
        let h=&mut opts.harmonic;
        h.top=it.next()==Some("true");
        let mut read=|default:u8,min:u8,max:u8| it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(default).clamp(min,max);
        h.inset=read(2,0,12);h.bloom=read(7,2,12);h.travel=read(2,0,2);h.intensity=read(40,0,100);
        h.profile=read(1,0,2);h.responsiveness=read(45,0,100);h.side_reach=read(75,0,100);h.diffusion=read(65,0,100);
        // Old files have no trailing flag; enable the new effect by default.
        h.bass_awakening=it.next()!=Some("false");
        h.edge_dissolve=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(75).min(100);
        h.bass_threshold=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.harmonic.bass_threshold).min(100);
        h.saturation=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.harmonic.saturation).min(200);
        if it.next()==Some("trail-resonance-v1"){
            h.trail_resonance=it.next()==Some("true");
            h.trail_bass=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.harmonic.trail_bass).min(100);
            h.trail_high=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(defaults.harmonic.trail_high).min(100);
            if it.next()==Some("silk-undulation-v1"){h.silk_undulation=it.next()==Some("true");}
        }
    }
    opts
}
fn encode_options(opts:Options)->String{
    let mut settings=format!("{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\nsix-band-v2\n",
        opts.enabled,opts.thickness,opts.pulse,match opts.style{Style::Rainbow=>"rainbow",Style::Polar=>"polar-classic",Style::Corner=>"corner",Style::Ascent=>"harmonic-ascent",Style::Intelligence=>"harmonic-intelligence"},
        opts.falloff,opts.emphasis,opts.bands[1],opts.bands[3],opts.bands[5]);
    for value in opts.bands{settings.push_str(&format!("{value}\n"));}
    settings.push_str(&format!("ambient-dissolve-v3\n{}\n{}\n{}\n{}\n{}\n",opts.ambient,opts.writing,opts.brightness,opts.extension,opts.breath_speed));
    let h=opts.harmonic;
    settings.push_str(&format!("harmonic-mac-v1\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",h.top,h.inset,h.bloom,h.travel,h.intensity,h.profile,h.responsiveness,h.side_reach,h.diffusion));
    settings.push_str(if h.bass_awakening{"true\n"}else{"false\n"});
    settings.push_str(&format!("{}\n{}\n{}\ntrail-resonance-v1\n{}\n{}\n{}\n",h.edge_dissolve,h.bass_threshold,h.saturation,h.trail_resonance,h.trail_bass,h.trail_high));
    settings.push_str(&format!("silk-undulation-v1\n{}\n",h.silk_undulation));
    settings
}
pub fn load(){
    if let Some(p)=path(){
        if let Ok(text)=std::fs::read_to_string(p){
            STATE.with(|s|s.borrow_mut().opts=parse_options(&text));
        }
    }
}
fn save(opts:Options){
    if let Some(p)=path(){
        if let Some(parent)=p.parent(){let _=std::fs::create_dir_all(parent);}
        if let Err(e)=std::fs::write(p,encode_options(opts)){eprintln!("Spectrum Flow settings: {e}");}
    }
}

struct Surface {
    hwnd:HWND,dc:HDC,bitmap:HBITMAP,old:HGDIOBJ,bits:*mut u8,
    x:i32,y:i32,w:i32,h:i32,shown:bool,
}
impl Drop for Surface{
    fn drop(&mut self){unsafe{DestroyWindow(self.hwnd);SelectObject(self.dc,self.old);DeleteObject(self.bitmap);DeleteDC(self.dc);}}
}
impl Surface{
    unsafe fn new(m:&MonitorRect,x:i32,y:i32,w:i32,h:i32)->Option<Self>{
        if w<=0||h<=0{return None}
        let hwnd=CreateWindowExW(WS_EX_LAYERED|WS_EX_TRANSPARENT|WS_EX_TOPMOST|WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,
            wide(CLASS_NAME).as_ptr(),wide("Arco Ambient Flow").as_ptr(),WS_POPUP,
            m.left+x,m.top+y,w,h,ptr::null_mut(),ptr::null_mut(),GetModuleHandleW(ptr::null()),ptr::null());
        if hwnd.is_null(){return None}
        let dc=CreateCompatibleDC(ptr::null_mut());
        if dc.is_null(){DestroyWindow(hwnd);return None}
        let mut info:BITMAPINFO=mem::zeroed();
        info.bmiHeader=BITMAPINFOHEADER{biSize:mem::size_of::<BITMAPINFOHEADER>() as u32,biWidth:w,biHeight:-h,
            biPlanes:1,biBitCount:32,biCompression:BI_RGB,..mem::zeroed()};
        let mut bits=ptr::null_mut();let bitmap=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&mut bits,ptr::null_mut(),0);
        if bitmap.is_null()||bits.is_null(){if !bitmap.is_null(){DeleteObject(bitmap);}DeleteDC(dc);DestroyWindow(hwnd);return None}
        let old=SelectObject(dc,bitmap);
        if old.is_null()||old as isize == -1 {DeleteObject(bitmap);DeleteDC(dc);DestroyWindow(hwnd);return None}
        Some(Self{hwnd,dc,bitmap,old,bits:bits.cast(),x,y,w,h,shown:false})
    }
    unsafe fn hide(&mut self){if self.shown{ShowWindow(self.hwnd,SW_HIDE);self.shown=false;}}
    unsafe fn frame(&mut self,m:&MonitorRect,corner:HWND,geometry:&DissolveGeometry,t:Transition,
                    brightness:f32,ink:&impl Fn(f32)->([f32;3],f32)){
        let pixels=std::slice::from_raw_parts_mut(self.bits,self.w as usize*self.h as usize*4);
        if !geometry.raster(pixels,self.w as usize,self.h as usize,self.x as usize,self.y as usize,
                t.progress,t.width,brightness,ink){self.hide();return}
        let destination=POINT{x:m.left+self.x,y:m.top+self.y};let source=POINT{x:0,y:0};
        let size=SIZE{cx:self.w,cy:self.h};
        let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
        if UpdateLayeredWindow(self.hwnd,ptr::null_mut(),&destination,&size,self.dc,&source,0,&blend,ULW_ALPHA)!=0&&!self.shown{
            ShowWindow(self.hwnd,SW_SHOWNOACTIVATE);
            SetWindowPos(self.hwnd,corner,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOOWNERZORDER);
            self.shown=true;
        }
    }
}
struct Layer {monitor:MonitorRect,top:Surface,sides:[Option<Surface>;2],transition:Transition}
impl Layer{
    unsafe fn new(m:&MonitorRect)->Option<Self>{
        let top=Surface::new(m,0,0,m.width,m.height.min(TOP_TILE))?;
        Some(Self{monitor:m.clone(),top,sides:[None,None],transition:Transition::default()})
    }
    unsafe fn frame(&mut self,corner:HWND,radius:f32,opts:Options,phase:f32,breath_phase:f32,level:f32,
                    echo:Option<&EchoInk>,resonance:Option<&Resonance>,music:f32,ambient:f32,writing:f32,target:bool,dt:f32){
        self.transition.step(target,dt);
        let t=self.transition;
        if t.progress<=0.00001||t.width<=0.001||music+ambient<0.001{
            self.top.hide();for side in self.sides.iter_mut().flatten(){side.hide();}return
        }
        let geometry=DissolveGeometry::new(self.monitor.width as usize,self.monitor.height as usize,radius,
            opts.extension as f32/100.,opts.falloff as f32/100.,opts.thickness as f32);
        let corner_span=geometry.corner();
        let corner_ink=resonance.map(|r|r.ink(opts.falloff as f32/100.,if opts.pulse==0{0.}else{1.},
            opts.bands.map(|v|v as f32/100.),corner_span,opts.emphasis as f32/100.));
        let music_ink=corner_ink.as_ref().or(echo);
        let ambient_map:EchoInk=std::array::from_fn(|i|spectrum_math::ambient_ink(i as f32/(ECHO_SAMPLES-1) as f32,
            breath_phase,corner_span,opts.emphasis as f32/100.,writing));
        let ink=|d:f32|{
            let wave=if let Some(ink)=music_ink{spectrum_math::sample_ink(ink,d)}else{
                let gain=1.-opts.pulse as f32/100.*0.55*(1.-level.clamp(0.,1.));
                (spectrum_math::rainbow((d*0.5+0.5-phase).rem_euclid(1.)),gain)
            };
            let mut breath=spectrum_math::sample_ink(&ambient_map,d);
            if opts.style==Style::Rainbow{breath.0=spectrum_math::rainbow((d*0.5+0.5-breath_phase*0.25).rem_euclid(1.));}
            spectrum_math::blend_ink(wave,breath,music,ambient)
        };
        let brightness=opts.brightness as f32/100.;
        self.top.frame(&self.monitor,corner,&geometry,t,brightness,&ink);
        let side_h=(geometry.side_end().ceil() as i32-self.top.h).clamp(0,self.monitor.height-self.top.h);
        let side_w=SIDE_TILE.min(self.monitor.width/2);
        // Allocate the maximum narrow side DIB only when extension actually
        // reaches it. Keep it until disabled instead of reallocating on drag.
        for i in 0..2{
            if side_h>0&&side_w>0 {
                if self.sides[i].is_none(){
                    let x=if i==0{0}else{self.monitor.width-side_w};
                    self.sides[i]=Surface::new(&self.monitor,x,self.top.h,side_w,self.monitor.height-self.top.h);
                }
                if let Some(s)=self.sides[i].as_mut(){s.frame(&self.monitor,corner,&geometry,t,brightness,&ink);}
            }else{self.sides[i]=None;}
        }
    }
    unsafe fn raise(&self){
        if self.top.shown{raise_overlay(self.top.hwnd);}
        for s in self.sides.iter().flatten(){if s.shown{raise_overlay(s.hwnd);}}
    }
}

// For the optional writing glow we register only keyboard activity; we never
// read the key payload, scan code, text, window contents or store events.
// A raw-input header tells us only the input device type.
#[repr(C)]
struct ActivityDevice{page:u16,usage:u16,flags:u32,target:HWND}
#[repr(C)]
struct ActivityHeader{kind:u32,size:u32,device:*mut c_void,param:usize}
#[link(name="user32")]
extern "system"{
    #[link_name="RegisterRawInputDevices"]
    fn register_activity(devices:*const ActivityDevice,count:u32,size:u32)->i32;
    #[link_name="GetRawInputData"]
    fn read_activity(input:*mut c_void,command:u32,data:*mut c_void,size:*mut u32,header_size:u32)->u32;
}
const INPUT_MESSAGE:u32=0x00ff;
pub const KEYBOARD_ACTIVITY_MESSAGE:u32=INPUT_MESSAGE;
unsafe fn keyboard_registration(hwnd:HWND,enabled:bool)->bool{
    let device=ActivityDevice{page:1,usage:6,flags:if enabled{0x100}else{1},target:if enabled{hwnd}else{ptr::null_mut()}};
    register_activity(&device,1,mem::size_of::<ActivityDevice>() as u32)!=0
}
pub unsafe fn keyboard_input(hwnd:HWND,lp:LPARAM){
    let registered=STATE.with(|s|s.borrow().keyboard_registered);
    if !registered{return}
    let mut header:ActivityHeader=mem::zeroed();let mut size=mem::size_of::<ActivityHeader>() as u32;
    let result=read_activity(lp as *mut c_void,0x10000005,&mut header as *mut _ as *mut c_void,&mut size,mem::size_of::<ActivityHeader>() as u32);
    if result==u32::MAX||header.kind!=1{return}
    let wake=STATE.with(|s|{
        let mut s=s.borrow_mut();
        if s.locked||s.sleeping||!s.opts.writing{return false}
        let was=s.writing_recent();
        s.last_key=Some(Instant::now());
        if !was&&!s.playing&&s.layers.is_empty(){s.last=Instant::now();}
        true
    });
    if wake{start_motion_clock(hwnd);}
}
struct State {
    opts:Options,worker:Option<Worker>,layers:Vec<Layer>,playing:bool,
    last:Instant,last_draw:Instant,phase:f32,breath_phase:f32,level:f32,
    music_mix:f32,ambient_mix:f32,writing_mix:f32,locked:bool,sleeping:bool,keyboard_registered:bool,
    last_key:Option<Instant>,echo:PolarEcho,resonance:Resonance,
    harmonic:harmonic_win::Renderer,reduced:bool,
}
impl Default for State{
    fn default()->Self{let now=Instant::now();Self{opts:Options::default(),worker:None,layers:Vec::new(),
        playing:false,last:now,last_draw:now,phase:0.,breath_phase:0.,level:0.,music_mix:0.,ambient_mix:0.,
        writing_mix:0.,locked:false,sleeping:false,keyboard_registered:false,last_key:None,
        echo:PolarEcho::default(),resonance:Resonance::default(),harmonic:harmonic_win::Renderer::default(),reduced:false}}
}
impl State{
    fn writing_recent(&self)->bool{self.opts.writing&&self.last_key.is_some_and(|t|t.elapsed().as_secs_f32()<1.35)}
    fn wants_ambient(&self)->bool{self.opts.ambient||self.writing_recent()}
    fn wants_render(&self)->bool{!self.locked&&!self.sleeping&&(self.playing||self.wants_ambient())}
    fn clear_light(&mut self){self.layers.clear();self.echo.clear();self.resonance.clear();self.music_mix=0.;self.ambient_mix=0.;self.writing_mix=0.;self.level=0.;}
}
thread_local!{static STATE:RefCell<State>=RefCell::new(State::default());}
fn options()->Options{STATE.with(|s|s.borrow().opts)}
fn change_options(f:impl FnOnce(&mut Options))->Options{
    STATE.with(|s|{let mut s=s.borrow_mut();let before=s.opts.style;f(&mut s.opts);
        if before!=s.opts.style{s.echo.clear();s.resonance.clear();if before.harmonic()!=s.opts.style.harmonic(){s.harmonic.clear();s.layers.clear();}}s.opts})
}
pub unsafe fn start(hwnd:HWND){SetTimer(hwnd,POLL_TIMER,100,None);poll(hwnd);harmonic_onboarding::maybe_open(hwnd);}
pub unsafe fn poll(hwnd:HWND){
    STATE.with(|s|{
        let mut s=s.borrow_mut();
        let before=s.wants_render();
        let harmonic=s.opts.style.harmonic();
        if s.opts.enabled&&!s.locked&&!s.sleeping{
            if s.worker.as_ref().map(|w|w.harmonic)!=Some(harmonic){s.worker=None;s.worker=Some(Worker::start(harmonic));}
        }else{s.worker=None;s.harmonic.clear();}
        let mut animations=1i32;
        if arco_theme_spi(0x1042,0,(&mut animations as *mut i32).cast(),0)!=0{s.reduced=animations==0;}
        s.playing=s.worker.as_ref().is_some_and(|w|w.signal.playing.load(Ordering::Relaxed));
        let keyboard=s.opts.writing&&!s.locked&&!s.sleeping;
        if keyboard!=s.keyboard_registered{
            if keyboard_registration(hwnd,keyboard){s.keyboard_registered=keyboard;}
            if !keyboard{s.last_key=None;}
        }
        if s.wants_render()&&!before&&s.layers.is_empty(){s.last=Instant::now();}
    });
    if active(){start_motion_clock(hwnd);}
    if options().style.harmonic(){invalidate_panel();}
}
pub fn active()->bool{
    STATE.with(|s|{let s=s.borrow();!s.locked&&!s.sleeping&&(s.wants_render()||s.harmonic.visible()||s.layers.iter().any(|l|l.transition.progress>0.||l.transition.target))})
}
pub unsafe fn tick(){
    STATE.with(|s|{
        let mut s=s.borrow_mut();
        if s.locked||s.sleeping{return}
        let now=Instant::now();
        if s.opts.style.harmonic() && s.opts.enabled {
            let reading=s.worker.as_ref().map(|w|w.signal.harmonic()).unwrap_or_default();
            if reading.active()||s.harmonic.visible(){
                // The two visualizers never paint over one another. Ambient
                // Breath resumes as soon as the Mac music release finishes.
                if !s.layers.is_empty(){s.clear_light();}
                let opts=s.opts;let reduced=s.reduced;
                s.harmonic.tick(reading,opts.style==Style::Intelligence,opts.harmonic,reduced);
                s.last=now;
                return
            }
        }
        // Ambient-only motion is slow; 30 Hz draws are ample and avoid
        // burning a full high-refresh overlay raster on an idle desktop.
        if !s.playing&&now.duration_since(s.last_draw).as_secs_f32()<1./30.{return}
        let dt=now.duration_since(s.last).as_secs_f32().min(0.1);s.last=now;s.last_draw=now;
        let mut opts=s.opts;let playing=s.playing&&!opts.style.harmonic();
        if opts.style.harmonic(){opts.style=Style::Corner;}
        s.phase=(s.phase+dt/spectrum_math::LOOP).rem_euclid(1.);
        let period=12.-8.*opts.breath_speed as f32/100.;
        s.breath_phase=(s.breath_phase+dt/period).rem_euclid(1.);
        let raw=s.worker.as_ref().map(|w|f32::from_bits(w.signal.level.load(Ordering::Relaxed))).unwrap_or(0.);
        s.level=spectrum_math::envelope(s.level,raw,dt);
        let writing=s.writing_recent();
        let wants_ambient=opts.ambient||writing;
        let bands=s.worker.as_ref().map(|w|w.signal.bands()).unwrap_or([0.;BAND_COUNT]);
        let audible=playing&&(s.level>0.003||bands.iter().any(|v|*v>0.0015)||!wants_ambient);
        s.music_mix=spectrum_math::approach(s.music_mix,if audible{1.}else{0.},dt,0.20);
        s.writing_mix=spectrum_math::approach(s.writing_mix,if writing{1.}else{0.},dt,0.40);
        let ambient_target=if wants_ambient{1.-s.music_mix}else{0.};
        s.ambient_mix=spectrum_math::approach(s.ambient_mix,ambient_target,dt,0.32);
        let phase=s.phase;let breath_phase=s.breath_phase;let level=s.level;
        let music=s.music_mix;let ambient=s.ambient_mix;let writing=s.writing_mix;
        let echo=if opts.style==Style::Polar{
            s.echo.step(raw,dt,playing,opts.pulse as f32/100.);
            Some(s.echo.ink(opts.falloff as f32/100.,opts.pulse as f32/100.))
        }else{None};
        if opts.style==Style::Corner{
            s.resonance.step_with_response(bands,dt,playing,opts.pulse as f32/100.);
        }
        let target_on=s.wants_render();
        let state=&mut *s;let resonance=(opts.style==Style::Corner).then_some(&state.resonance);
        OVERLAYS.with(|o|{
            let overlays=o.borrow();
            state.layers.retain(|l|overlays.iter().any(|(_,m)|*m==l.monitor));
            for (corner,monitor) in overlays.iter(){
                let enabled=if is_active_display(monitor){ENABLED.with(Cell::get)}else{stored_profile(&monitor.id).enabled};
                let target=target_on&&enabled;
                let index=state.layers.iter().position(|l|l.monitor==*monitor);
                let i=if let Some(i)=index{i}else if target{
                    if let Some(layer)=Layer::new(monitor){state.layers.push(layer);state.layers.len()-1}else{continue}
                }else{continue};
                let (radius,_)=render_profile(monitor);
                state.layers[i].frame(*corner,radius,opts,phase,breath_phase,level,echo.as_ref(),resonance,music,ambient,writing,target,dt);
            }
        });
        state.layers.retain(|l|l.transition.progress>0.||l.transition.target);
        if !target_on&&state.layers.is_empty(){state.clear_light();}
    });
}
pub unsafe fn raise(){STATE.with(|s|{let s=s.borrow();s.harmonic.raise();for l in &s.layers{l.raise();}});}
pub unsafe fn lock(hwnd:HWND,locked:bool){
    STATE.with(|s|{let mut s=s.borrow_mut();s.locked=locked;if locked{s.clear_light();s.harmonic.clear();s.last_key=None;}});
    poll(hwnd);
}
pub unsafe fn sleep(hwnd:HWND,sleeping:bool){
    STATE.with(|s|{let mut s=s.borrow_mut();s.sleeping=sleeping;if sleeping{s.clear_light();s.harmonic.clear();s.last_key=None;}});
    poll(hwnd);
}
pub unsafe fn stop(hwnd:HWND){
    harmonic_onboarding::close();close_panel();KillTimer(hwnd,POLL_TIMER);
    STATE.with(|s|{let mut s=s.borrow_mut();if s.keyboard_registered{let _=keyboard_registration(hwnd,false);}
        s.keyboard_registered=false;s.worker=None;s.playing=false;s.last_key=None;s.clear_light();s.harmonic.clear();});
}

// Accessible from the main Arco settings or a single tray shortcut. The old
// six-band adjustment remains optional under Advanced audio response.
pub unsafe fn menu(menu:HMENU){
    let popup=CreatePopupMenu();if popup.is_null(){return}
    let opts=options();
    AppendMenuW(popup,MF_STRING,OPEN_SETUP,wide("Harmonic setup...").as_ptr());
    AppendMenuW(popup,MF_STRING,OPEN_PANEL,wide("Open Spectrum Flow settings...").as_ptr());
    AppendMenuW(popup,MF_STRING|if opts.enabled{MF_CHECKED}else{0},TOGGLE,wide("Music response").as_ptr());
    AppendMenuW(popup,MF_STRING|if opts.ambient{MF_CHECKED}else{0},TOGGLE_AMBIENT,wide("Ambient Breath").as_ptr());
    AppendMenuW(popup,MF_SEPARATOR,0,ptr::null());
    for (id,style) in [(MAC_INTELLIGENCE,Style::Intelligence),(MAC_ASCENT,Style::Ascent)]{
        AppendMenuW(popup,MF_STRING|if opts.style==style{MF_CHECKED}else{0},id,wide(style.label()).as_ptr());
    }
    AppendMenuW(popup,MF_STRING|if opts.harmonic.bass_awakening{MF_CHECKED}else{0},BASS_AWAKENING,wide("Bass activation wave (Intelligence)").as_ptr());
    AppendMenuW(popup,MF_STRING|if opts.style==Style::Intelligence&&opts.harmonic.trail_resonance{MF_CHECKED}else{0},
        TRAIL_RESONANCE,wide("Trail Resonance").as_ptr());
    AppendMenuW(popup,MF_STRING|if opts.style==Style::Intelligence&&opts.harmonic.silk_undulation{MF_CHECKED}else{0},
        SILK_UNDULATION,wide("Silk Undulation (Intelligence)").as_ptr());
    for (first,label,current) in [(TRAIL_BASS,"Bass trail intensity",opts.harmonic.trail_bass),(TRAIL_HIGH,"Hi-hat trail intensity",opts.harmonic.trail_high)]{
        let sub=CreatePopupMenu();if sub.is_null(){continue}
        for (i,level) in TRAIL_LEVELS.into_iter().enumerate(){
            AppendMenuW(sub,MF_STRING|if current==level{MF_CHECKED}else{0},first+i,wide(&format!("{level}%")).as_ptr());
        }
        AppendMenuW(popup,MF_POPUP,sub as usize,wide(label).as_ptr());
    }
    let mix=CreatePopupMenu();
    if !mix.is_null(){
        AppendMenuW(mix,MF_STRING,BALANCE,wide("Reset to balanced response").as_ptr());
        AppendMenuW(mix,MF_SEPARATOR,0,ptr::null());
        for (band,label) in ["Sub-bass","Bass","Low mids","Vocals / mids","Presence","Treble"].into_iter().enumerate(){
            let submenu=CreatePopupMenu();if submenu.is_null(){continue}
            for i in 0..=20{AppendMenuW(submenu,MF_STRING|if opts.bands[band] as usize==i*5{MF_CHECKED}else{0},
                BAND+band*BAND_STRIDE+i,wide(&format!("{}%",i*5)).as_ptr());}
            AppendMenuW(mix,MF_POPUP,submenu as usize,wide(label).as_ptr());
        }
        AppendMenuW(popup,MF_POPUP,mix as usize,wide("Advanced audio response").as_ptr());
    }
    AppendMenuW(menu,MF_POPUP,popup as usize,wide("Spectrum Flow").as_ptr());
}
fn band_command(id:usize)->Option<(usize,u8)>{let delta=id.checked_sub(BAND)?;let band=delta/BAND_STRIDE;let step=delta%BAND_STRIDE;
    (band<BAND_COUNT&&step<=20).then_some((band,(step*5) as u8))}
pub fn handles(id:usize)->bool{id==OPEN_SETUP||id==OPEN_PANEL||id==TOGGLE||id==TOGGLE_AMBIENT||id==MAC_ASCENT||id==MAC_INTELLIGENCE||id==BASS_AWAKENING||id==TRAIL_RESONANCE||id==SILK_UNDULATION||(TRAIL_BASS..TRAIL_BASS+TRAIL_LEVELS.len()).contains(&id)||(TRAIL_HIGH..TRAIL_HIGH+TRAIL_LEVELS.len()).contains(&id)||id==BALANCE||band_command(id).is_some()}
pub unsafe fn command(hwnd:HWND,id:usize){
    if id==OPEN_SETUP{harmonic_onboarding::open(hwnd);return}
    if id==OPEN_PANEL{open_panel(hwnd);return}
    let opts=change_options(|opts|{
        if id==TOGGLE{opts.enabled=!opts.enabled}
        else if id==TOGGLE_AMBIENT{opts.ambient=!opts.ambient}
        else if id==MAC_ASCENT{opts.style=Style::Ascent;opts.enabled=true;}
        else if id==MAC_INTELLIGENCE{opts.style=Style::Intelligence;opts.enabled=true;}
        else if id==BASS_AWAKENING{opts.harmonic.bass_awakening=!opts.harmonic.bass_awakening;}
        else if id==TRAIL_RESONANCE{
            let was_on=opts.harmonic.trail_resonance&&opts.style==Style::Intelligence;
            opts.harmonic.trail_resonance=!was_on;
            if !was_on{opts.style=Style::Intelligence;opts.enabled=true;}
        }
        else if id==SILK_UNDULATION{
            let was_on=opts.harmonic.silk_undulation&&opts.style==Style::Intelligence;
            opts.harmonic.silk_undulation=!was_on;
            if !was_on{opts.style=Style::Intelligence;opts.enabled=true;}
        }
        else if (TRAIL_BASS..TRAIL_BASS+TRAIL_LEVELS.len()).contains(&id){opts.harmonic.trail_bass=TRAIL_LEVELS[id-TRAIL_BASS];}
        else if (TRAIL_HIGH..TRAIL_HIGH+TRAIL_LEVELS.len()).contains(&id){opts.harmonic.trail_high=TRAIL_LEVELS[id-TRAIL_HIGH];}
        else if id==BALANCE{opts.bands=BAND_DEFAULTS}
        else if let Some((band,value))=band_command(id){opts.bands[band]=value}
    });
    save(opts);poll(hwnd);invalidate_panel();
}

#[cfg(test)]
mod options_tests{
    use super::*;
    #[test] fn settings_migrate_and_round_trip(){
        let old=parse_options("true\n4\n80\ncorner\n25\n60\n80\n60\n40\nsix-band-v2\n65\n80\n35\n60\n30\n35\n");
        assert!(old.enabled&&!old.ambient&&!old.writing);
        assert_eq!(old.bands,[65,80,35,60,30,35]);
        assert_eq!(old.extension,35);
        let opts=Options{ambient:true,writing:true,brightness:43,extension:92,breath_speed:78,..old};
        let result=parse_options(&encode_options(opts));
        assert!(result.ambient&&result.writing&&result.enabled);
        assert_eq!((result.brightness,result.extension,result.breath_speed),(43,92,78));
        assert_eq!(result.bands,old.bands);
        assert_eq!((result.thickness,result.pulse,result.falloff,result.emphasis),(4,80,25,60));
        assert!(result.style==Style::Corner);
        let opts=Options{style:Style::Intelligence,harmonic:HarmonicSettings{top:true,inset:4,bloom:10,profile:2,bass_awakening:false,edge_dissolve:92,bass_threshold:78,saturation:175,..HarmonicSettings::default()},..opts};
        let result=parse_options(&encode_options(opts));
        assert!(result.style==Style::Intelligence);assert_eq!(result.harmonic,opts.harmonic);
        let encoded=encode_options(opts);
        let before_trails=encoded.split("trail-resonance-v1\n").next().unwrap();
        assert_eq!(parse_options(before_trails).harmonic,opts.harmonic);
        let trail_opts=Options{harmonic:HarmonicSettings{trail_resonance:true,trail_bass:70,trail_high:42,..opts.harmonic},..opts};
        assert_eq!(parse_options(&encode_options(trail_opts)).harmonic,trail_opts.harmonic);
        let silk_opts=Options{harmonic:HarmonicSettings{silk_undulation:true,..trail_opts.harmonic},..trail_opts};
        let with_silk=encode_options(silk_opts);
        assert_eq!(parse_options(&with_silk).harmonic,silk_opts.harmonic);
        let before_silk=with_silk.split("silk-undulation-v1\n").next().unwrap();
        assert_eq!(parse_options(before_silk).harmonic,trail_opts.harmonic);
        assert!(handles(SILK_UNDULATION));
        let previous=before_trails.trim_end_matches('\n').rsplit_once('\n').unwrap().0;
        let migrated=parse_options(previous);
        assert_eq!(migrated.harmonic,HarmonicSettings{saturation:100,..opts.harmonic});
        let earlier=previous.rsplit_once('\n').unwrap().0;
        assert_eq!(parse_options(earlier).harmonic,HarmonicSettings{bass_threshold:60,saturation:100,..opts.harmonic});
        assert_eq!(parse_options(&format!("{previous}\n255")).harmonic.saturation,200);
    }
}

// Compact dedicated settings window, opened directly from Arco's Appearance
// panel. All controls respond live. Mouse drag, Tab/Shift-Tab, arrows,
// Home/End, Space and Enter work without reopening a tray menu.
const PANEL_W:i32=520;
const PANEL_H:i32=735;
const PANEL_STYLE:u32=WS_OVERLAPPED|WS_CAPTION|WS_SYSMENU;
const PANEL_CLASS:&str="ArcoSpectrumControlsV3";
fn row_count()->usize{if options().style.harmonic(){17}else{12}}
const TRACK_LEFT:i32=244;
const TRACK_RIGHT:i32=451;
const MAC_LABELS:[&str;9]=["Intensity","Edge inset","Bloom width","Responsiveness","Bass hit threshold","Maximum side reach","Silk diffusion","Edge dissolve","Saturation"];
const LABELS:[&str;7]=["Audio responsiveness","Brightness","Wave softness","Corner emphasis","Side extension","Glow size","Breathing speed"];
thread_local!{
    static PANEL:Cell<HWND>=Cell::new(ptr::null_mut());
    static PANEL_REGISTERED:Cell<bool>=const{Cell::new(false)};
    static PANEL_OWNER:Cell<HWND>=Cell::new(ptr::null_mut());
    static PANEL_FOCUS:Cell<usize>=const{Cell::new(0)};
    static PANEL_DRAG:Cell<Option<usize>>=const{Cell::new(None)};
}
fn row_rect(i:usize)->DipRect{
    match i{
        0..=2=>DipRect::new(18,78+i as i32*37,484,34),
        3=>DipRect::new(18,193,484,35),
        4..=12 if options().style.harmonic()=>DipRect::new(18,244+(i as i32-4)*36,484,33),
        4..=11=>DipRect::new(18,244+(i as i32-4)*41,484,37),
        13..=16=>DipRect::new(18,572+(i as i32-13)*38,484,35),
        _=>DipRect::new(18,645,484,35),
    }
}
fn row_at(x:i32,y:i32)->Option<usize>{(0..row_count()).find(|&i|row_rect(i).contains(x,y))}
fn is_slider(i:usize)->bool{if options().style.harmonic(){(4..=12).contains(&i)}else{(4..=10).contains(&i)}}
fn slider_value(o:Options,i:usize)->u8{
    if o.style.harmonic(){let h=o.harmonic;return match i{4=>h.intensity,5=>h.inset,6=>h.bloom,7=>h.responsiveness,8=>h.bass_threshold,9=>h.side_reach,10=>h.diffusion,11=>h.edge_dissolve,_=>h.saturation}}
    match i{4=>o.pulse,5=>o.brightness,6=>o.falloff,7=>o.emphasis,8=>o.extension,9=>o.thickness,_=>o.breath_speed}
}
fn slider_range(i:usize)->(u8,u8){
    if options().style.harmonic(){match i{5=>(0,12),6=>(2,12),12=>(0,200),_=>(0,100)}}else if i==9{(1,10)}else{(0,100)}
}
fn set_slider(i:usize,v:u8)->Options{
    let (min,max)=slider_range(i);let v=v.clamp(min,max);
    change_options(|o|{
        if o.style.harmonic(){let h=&mut o.harmonic;match i{4=>h.intensity=v,5=>h.inset=v,6=>h.bloom=v,7=>h.responsiveness=v,8=>h.bass_threshold=v,9=>h.side_reach=v,10=>h.diffusion=v,11=>h.edge_dissolve=v,12=>h.saturation=v,_=>{}}}
        else{match i{4=>o.pulse=v,5=>o.brightness=v,6=>o.falloff=v,7=>o.emphasis=v,8=>o.extension=v,9=>o.thickness=v,10=>o.breath_speed=v,_=>{}}}
    })
}
pub unsafe fn invalidate_panel(){PANEL.with(|p|{let h=p.get();if !h.is_null(){InvalidateRect(h,ptr::null(),0);}});}
pub unsafe fn close_panel(){
    PANEL.with(|p|{let hwnd=p.get();if !hwnd.is_null(){DestroyWindow(hwnd);}});
}
unsafe fn panel_changed(opts:Options,commit:bool){
    if commit{save(opts);}
    let owner=PANEL_OWNER.with(Cell::get);
    if !owner.is_null(){poll(owner);}
    invalidate_panel();
}
unsafe fn apply_row(i:usize,reverse:bool){
    let opts=change_options(|o|match i{
        0=>o.enabled=!o.enabled,1=>o.ambient=!o.ambient,2=>o.writing=!o.writing,
        3=>o.style=if reverse{o.style.prev()}else{o.style.next()},
        13 if o.style.harmonic()=>o.harmonic.top=!o.harmonic.top,
        14 if o.style.harmonic()=>o.harmonic.profile=(o.harmonic.profile+if reverse{2}else{1})%3,
        15 if o.style.harmonic()=>o.harmonic.travel=(o.harmonic.travel+if reverse{2}else{1})%3,
        16 if o.style.harmonic()=>o.harmonic=HarmonicSettings::default(),
        11=>{let enabled=o.enabled;let ambient=o.ambient;let writing=o.writing;let style=o.style;let harmonic=o.harmonic;
            *o=Options{enabled,ambient,writing,style,harmonic,..Options::default()};},
        _=>{}
    });
    panel_changed(opts,true);
}
unsafe fn drag_slider(i:usize,x:i32){
    let (min,max)=slider_range(i);
    let t=(x-TRACK_LEFT).clamp(0,TRACK_RIGHT-TRACK_LEFT) as f32/(TRACK_RIGHT-TRACK_LEFT) as f32;
    let value=(min as f32+(max-min) as f32*t).round() as u8;
    set_slider(i,value);invalidate_panel();
}
unsafe fn panel_size(dpi:u32)->RECT{
    let mut r=RECT{left:0,top:0,right:scaled(PANEL_W,dpi),bottom:scaled(PANEL_H,dpi)};
    if AdjustWindowRectExForDpi(&mut r,PANEL_STYLE,0,WS_EX_TOOLWINDOW,dpi)==0{
        AdjustWindowRectEx(&mut r,PANEL_STYLE,0,WS_EX_TOOLWINDOW);
    }
    r
}
pub unsafe fn open_panel(owner:HWND){
    let existing=PANEL.with(Cell::get);
    if !existing.is_null(){ShowWindow(existing,SW_RESTORE);SetForegroundWindow(existing);invalidate_panel();return}
    let instance=GetModuleHandleW(ptr::null());
    if !PANEL_REGISTERED.with(Cell::get){
        let class=wide(PANEL_CLASS);
        let wc=WNDCLASSW{style:0,lpfnWndProc:Some(panel_proc),cbClsExtra:0,cbWndExtra:0,hInstance:instance,
            hIcon:ptr::null_mut(),hCursor:LoadCursorW(ptr::null_mut(),IDC_ARROW),hbrBackground:ptr::null_mut(),
            lpszMenuName:ptr::null_mut(),lpszClassName:class.as_ptr()};
        if RegisterClassW(&wc)==0{return}
        PANEL_REGISTERED.with(|p|p.set(true));
    }
    PANEL_OWNER.with(|p|p.set(owner));
    let dpi=window_dpi(owner);let bounds=panel_size(dpi);
    let mut parent:RECT=mem::zeroed();GetWindowRect(owner,&mut parent);
    let mut monitor_info:MONITORINFO=mem::zeroed();monitor_info.cbSize=mem::size_of::<MONITORINFO>() as u32;
    let monitor=MonitorFromWindow(owner,MONITOR_DEFAULTTONEAREST);
    GetMonitorInfoW(monitor,&mut monitor_info);
    let work=monitor_info.rcWork;
    let ww=(bounds.right-bounds.left).min((work.right-work.left).max(320));
    let hh=(bounds.bottom-bounds.top).min((work.bottom-work.top).max(400));
    let cx=(parent.left+(parent.right-parent.left-ww)/2).clamp(work.left,(work.right-ww).max(work.left));
    let cy=(parent.top+(parent.bottom-parent.top-hh)/2).clamp(work.top,(work.bottom-hh).max(work.top));
    let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW,wide(PANEL_CLASS).as_ptr(),wide("Arco - Spectrum Flow").as_ptr(),
        PANEL_STYLE,cx,cy,ww,hh,owner,ptr::null_mut(),instance,ptr::null());
    if hwnd.is_null(){return}
    PANEL.with(|p|p.set(hwnd));PANEL_FOCUS.with(|p|p.set(0));
    let dark:i32=fluent_theme().dark as i32;
    DwmSetWindowAttribute(hwnd,20,&dark as *const _ as *const c_void,4);
    ShowWindow(hwnd,SW_SHOW);SetForegroundWindow(hwnd);InvalidateRect(hwnd,ptr::null(),0);
}
unsafe fn panel_xy(hwnd:HWND,lp:LPARAM)->(i32,i32){
    let mut r:RECT=mem::zeroed();GetClientRect(hwnd,&mut r);
    let x=(lp as u16 as i16) as i32;let y=((lp>>16) as u16 as i16) as i32;
    (x*PANEL_W/r.right.max(1),y*PANEL_H/r.bottom.max(1))
}
unsafe extern "system" fn panel_proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
    match msg{
        WM_ERASEBKGND=>1,
        WM_PAINT=>{paint_panel(hwnd);0}
        WM_CLOSE=>{save(options());DestroyWindow(hwnd);0}
        WM_DESTROY=>{PANEL.with(|p|p.set(ptr::null_mut()));PANEL_DRAG.with(|p|p.set(None));0}
        WM_THEMECHANGED|WM_SYSCOLORCHANGE|WM_SETTINGCHANGE=>{
            let dark:i32=fluent_theme().dark as i32;DwmSetWindowAttribute(hwnd,20,&dark as *const _ as *const c_void,4);
            InvalidateRect(hwnd,ptr::null(),0);0
        }
        WM_DPICHANGED=>{
            let suggested=lp as *const RECT;
            if !suggested.is_null(){let r=*suggested;let size=panel_size((wp&0xffff) as u32);
                let mut info:MONITORINFO=mem::zeroed();info.cbSize=mem::size_of::<MONITORINFO>() as u32;
                GetMonitorInfoW(MonitorFromRect(&r,MONITOR_DEFAULTTONEAREST),&mut info);
                let work=info.rcWork;let w=(size.right-size.left).min((work.right-work.left).max(320));
                let h=(size.bottom-size.top).min((work.bottom-work.top).max(400));
                let x=r.left.clamp(work.left,(work.right-w).max(work.left));let y=r.top.clamp(work.top,(work.bottom-h).max(work.top));
                SetWindowPos(hwnd,ptr::null_mut(),x,y,w,h,SWP_NOZORDER|SWP_NOACTIVATE);}
            InvalidateRect(hwnd,ptr::null(),0);0
        }
        WM_LBUTTONDOWN=>{
            let (x,y)=panel_xy(hwnd,lp);
            if let Some(i)=row_at(x,y){
                PANEL_FOCUS.with(|p|p.set(i));
                if is_slider(i){PANEL_DRAG.with(|p|p.set(Some(i)));SetCapture(hwnd);drag_slider(i,x);}
                else{apply_row(i,false);}
            }0
        }
        WM_MOUSEMOVE=>{
            if let Some(i)=PANEL_DRAG.with(Cell::get){let (x,_)=panel_xy(hwnd,lp);drag_slider(i,x);}
            0
        }
        WM_LBUTTONUP|WM_CAPTURECHANGED|WM_CANCELMODE=>{
            let drag=PANEL_DRAG.with(|p|p.replace(None));
            if let Some(i)=drag{
                if msg==WM_LBUTTONUP{let (x,_)=panel_xy(hwnd,lp);drag_slider(i,x);}
                save(options());if msg==WM_LBUTTONUP{ReleaseCapture();}
            }0
        }
        WM_KEYDOWN=>{
            let i=PANEL_FOCUS.with(Cell::get).min(row_count()-1);
            match wp{
                0x1b=>{save(options());DestroyWindow(hwnd);}
                0x09=>{
                    let shift=windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10)<0;
                    PANEL_FOCUS.with(|p|p.set((i+if shift{row_count()-1}else{1})%row_count()));invalidate_panel();
                }
                0x20|0x0d if !is_slider(i)=>apply_row(i,false),
                0x25|0x27 if i==3||(options().style.harmonic()&&(13..=15).contains(&i))=>apply_row(i,wp==0x25),
                0x25|0x27|0x26|0x28|0x24|0x23 if is_slider(i)=>{
                    let (min,max)=slider_range(i);let current=slider_value(options(),i);
                    let step=if max<=12{1}else{5};
                    let value=match wp{0x24=>min,0x23=>max,0x25|0x28=>current.saturating_sub(step),_=>current.saturating_add(step)};
                    let opts=set_slider(i,value);panel_changed(opts,true);
                }
                _=>{}
            }0
        }
        _=>DefWindowProcW(hwnd,msg,wp,lp),
    }
}
unsafe fn paint_panel(hwnd:HWND){
    let mut ps:PAINTSTRUCT=mem::zeroed();let target=BeginPaint(hwnd,&mut ps);if target.is_null(){return}
    let mut rect:RECT=mem::zeroed();GetClientRect(hwnd,&mut rect);
    let dc=CreateCompatibleDC(target);if dc.is_null(){EndPaint(hwnd,&ps);return}
    let buffer=CreateCompatibleBitmap(target,rect.right.max(1),rect.bottom.max(1));
    if buffer.is_null(){DeleteDC(dc);EndPaint(hwnd,&ps);return}
    let old=SelectObject(dc,buffer);let theme=fluent_theme();let bg=CreateSolidBrush(rgb_to_colorref(theme.base));
    FillRect(dc,&rect,bg);DeleteObject(bg);
    SetMapMode(dc,MM_ANISOTROPIC);SetWindowExtEx(dc,PANEL_W,PANEL_H,ptr::null_mut());
    SetViewportExtEx(dc,rect.right.max(1),rect.bottom.max(1),ptr::null_mut());
    let o=options();let focus=PANEL_FOCUS.with(Cell::get);
    let text=rgb_to_colorref(theme.text);let secondary=rgb_to_colorref(theme.secondary);
    let surface=rgb_to_colorref(theme.surface);let control=rgb_to_colorref(theme.control);
    let accent=rgb_to_colorref(theme.accent);let track=rgb_to_colorref(theme.track);
    words(dc,24,18,"Spectrum Flow",24,600,text);
    let status=if o.style.harmonic(){
        STATE.with(|s|{let s=s.borrow();if !o.enabled{"Mac motion · off"}else if s.worker.as_ref().is_some_and(|w|w.signal.harmonic().active()){"Live · system audio"}else{"Waiting for system audio"}})
    }else{"Live controls for audio motion and ambient light"};
    words(dc,24,49,status,13,400,secondary);
    for (i,label,on) in [(0,"Music response",o.enabled),(1,"Ambient Breath",o.ambient),(2,"Writing glow (keyboard activity)",o.writing)]{
        let r=row_rect(i);
        shape(dc,r.x,r.y,r.w,r.h,8,if focus==i{control}else{surface});
        words(dc,30,r.y+8,label,14,500,text);
        shape(dc,442,r.y+6,43,22,22,if on{accent}else{track});
        shape(dc,if on{465}else{445},r.y+9,16,16,16,rgb_to_colorref(theme.thumb));
    }
    let r=row_rect(3);shape(dc,r.x,r.y,r.w,r.h,8,if focus==3{control}else{surface});
    words(dc,30,r.y+9,"Visual style",14,500,text);
    words(dc,280,r.y+9,o.style.label(),14,500,text);words(dc,475,r.y+9,"›",18,500,accent);
    for i in 4..=(if o.style.harmonic(){12}else{10}){
        let r=row_rect(i);let (min,max)=slider_range(i);let v=slider_value(o,i);
        shape(dc,r.x,r.y,r.w,r.h,8,if focus==i{control}else{surface});
        words(dc,30,r.y+10,if o.style.harmonic(){MAC_LABELS[i-4]}else{LABELS[i-4]},14,400,text);
        let x=TRACK_LEFT+(TRACK_RIGHT-TRACK_LEFT)*(v-min) as i32/(max-min) as i32;
        let cy=r.y+18;
        shape(dc,TRACK_LEFT,cy-2,TRACK_RIGHT-TRACK_LEFT,4,4,track);
        if x>TRACK_LEFT{shape(dc,TRACK_LEFT,cy-2,x-TRACK_LEFT,4,4,accent);}
        shape(dc,x-8,cy-8,16,16,16,rgb_to_colorref(theme.thumb));
        shape(dc,x-4,cy-4,8,8,8,accent);
        let label=if o.style.harmonic()&&max==12{format!("{v} px")}else if !o.style.harmonic()&&i==9{format!("{v}/10")}else{format!("{v}%")};
        words(dc,462,r.y+10,&label,12,500,secondary);
    }
    if o.style.harmonic(){
        for (i,label,value) in [(13,"Position",if o.harmonic.top{"Top"}else{"Bottom"}),(14,"Motion personality",["Subtle","Adaptive","Expressive"][o.harmonic.profile as usize]),(15,"Bass travel",["Sides","Across","Both"][o.harmonic.travel as usize])] {
            let r=row_rect(i);shape(dc,r.x,r.y,r.w,r.h,8,if focus==i{control}else{surface});
            words(dc,30,r.y+9,label,14,500,text);words(dc,323,r.y+9,value,14,500,text);words(dc,475,r.y+9,"›",18,500,accent);
        }
    }
    let reset=if o.style.harmonic(){16}else{11};
    let r=row_rect(reset);shape(dc,r.x,r.y,r.w,r.h,8,if focus==reset{control}else{surface});
    words(dc,30,r.y+9,"Restore visual defaults",14,500,accent);
    SetMapMode(dc,MM_TEXT);BitBlt(target,0,0,rect.right,rect.bottom,dc,0,0,SRCCOPY);
    SelectObject(dc,old);DeleteObject(buffer);DeleteDC(dc);EndPaint(hwnd,&ps);
}
