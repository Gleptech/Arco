// A foreground-only, versioned introduction. Preview is an isolated visual
// simulation; it never starts an audio worker or changes live settings.
use super::*;
use crate::harmonic::{Geometry, Motion, Pixel, Reading};

const W:i32=552;
const H:i32=552;
const PW:i32=504;
const PH:i32=168;
const CLASS:&str="ArcoHarmonicSetupV1";
const STYLE:u32=WS_OVERLAPPED|WS_CAPTION|WS_SYSMENU;
const TIMER:usize=1;
const SKIP:usize=90;
const BACK:usize=91;
const NEXT:usize=92;
const REPLAY:usize=93;

struct Setup{
    owner:HWND, draft:Options,page:u8,focus:usize,drag:Option<usize>,
    motion:Motion,last:Instant,elapsed:f64,geometry:Option<Geometry>,lookup:Vec<Pixel>,
    backdrop:Vec<[u8;3]>,image:Vec<u8>,
}
impl Setup{
    fn new(owner:HWND)->Self{
        let mut draft=options();
        // An existing Mac mode, including its calibration, is never reset.
        if !draft.style.harmonic(){draft.style=Style::Intelligence;}
        Self{owner,draft,page:0,focus:NEXT,drag:None,motion:Motion::default(),last:Instant::now(),
            elapsed:0.0,geometry:None,lookup:Vec::new(),backdrop:Vec::new(),image:vec![0;(PW*PH*4) as usize]}
    }
    fn replay(&mut self){self.motion.restart();self.elapsed=0.0;self.last=Instant::now();}
    fn prepare(&mut self){
        // The live renderer's actual geometry and alpha kernel, at preview
        // dimensions. The background is a purely visual dark wallpaper.
        let g=Geometry::new(PW as f64,PH as f64,24.0,self.draft.harmonic);
        if self.geometry==Some(g){return}
        self.geometry=Some(g);self.lookup.clear();self.backdrop.clear();
        for y in 0..PH{for x in 0..PW{
            let px=x as f64+0.5;let py=y as f64+0.5;
            self.lookup.push(g.sample(px,py));
            let dx=px/PW as f64;let dy=py/PH as f64;
            let blue=(-((dx-0.76)/0.49).powi(2)-((dy-0.18)/0.85).powi(2)).exp();
            let lilac=(-((dx-0.18)/0.45).powi(2)-((dy-0.81)/0.80).powi(2)).exp();
            let cx=px.min(PW as f64-px);let cy=py.min(PH as f64-py);
            let outside=cx<24.0&&cy<24.0&&(24.0-cx).hypot(24.0-cy)>24.0;
            self.backdrop.push(if outside{[11,9,8]}else{
                [(25.0+48.0*blue+20.0*lilac) as u8,(15.0+25.0*blue+8.0*lilac) as u8,(13.0+7.0*blue+32.0*lilac) as u8]
            });
        }}
    }
    fn update(&mut self){
        let now=Instant::now();let dt=now.duration_since(self.last).as_secs_f64().min(0.10);
        self.last=now;self.elapsed+=dt;
        let reduced=STATE.with(|s|s.borrow().reduced);
        // Synthetic scalar energy only: no track, sound generation, capture,
        // microphone, or media session. Explicitly labeled in the UI.
        let t=self.elapsed;let phase=(t/0.94).fract();
        let peak=(-phase*7.0).exp();let beat=(t/0.94) as u64;
        let reading=Reading{timestamp:Some(now),rms:0.1,bass:0.40+peak*0.46,
            adaptive_bass:0.43+peak*0.44,mid:0.38+0.14*(t*2.4).sin(),treble:0.26+0.12*(t*4.6).cos(),
            serial:(t/0.94) as u64+1,adaptive_serial:(t/0.94) as u64+1,impact:0.82,adaptive_impact:0.86,
            bass_hit_serial:(t/0.94) as u64+1,bass_hit_impact:0.86,bass_hit_confidence:0.85,bass_hit_drop:beat>=5&&(beat-5)%24==0,
            accent_serial:[(t/0.72) as u64+1,(t/0.235) as u64+1],accent_impact:[0.66,0.52],
            surge_serial:if beat>=8{(beat-8)/20+1}else{0},surge_confidence:0.95,surge_impact:0.94,stereo_balance:0.0};
        self.motion.advance(reading,dt,self.draft.style==Style::Intelligence,self.draft.harmonic,reduced);
        self.prepare();
        let frame=self.motion.frame(self.geometry.unwrap(),self.draft.harmonic);
        for (i,((dst,p),bg)) in self.image.chunks_exact_mut(4).zip(&self.lookup).zip(&self.backdrop).enumerate(){
            let mut v=frame.pixel(*p);
            if let Some(flash)=frame.arrival(){
                if let Some(sample)=crate::arrival::Sample::new((i%PW as usize) as f32+0.5,(i/PW as usize) as f32+0.5,PW as f32,PH as f32,24.0){flash.over(sample,&mut v);}
            }
            let alpha=v[3] as u32;
            for c in 0..3{dst[c]=(v[c] as u32+(bg[c] as u32*(255-alpha)+127)/255).min(255) as u8;}
            dst[3]=255;
        }
    }
    fn buttons(&self)->Vec<(usize,DipRect)>{
        let mut rows=match self.page{
            0=>vec![(0,DipRect::new(24,294,248,75)),(1,DipRect::new(280,294,248,75))],
            1=>vec![(0,DipRect::new(24,286,504,35)),(1,DipRect::new(24,326,504,42)),
                (2,DipRect::new(24,372,504,42)),(3,DipRect::new(24,418,504,42))],
            _=>vec![(0,DipRect::new(24,294,504,53)),(1,DipRect::new(24,355,504,53))],
        };
        rows.push((REPLAY,DipRect::new(368,248,160,32)));
        rows.push((SKIP,DipRect::new(24,496,122,36)));
        if self.page>0{rows.push((BACK,DipRect::new(279,496,112,36)));}
        rows.push((NEXT,DipRect::new(402,496,126,36)));
        rows
    }
    fn is_slider(&self,id:usize)->bool{self.page==1&&(1..=3).contains(&id)}
    fn slider(&self,id:usize)->(u8,u8,u8){
        match id{1=>(0,100,self.draft.harmonic.intensity),2=>(2,12,self.draft.harmonic.bloom),
            _=>(0,100,self.draft.harmonic.edge_dissolve)}
    }
    fn set_slider(&mut self,id:usize,v:u8){
        let (min,max,_)=self.slider(id);let v=v.clamp(min,max);
        match id{1=>self.draft.harmonic.intensity=v,2=>self.draft.harmonic.bloom=v,_=>self.draft.harmonic.edge_dissolve=v}
    }
    fn slide_to(&mut self,id:usize,x:i32){
        let (min,max,_)=self.slider(id);
        let v=min as f64+(max-min) as f64*(x-252).clamp(0,214) as f64/214.0;
        self.set_slider(id,v.round() as u8);
    }
    fn activate(&mut self,id:usize)->Action{
        match id{
            SKIP=>return Action::Skip,
            BACK=>{self.page=self.page.saturating_sub(1);self.focus=NEXT;}
            NEXT if self.page==2=>return Action::Finish(self.owner,self.draft),
            NEXT=>{self.page+=1;self.focus=NEXT;}
            REPLAY=>self.replay(),
            0 if self.page==0=>self.draft.style=Style::Intelligence,
            1 if self.page==0=>self.draft.style=Style::Ascent,
            0 if self.page==1=>self.draft.harmonic.top=!self.draft.harmonic.top,
            0 if self.page==2=>self.draft.enabled=!self.draft.enabled,
            1 if self.page==2=>{if self.draft.style==Style::Intelligence{self.draft.harmonic.bass_awakening=!self.draft.harmonic.bass_awakening;}},
            _=>{}
        }
        Action::None
    }
}
enum Action{None,Skip,Finish(HWND,Options)}
thread_local!{
    static WINDOW:Cell<HWND>=Cell::new(ptr::null_mut());
    static REGISTERED:Cell<bool>=const{Cell::new(false)};
    static SETUP:RefCell<Option<Setup>>=const{RefCell::new(None)};
}
fn marker()->Option<std::path::PathBuf>{Some(config_path()?.with_file_name("harmonic-onboarding-v1.txt"))}
fn complete_marker(){if let Some(p)=marker(){
    if let Some(parent)=p.parent(){let _=std::fs::create_dir_all(parent);}
    if let Err(err)=std::fs::write(p,"completed\n"){eprintln!("Harmonic setup marker: {err}");}
}}
pub(super) unsafe fn maybe_open(owner:HWND){
    if !std::env::args().any(|a|a=="--hidden")&&marker().is_some_and(|p|!p.exists()){open(owner);}
}
pub(super) unsafe fn close(){let h=WINDOW.with(Cell::get);if !h.is_null(){DestroyWindow(h);}}
unsafe fn bounds(dpi:u32)->RECT{
    let mut r=RECT{left:0,top:0,right:scaled(W,dpi),bottom:scaled(H,dpi)};
    if AdjustWindowRectExForDpi(&mut r,STYLE,0,WS_EX_TOOLWINDOW,dpi)==0{AdjustWindowRectEx(&mut r,STYLE,0,WS_EX_TOOLWINDOW);}
    r
}
pub(super) unsafe fn open(owner:HWND){
    let existing=WINDOW.with(Cell::get);
    if !existing.is_null(){ShowWindow(existing,SW_RESTORE);SetForegroundWindow(existing);return;}
    let instance=GetModuleHandleW(ptr::null());
    if !REGISTERED.with(Cell::get){
        let class=wide(CLASS);
        let wc=WNDCLASSW{style:0,lpfnWndProc:Some(proc),cbClsExtra:0,cbWndExtra:0,hInstance:instance,
            hIcon:ptr::null_mut(),hCursor:LoadCursorW(ptr::null_mut(),IDC_ARROW),hbrBackground:ptr::null_mut(),
            lpszMenuName:ptr::null_mut(),lpszClassName:class.as_ptr()};
        if RegisterClassW(&wc)==0{return}
        REGISTERED.with(|r|r.set(true));
    }
    let mut info:MONITORINFO=mem::zeroed();info.cbSize=mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(owner,MONITOR_DEFAULTTONEAREST),&mut info)==0{return}
    let r=bounds(window_dpi(owner));let work=info.rcWork;
    let w=(r.right-r.left).min(work.right-work.left);let h=(r.bottom-r.top).min(work.bottom-work.top);
    let x=work.left+(work.right-work.left-w)/2;let y=work.top+(work.bottom-work.top-h)/2;
    SETUP.with(|s|*s.borrow_mut()=Some(Setup::new(owner)));
    let hwnd=CreateWindowExW(WS_EX_TOOLWINDOW,wide(CLASS).as_ptr(),wide("Arco — Harmonic setup").as_ptr(),
        STYLE,x,y,w,h,owner,ptr::null_mut(),instance,ptr::null());
    if hwnd.is_null(){SETUP.with(|s|*s.borrow_mut()=None);return}
    WINDOW.with(|v|v.set(hwnd));
    let dark=fluent_theme().dark as i32;DwmSetWindowAttribute(hwnd,20,(&dark as *const i32).cast(),4);
    SetTimer(hwnd,TIMER,33,None);ShowWindow(hwnd,SW_SHOW);SetForegroundWindow(hwnd);InvalidateRect(hwnd,ptr::null(),0);
}
unsafe fn coords(hwnd:HWND,lp:LPARAM)->(i32,i32){
    let mut r:RECT=mem::zeroed();GetClientRect(hwnd,&mut r);
    ((lp as u16 as i16) as i32*W/r.right.max(1),((lp>>16) as u16 as i16) as i32*H/r.bottom.max(1))
}
unsafe fn handle(hwnd:HWND,action:Action){
    match action{
        Action::None=>{InvalidateRect(hwnd,ptr::null(),0);}
        Action::Skip=>{complete_marker();DestroyWindow(hwnd);}
        Action::Finish(owner,draft)=>{
            let opts=change_options(|o|{o.style=draft.style;o.enabled=draft.enabled;o.harmonic=draft.harmonic;});
            save(opts);complete_marker();DestroyWindow(hwnd);poll(owner);invalidate_panel();
        }
    }
}
unsafe extern "system" fn proc(hwnd:HWND,msg:u32,wp:WPARAM,lp:LPARAM)->LRESULT{
    match msg{
        WM_ERASEBKGND=>1,
        WM_PAINT=>{paint(hwnd);0}
        WM_TIMER if wp==TIMER=>{if IsIconic(hwnd)==0&&IsWindowVisible(hwnd)!=0{InvalidateRect(hwnd,ptr::null(),0);}0}
        WM_CLOSE=>{DestroyWindow(hwnd);0}
        WM_DESTROY=>{KillTimer(hwnd,TIMER);WINDOW.with(|w|w.set(ptr::null_mut()));SETUP.with(|s|*s.borrow_mut()=None);0}
        WM_THEMECHANGED|WM_SYSCOLORCHANGE|WM_SETTINGCHANGE=>{
            let dark=fluent_theme().dark as i32;DwmSetWindowAttribute(hwnd,20,(&dark as *const i32).cast(),4);
            InvalidateRect(hwnd,ptr::null(),0);0
        }
        WM_DPICHANGED=>{
            if lp!=0{let r=*(lp as *const RECT);let b=bounds((wp&0xffff) as u32);
                let mut info:MONITORINFO=mem::zeroed();info.cbSize=mem::size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(MonitorFromRect(&r,MONITOR_DEFAULTTONEAREST),&mut info)!=0{
                    let a=info.rcWork;let w=(b.right-b.left).min(a.right-a.left);let h=(b.bottom-b.top).min(a.bottom-a.top);
                    SetWindowPos(hwnd,ptr::null_mut(),r.left.clamp(a.left,a.right-w),r.top.clamp(a.top,a.bottom-h),w,h,SWP_NOZORDER|SWP_NOACTIVATE);
                }
            }InvalidateRect(hwnd,ptr::null(),0);0
        }
        WM_LBUTTONDOWN=>{
            let (x,y)=coords(hwnd,lp);
            let (action,drag)=SETUP.with(|s|{let mut s=s.borrow_mut();let Some(s)=s.as_mut() else{return (Action::None,false)};
                if let Some((id,_))=s.buttons().into_iter().find(|(_,r)|r.contains(x,y)){
                    s.focus=id;if s.is_slider(id){s.drag=Some(id);s.slide_to(id,x);return (Action::None,true)}
                    return (s.activate(id),false)
                }(Action::None,false)});
            if drag{SetCapture(hwnd);}handle(hwnd,action);0
        }
        WM_MOUSEMOVE=>{let (x,_)=coords(hwnd,lp);
            SETUP.with(|s|{if let Some(s)=s.borrow_mut().as_mut(){if let Some(id)=s.drag{s.slide_to(id,x);}}});
            InvalidateRect(hwnd,ptr::null(),0);0
        }
        WM_LBUTTONUP|WM_CAPTURECHANGED|WM_CANCELMODE=>{
            let (x,_)=coords(hwnd,lp);
            let drag=SETUP.with(|s|{if let Some(s)=s.borrow_mut().as_mut(){if let Some(id)=s.drag.take(){if msg==WM_LBUTTONUP{s.slide_to(id,x);}return true}}false});
            if drag&&msg==WM_LBUTTONUP{ReleaseCapture();}0
        }
        WM_KEYDOWN=>{
            if wp==0x1b{DestroyWindow(hwnd);return 0}
            let action=SETUP.with(|s|{let mut s=s.borrow_mut();let Some(s)=s.as_mut() else{return Action::None};
                let id=s.focus;
                match wp{
                    0x09=>{let b=s.buttons();let i=b.iter().position(|(a,_)|*a==id).unwrap_or(0);
                        let shift=windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10)<0;
                        s.focus=b[(i+if shift{b.len()-1}else{1})%b.len()].0;}
                    0x20|0x0d if !s.is_slider(id)=>return s.activate(id),
                    0x25|0x27|0x26|0x28|0x24|0x23 if s.is_slider(id)=>{
                        let (min,max,v)=s.slider(id);let step=if max<=12{1}else{5};
                        s.set_slider(id,match wp{0x24=>min,0x23=>max,0x25|0x28=>v.saturating_sub(step),_=>v.saturating_add(step)});
                    }
                    _=>{}
                }Action::None});
            handle(hwnd,action);0
        }
        _=>DefWindowProcW(hwnd,msg,wp,lp)
    }
}
unsafe fn paint(hwnd:HWND){
    let mut ps:PAINTSTRUCT=mem::zeroed();let target=BeginPaint(hwnd,&mut ps);if target.is_null(){return}
    let mut r:RECT=mem::zeroed();GetClientRect(hwnd,&mut r);
    let dc=CreateCompatibleDC(target);
    if dc.is_null(){EndPaint(hwnd,&ps);return}
    let buffer=CreateCompatibleBitmap(target,r.right.max(1),r.bottom.max(1));
    if buffer.is_null(){DeleteDC(dc);EndPaint(hwnd,&ps);return}
    let old=SelectObject(dc,buffer);let theme=fluent_theme();
    let bg=CreateSolidBrush(rgb_to_colorref(theme.base));FillRect(dc,&r,bg);DeleteObject(bg);
    SetMapMode(dc,MM_ANISOTROPIC);SetWindowExtEx(dc,W,H,ptr::null_mut());SetViewportExtEx(dc,r.right.max(1),r.bottom.max(1),ptr::null_mut());
    let text=rgb_to_colorref(theme.text);let secondary=rgb_to_colorref(theme.secondary);
    let surface=rgb_to_colorref(theme.surface);let control=rgb_to_colorref(theme.control);
    let accent=rgb_to_colorref(theme.accent);let track=rgb_to_colorref(theme.track);let thumb=rgb_to_colorref(theme.thumb);
    SETUP.with(|s|{
        let mut s=s.borrow_mut();let Some(s)=s.as_mut() else{return};
        s.update();
        let (heading,description)=match s.page{
            0=>("Meet Harmonic","Ambient light that moves with your music."),
            1=>("Make it yours","Fine-tune the edge without changing the motion."),
            _=>("Ready to listen","Choose how Arco responds to system audio."),
        };
        words(dc,24,15,heading,27,600,text);words(dc,24,51,description,14,400,secondary);
        for i in 0..3{shape(dc,458+i*24,25,18,4,4,if i<=s.page as i32{accent}else{track});}
        // A single premultiplied contour over an opaque preview backdrop.
        let mut info:BITMAPINFO=mem::zeroed();
        info.bmiHeader=BITMAPINFOHEADER{biSize:mem::size_of::<BITMAPINFOHEADER>() as u32,biWidth:PW,biHeight:-PH,
            biPlanes:1,biBitCount:32,biCompression:BI_RGB,..mem::zeroed()};
        StretchDIBits(dc,24,76,PW,PH,0,0,PW,PH,s.image.as_ptr().cast(),&info,DIB_RGB_COLORS,SRCCOPY);
        words(dc,24,256,"Visual preview · simulated audio",12,400,secondary);
        if s.focus==REPLAY{shape(dc,368,248,160,32,7,control);}
        words(dc,379,256,"Replay activation",13,500,accent);
        let button=|id:usize,x:i32,y:i32,w:i32,h:i32,selected:bool|{
            shape(dc,x,y,w,h,10,if s.focus==id||selected{accent}else{surface});
            if s.focus==id||selected{shape(dc,x+2,y+2,w-4,h-4,8,control);}
        };
        match s.page{
            0=>{
                for (id,x,title,subtitle,style) in [(0,24,"Intelligence","Adaptive bass crests",Style::Intelligence),(1,280,"Ascent","White, organic pulses",Style::Ascent)]{
                    button(id,x,294,248,75,s.draft.style==style);
                    words(dc,x+14,307,title,17,600,text);words(dc,x+14,335,subtitle,13,400,secondary);
                    if s.draft.style==style{words(dc,x+220,307,"✓",17,600,accent);}
                }
                words(dc,24,389,"You can change styles anytime in Spectrum Flow.",13,400,secondary);
            }
            1=>{
                button(0,24,286,504,35,false);words(dc,38,295,"Placement",14,500,text);
                words(dc,399,295,if s.draft.harmonic.top{"Top edge ›"}else{"Bottom edge ›"},14,500,accent);
                for (id,y,label) in [(1,326,"Intensity"),(2,372,"Bloom width"),(3,418,"Edge dissolve")]{
                    let (min,max,v)=s.slider(id);let x=252+214*(v-min) as i32/(max-min) as i32;
                    button(id,24,y,504,42,false);words(dc,38,y+12,label,14,500,text);
                    shape(dc,252,y+19,214,4,4,track);if x>252{shape(dc,252,y+19,x-252,4,4,accent);}
                    shape(dc,x-7,y+14,14,14,14,thumb);shape(dc,x-4,y+17,8,8,8,accent);
                    words(dc,481,y+12,&if id==2{format!("{v} px")}else{format!("{v}%")},12,500,secondary);
                }
                words(dc,24,469,"Higher dissolve softens the glow at the corner joins.",12,400,secondary);
            }
            _=>{
                for (id,y,title,desc,on) in [(0,294,"Music response","React to the sound playing on this PC.",s.draft.enabled),
                    (1,355,"Bass activation wave",if s.draft.style==Style::Intelligence{"A traveling crest on real bass hits."}else{"Available in Intelligence mode."},s.draft.harmonic.bass_awakening&&s.draft.style==Style::Intelligence)]{
                    button(id,24,y,504,53,false);words(dc,38,y+6,title,15,600,text);words(dc,38,y+29,desc,12,400,secondary);
                    shape(dc,468,y+16,43,22,22,if on{accent}else{track});shape(dc,if on{492}else{471},y+19,16,16,16,thumb);
                }
                words(dc,24,429,"System audio is analyzed locally, never recorded.",13,400,secondary);
                words(dc,24,451,"Windows reduced-motion preferences are respected.",13,400,secondary);
            }
        }
        if s.focus==SKIP{shape(dc,24,496,122,36,8,control);}words(dc,34,506,"Skip setup",14,500,secondary);
        if s.page>0{button(BACK,279,496,112,36,false);words(dc,316,506,"Back",14,500,text);}
        shape(dc,402,496,126,36,8,accent);
        // Accent button uses a high-contrast foreground in both themes.
        let contrast=if theme.dark{rgb_to_colorref(0x101216)}else{rgb_to_colorref(0xffffff)};
        words(dc,if s.page==2{444}else{429},506,if s.page==2{"Finish"}else{"Continue"},14,600,contrast);
        if s.focus==NEXT{shape(dc,413,527,104,2,2,contrast);}
    });
    SetMapMode(dc,MM_TEXT);BitBlt(target,0,0,r.right,r.bottom,dc,0,0,SRCCOPY);
    SelectObject(dc,old);DeleteObject(buffer);DeleteDC(dc);EndPaint(hwnd,&ps);
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn setup_is_a_draft_and_keeps_motion_settings(){
        let original=options();
        let mut setup=Setup::new(ptr::null_mut());
        assert_eq!(setup.draft.harmonic,original.harmonic);
        assert!(matches!(setup.activate(NEXT),Action::None));
        setup.set_slider(3,93);
        assert_eq!(setup.draft.harmonic.edge_dissolve,93);
        assert_eq!(setup.draft.harmonic.diffusion,original.harmonic.diffusion);
        assert_eq!(options().harmonic,original.harmonic);
        assert!(matches!(setup.activate(NEXT),Action::None));
        assert!(matches!(setup.activate(NEXT),Action::Finish(_,draft) if draft.harmonic.edge_dissolve==93));
        assert_eq!(options().harmonic,original.harmonic);
    }
}
