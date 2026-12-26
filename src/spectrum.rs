// Independent Spectrum Flow overlay. One narrow, cached layered DIB per display;
// Arco's existing corner mask, privacy dots and arrival effects stay above it.
use super::*;
use super::spectrum_audio::Worker;
use super::spectrum_math::{self, Transition, PolarEcho, EchoInk, Resonance, BAND_COUNT, BAND_DEFAULTS};
use std::sync::atomic::Ordering;
use std::time::Instant;

pub const POLL_TIMER:usize=55;
const TOGGLE:usize=220;
const THICKNESS:usize=230;
const PULSE:usize=250;
const STYLE_RAINBOW:usize=270;
const STYLE_POLAR:usize=271;
const STYLE_CORNER:usize=272;
const FALLOFF:usize=280;
const CORNER:usize=290;
const BAND:usize=320;
const BAND_STRIDE:usize=32;
const BALANCE:usize=BAND+BAND_COUNT*BAND_STRIDE;
#[derive(Clone,Copy,PartialEq,Eq)]
enum Style {Rainbow,Polar,Corner}

#[derive(Clone,Copy)]
struct Options {enabled:bool, thickness:u8, pulse:u8,style:Style,falloff:u8,emphasis:u8,bands:[u8;BAND_COUNT]}
impl Default for Options {fn default()->Self{Self{enabled:false,thickness:1,pulse:100,style:Style::Corner,falloff:75,emphasis:80,bands:BAND_DEFAULTS}}}
struct Layer {
    monitor:MonitorRect, hwnd:HWND, dc:HDC, bitmap:HBITMAP, old:HGDIOBJ,
    bits:*mut u8, height:i32, transition:Transition, shown:bool,
}
impl Drop for Layer {
    fn drop(&mut self){unsafe{
        DestroyWindow(self.hwnd);
        SelectObject(self.dc,self.old);
        DeleteObject(self.bitmap);
        DeleteDC(self.dc);
    }}
}
impl Layer {
    unsafe fn new(monitor:&MonitorRect)->Option<Self>{
        if monitor.width<=0 || monitor.height<=0{return None}
        // Existing radius is bounded to 35 px; enough for 10px stroke and AA.
        let height=monitor.height.min(47);
        let hwnd=CreateWindowExW(WS_EX_LAYERED|WS_EX_TRANSPARENT|WS_EX_TOPMOST|WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,
            wide(CLASS_NAME).as_ptr(),wide("Arco Spectrum Flow").as_ptr(),WS_POPUP,
            monitor.left,monitor.top,monitor.width,height,ptr::null_mut(),ptr::null_mut(),
            GetModuleHandleW(ptr::null()),ptr::null());
        if hwnd.is_null(){return None}
        let dc=CreateCompatibleDC(ptr::null_mut());
        if dc.is_null(){DestroyWindow(hwnd);return None}
        let mut info:BITMAPINFO=mem::zeroed();
        info.bmiHeader=BITMAPINFOHEADER{biSize:mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth:monitor.width,biHeight:-height,biPlanes:1,biBitCount:32,biCompression:BI_RGB,..mem::zeroed()};
        let mut bits=ptr::null_mut();
        let bitmap=CreateDIBSection(dc,&info,DIB_RGB_COLORS,&mut bits,ptr::null_mut(),0);
        if bitmap.is_null() || bits.is_null(){
            if !bitmap.is_null(){DeleteObject(bitmap);}DeleteDC(dc);DestroyWindow(hwnd);return None
        }
        let old=SelectObject(dc,bitmap);
        if old.is_null() || old as isize == -1 {
            DeleteObject(bitmap);DeleteDC(dc);DestroyWindow(hwnd);return None
        }
        Some(Self{monitor:monitor.clone(),hwnd,dc,bitmap,old,bits:bits.cast(),height,
            transition:Transition::default(),shown:false})
    }
    unsafe fn frame(&mut self,corner:HWND,radius:f32,opts:Options,phase:f32,level:f32,echo:Option<&EchoInk>,resonance:Option<&Resonance>,target:bool,dt:f32){
        self.transition.step(target,dt);
        let t=self.transition;
        let thickness=opts.thickness as f32*t.width;
        let corner_ink=resonance.map(|r|r.ink(opts.falloff as f32/100.,opts.pulse as f32/100.,
            opts.bands.map(|v|v as f32/100.),spectrum_math::corner_span(self.monitor.width as usize,radius,thickness),
            opts.emphasis as f32/100.));
        let echo=corner_ink.as_ref().or(echo);
        if t.progress<=0.00001 || t.width<=0.001 || echo.is_some_and(|ink|ink.iter().all(|v|v.1==0.0)) {
            if self.shown {ShowWindow(self.hwnd,SW_HIDE);self.shown=false;}
            return
        }
        let w=self.monitor.width as usize;
        let h=self.height as usize;
        let pixels=std::slice::from_raw_parts_mut(self.bits,w*h*4);
        if let Some(ink)=echo {
            spectrum_math::raster_polar(pixels,w,h,radius,thickness,t.progress,ink);
        } else {
            spectrum_math::raster(pixels,w,h,radius,thickness,t.progress,phase,opts.pulse as f32/100.0,level);
        }
        let destination=POINT{x:self.monitor.left,y:self.monitor.top};
        let source=POINT{x:0,y:0};
        let size=SIZE{cx:self.monitor.width,cy:self.height};
        let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
        if UpdateLayeredWindow(self.hwnd,ptr::null_mut(),&destination,&size,self.dc,&source,0,&blend,ULW_ALPHA)!=0 && !self.shown{
            ShowWindow(self.hwnd,SW_SHOWNOACTIVATE);
            SetWindowPos(self.hwnd,corner,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOOWNERZORDER);
            self.shown=true;
        }
    }
}
struct State {opts:Options, worker:Option<Worker>, layers:Vec<Layer>, playing:bool,
    last:Instant,phase:f32,level:f32,locked:bool,echo:PolarEcho,resonance:Resonance}
impl Default for State {
    fn default()->Self{Self{opts:Options::default(),worker:None,layers:Vec::new(),playing:false,last:Instant::now(),phase:0.0,level:0.0,locked:false,echo:PolarEcho::default(),resonance:Resonance::default()}}
}
thread_local! {static STATE:RefCell<State>=RefCell::new(State::default());}
fn path()->Option<std::path::PathBuf>{Some(config_path()?.with_file_name("spectrum-flow.txt"))}
pub fn load(){
    if let Some(p)=path(){
        if let Ok(text)=std::fs::read_to_string(p){
            let mut it=text.lines();let enabled=it.next()==Some("true");
            let thickness=it.next().and_then(|s|s.parse::<u8>().ok()).unwrap_or(1).clamp(1,10);
            let pulse=it.next().and_then(|s|s.parse::<u8>().ok()).unwrap_or(100).min(100);
            let style=match it.next(){Some("rainbow")=>Style::Rainbow,Some("polar-classic")=>Style::Polar,_=>Style::Corner};
            let falloff=it.next().and_then(|s|s.parse::<u8>().ok()).unwrap_or(75).min(100);
            let emphasis=it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(80).min(100);
            let legacy=[80,65,50].map(|default|it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(default).min(100));
            // Keep the original three lines for older Arco builds. Legacy
            // custom settings are split into pairs; the old untouched defaults
            // migrate to the more balanced six-band preset.
            let bands=if it.next()==Some("six-band-v2") {
                BAND_DEFAULTS.map(|default|it.next().and_then(|v|v.parse::<u8>().ok()).unwrap_or(default).min(100))
            }else if legacy==[80,65,50]{BAND_DEFAULTS}else{
                [legacy[0],legacy[0],legacy[1],legacy[1],legacy[2],legacy[2]]
            };
            STATE.with(|s|s.borrow_mut().opts=Options{enabled,thickness,pulse,style,falloff,emphasis,bands});
        }
    }
}
fn save(opts:Options){
    if let Some(p)=path(){
        if let Some(parent)=p.parent(){let _=std::fs::create_dir_all(parent);}
        let mut settings=format!("{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\nsix-band-v2\n",opts.enabled,opts.thickness,opts.pulse,match opts.style{Style::Rainbow=>"rainbow",Style::Polar=>"polar-classic",Style::Corner=>"corner"},opts.falloff,opts.emphasis,opts.bands[1],opts.bands[3],opts.bands[5]);
        for value in opts.bands {settings.push_str(&format!("{value}\n"));}
        if let Err(e)=std::fs::write(p,settings){eprintln!("Spectrum Flow settings: {e}");}
    }
}
pub unsafe fn menu(menu:HMENU){
    let popup=CreatePopupMenu();
    if popup.is_null(){return}
    let opts=STATE.with(|s|s.borrow().opts);
    AppendMenuW(popup,MF_STRING|if opts.enabled{MF_CHECKED}else{0},TOGGLE,wide("Enable Spectrum Flow").as_ptr());
    let style=CreatePopupMenu();
    if !style.is_null(){
        for (id,label,value) in [(STYLE_CORNER,"Polar Echo - Corner Resonance",Style::Corner),(STYLE_POLAR,"Polar Echo (Classic)",Style::Polar),(STYLE_RAINBOW,"Rainbow",Style::Rainbow)] {
            AppendMenuW(style,MF_STRING|if opts.style==value{MF_CHECKED}else{0},id,wide(label).as_ptr());
        }
        AppendMenuW(popup,MF_POPUP,style as usize,wide("Visual style").as_ptr());
    }
    let thickness=CreatePopupMenu();
    if !thickness.is_null(){
        for i in 1..=10 {
            AppendMenuW(thickness,MF_STRING|if opts.thickness as usize==i{MF_CHECKED}else{0},THICKNESS+i,wide(&format!("{i} px")).as_ptr());
        }
        AppendMenuW(popup,MF_POPUP,thickness as usize,wide("Thickness").as_ptr());
    }
    let pulse=CreatePopupMenu();
    if !pulse.is_null(){
        for i in 0..=10 {
            AppendMenuW(pulse,MF_STRING|if opts.pulse as usize==i*10{MF_CHECKED}else{0},PULSE+i,wide(&format!("{}%",i*10)).as_ptr());
        }
        AppendMenuW(popup,MF_POPUP,pulse as usize,wide("Pulse intensity").as_ptr());
    }
    if opts.style!=Style::Rainbow {
        let falloff=CreatePopupMenu();
        if !falloff.is_null(){
            for i in 0..=4 {
                AppendMenuW(falloff,MF_STRING|if opts.falloff as usize==i*25{MF_CHECKED}else{0},FALLOFF+i,wide(&format!("{}%",i*25)).as_ptr());
            }
            AppendMenuW(popup,MF_POPUP,falloff as usize,wide("Gradient falloff").as_ptr());
        }
    }
    if opts.style==Style::Corner {
        let corner=CreatePopupMenu();
        if !corner.is_null(){
            for i in 0..=10{
                AppendMenuW(corner,MF_STRING|if opts.emphasis as usize==i*10{MF_CHECKED}else{0},CORNER+i,wide(&format!("{}%",i*10)).as_ptr());
            }
            AppendMenuW(popup,MF_POPUP,corner as usize,wide("Corner emphasis").as_ptr());
        }
        let mix=CreatePopupMenu();
        if !mix.is_null(){
            AppendMenuW(mix,MF_STRING,BALANCE,wide("Reset to balanced response").as_ptr());
            AppendMenuW(mix,MF_SEPARATOR,0,ptr::null());
            for (band,label) in ["Sub-bass (20-60 Hz)","Bass (60-250 Hz)","Low mids (250-500 Hz)","Vocals / mids (500 Hz-2 kHz)","Presence (2-4 kHz)","Treble (4-20 kHz)"].into_iter().enumerate(){
                let menu=CreatePopupMenu();
                if menu.is_null(){continue}
                for i in 0..=20{
                    AppendMenuW(menu,MF_STRING|if opts.bands[band] as usize==i*5{MF_CHECKED}else{0},BAND+band*BAND_STRIDE+i,wide(&format!("{}%",i*5)).as_ptr());
                }
                AppendMenuW(mix,MF_POPUP,menu as usize,wide(label).as_ptr());
            }
            AppendMenuW(popup,MF_POPUP,mix as usize,wide("Audio response").as_ptr());
        }
    }
    AppendMenuW(menu,MF_POPUP,popup as usize,wide("Ambient Awareness / Spectrum Flow").as_ptr());
}
pub fn handles(id:usize)->bool{id==TOGGLE || (THICKNESS+1..=THICKNESS+10).contains(&id) || (PULSE..=PULSE+10).contains(&id)||id==STYLE_RAINBOW||id==STYLE_POLAR||id==STYLE_CORNER||(FALLOFF..=FALLOFF+4).contains(&id)||(CORNER..=CORNER+10).contains(&id)||id==BALANCE||band_command(id).is_some()}
fn band_command(id:usize)->Option<(usize,u8)>{let delta=id.checked_sub(BAND)?;let band=delta/BAND_STRIDE;let step=delta%BAND_STRIDE;(band<BAND_COUNT && step<=20).then_some((band,(step*5) as u8))}
pub unsafe fn command(hwnd:HWND,id:usize){
    let opts=STATE.with(|s|{
        let mut s=s.borrow_mut();
        if id==TOGGLE{s.opts.enabled=!s.opts.enabled}
        else if (THICKNESS+1..=THICKNESS+10).contains(&id){s.opts.thickness=(id-THICKNESS) as u8}
        else if (PULSE..=PULSE+10).contains(&id){s.opts.pulse=((id-PULSE)*10) as u8}
        else if id==STYLE_RAINBOW||id==STYLE_POLAR||id==STYLE_CORNER{
            let style=if id==STYLE_POLAR{Style::Polar}else if id==STYLE_CORNER{Style::Corner}else{Style::Rainbow};
            if s.opts.style!=style {s.opts.style=style;s.echo.clear();s.resonance.clear();}
        }
        else if (FALLOFF..=FALLOFF+4).contains(&id){s.opts.falloff=((id-FALLOFF)*25) as u8}
        else if (CORNER..=CORNER+10).contains(&id){s.opts.emphasis=((id-CORNER)*10) as u8}
        else if id==BALANCE{s.opts.bands=BAND_DEFAULTS;}
        else if let Some((band,value))=band_command(id){s.opts.bands[band]=value;}
        s.opts
    });
    save(opts);poll(hwnd);
}
pub unsafe fn start(hwnd:HWND){SetTimer(hwnd,POLL_TIMER,100,None);poll(hwnd);}
pub unsafe fn poll(hwnd:HWND){
    STATE.with(|s|{
        let mut s=s.borrow_mut();
        if s.opts.enabled && !s.locked {
            if s.worker.is_none(){s.worker=Some(Worker::start());}
        } else {s.worker=None;}
        let playing=s.worker.as_ref().is_some_and(|w|w.signal.playing.load(Ordering::Relaxed));
        if playing && !s.playing && !s.layers.iter().any(|l|l.transition.progress>0.0){s.last=Instant::now();}
        s.playing=playing;
    });
    if active(){start_motion_clock(hwnd);}
}
pub fn active()->bool{STATE.with(|s|{let s=s.borrow();s.playing||s.layers.iter().any(|l|l.transition.progress>0.0||l.transition.target)})}
pub unsafe fn tick(){
    STATE.with(|s|{
        let mut s=s.borrow_mut();
        let now=Instant::now();
        let dt=now.duration_since(s.last).as_secs_f32().min(0.1);
        s.last=now;
        s.phase=(s.phase+dt/spectrum_math::LOOP).rem_euclid(1.0);
        let level=s.worker.as_ref().map(|w|f32::from_bits(w.signal.level.load(Ordering::Relaxed))).unwrap_or(0.0);
        s.level=spectrum_math::envelope(s.level,level,dt);
        let opts=s.opts;let playing=s.playing;let phase=s.phase;
        let echo=if opts.style==Style::Polar {
            s.echo.step(level,dt,playing,opts.pulse as f32/100.0);
            Some(s.echo.ink(opts.falloff as f32/100.0,opts.pulse as f32/100.0))
        }else{None};
        if opts.style==Style::Corner {
            let bands=s.worker.as_ref().map(|w|w.signal.bands()).unwrap_or([0.;BAND_COUNT]);
            s.resonance.step(bands,dt,playing);
        }
        let level=s.level;
        let state=&mut *s;
        let resonance=(opts.style==Style::Corner).then_some(&state.resonance);
        OVERLAYS.with(|o|{
            let overlays=o.borrow();
            state.layers.retain(|l|overlays.iter().any(|(_,m)|*m==l.monitor));
            for (corner,monitor) in overlays.iter(){
                let enabled=if is_active_display(monitor){ENABLED.with(Cell::get)}else{stored_profile(&monitor.id).enabled};
                let target=playing && enabled;
                let index=state.layers.iter().position(|l|l.monitor==*monitor);
                let index=if let Some(i)=index{i}else if target{
                    if let Some(layer)=Layer::new(monitor){state.layers.push(layer);state.layers.len()-1}else{continue}
                }else{continue};
                let (radius,_)=render_profile(monitor);
                state.layers[index].frame(*corner,radius,opts,phase,level,echo.as_ref(),resonance,target,dt);
            }
        });
        if !playing {
            state.layers.retain(|l|l.transition.progress>0.0||l.transition.target);
            if state.layers.is_empty(){state.echo.clear();state.resonance.clear();}
        }
    });
}
pub unsafe fn raise(){
    STATE.with(|s|{
        for l in &s.borrow().layers {if l.shown{raise_overlay(l.hwnd);}}
    });
}
pub unsafe fn lock(hwnd:HWND,locked:bool){
    STATE.with(|s|{let mut s=s.borrow_mut();s.locked=locked;if locked{s.layers.clear();s.echo.clear();s.resonance.clear();}});
    poll(hwnd);
}
pub unsafe fn stop(hwnd:HWND){
    KillTimer(hwnd,POLL_TIMER);
    STATE.with(|s|{let mut s=s.borrow_mut();s.worker=None;s.layers.clear();s.playing=false;s.echo.clear();s.resonance.clear();});
}
