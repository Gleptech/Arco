// Native Windows backing-pixel adapter for the Mac Harmonic contour.
use super::*;
use crate::harmonic::{Geometry, Motion, Pixel, Reading, Settings};

struct Tile{surface:Surface,lookup:Vec<Pixel>,section:usize}
struct Display{monitor:MonitorRect,geometry:Geometry,scale:f64,tiles:Vec<Tile>}
impl Display{
    unsafe fn new(m:&MonitorRect,g:Geometry,scale:f64)->Self{
        let radius=((g.radius*scale).round() as i32).min(m.width/2).min(m.height/2);
        let margin=(g.far*scale).round() as i32;
        let inset=(g.inset*scale).round() as i32;
        let wide=((g.bloom+36.0)*scale).ceil() as i32;
        let side_h=(m.height-radius-margin).max(0);
        let side_y=if g.top{radius}else{margin};
        let corner_y=if g.top{0}else{m.height-radius};
        let across_y=if g.top{inset}else{m.height-inset-wide};
        let rects=[
            (inset,side_y,wide.min(m.width/2-inset),side_h),
            ((m.width-inset-wide).max(m.width/2),side_y,wide.min(m.width/2-inset),side_h),
            (0,corner_y,radius,radius),
            (m.width-radius,corner_y,radius,radius),
            (radius,across_y,(m.width-2*radius).max(0),wide),
        ];
        let mut tiles=Vec::new();
        for (section,(x,y,w,h)) in rects.into_iter().enumerate(){
            if w<=0||h<=0||w as i64*h as i64>=1_500_000{continue}
            if let Some(surface)=Surface::new(m,x,y,w,h){
                let mut lookup=Vec::with_capacity(w as usize*h as usize);
                for row in 0..h{for col in 0..w{
                    lookup.push(g.sample((x as f64+col as f64+0.5)/scale,(y as f64+row as f64+0.5)/scale));
                }}
                tiles.push(Tile{surface,lookup,section});
            }
        }
        Self{monitor:m.clone(),geometry:g,scale,tiles}
    }
    unsafe fn draw(&mut self,corner:HWND,motion:&Motion,settings:Settings){
        let frame=motion.frame(self.geometry,settings);
        for tile in &mut self.tiles {
            let s=&mut tile.surface;
            if !frame.section_visible(self.geometry,tile.section){s.hide();continue}
            let pixels=std::slice::from_raw_parts_mut(s.bits,s.w as usize*s.h as usize*4);
            let mut visible=false;
            for (p,lookup) in pixels.chunks_exact_mut(4).zip(&tile.lookup){
                let rgba=frame.pixel(*lookup);visible|=rgba[3]>0;p.copy_from_slice(&rgba);
            }
            if !visible{s.hide();continue}
            let dst=POINT{x:self.monitor.left+s.x,y:self.monitor.top+s.y};let src=POINT{x:0,y:0};
            let size=SIZE{cx:s.w,cy:s.h};
            let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
            if UpdateLayeredWindow(s.hwnd,ptr::null_mut(),&dst,&size,s.dc,&src,0,&blend,ULW_ALPHA)!=0&&!s.shown{
                ShowWindow(s.hwnd,SW_SHOWNOACTIVATE);
                SetWindowPos(s.hwnd,corner,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOOWNERZORDER);
                s.shown=true;
            }
        }
    }
}
#[derive(Default)]
pub(super) struct Renderer{motion:Motion,displays:Vec<Display>,last:Option<Instant>}
impl Renderer{
    pub(super) fn visible(&self)->bool{self.motion.visible()}
    pub(super) fn clear(&mut self){*self=Self::default()}
    pub(super) unsafe fn raise(&self){for d in &self.displays{for t in &d.tiles{if t.surface.shown{raise_overlay(t.surface.hwnd);}}}}
    pub(super) unsafe fn tick(&mut self,reading:Reading,intelligence:bool,settings:Settings,reduced:bool){
        let now=Instant::now();
        let dt=self.last.map(|t|now.duration_since(t).as_secs_f64()).unwrap_or(1.0/60.0);
        // Match the source Mac 60 Hz motion cadence even on a high-refresh PC.
        if dt<1.0/65.0{return}
        self.last=Some(now);self.motion.advance(reading,dt,intelligence,settings,reduced);
        if !self.motion.visible(){self.displays.clear();self.last=None;return}
        OVERLAYS.with(|o|{
            let overlays=o.borrow();
            self.displays.retain(|d|overlays.iter().any(|(_,m)|*m==d.monitor));
            for (corner,m) in overlays.iter(){
                let enabled=if is_active_display(m){ENABLED.with(Cell::get)}else{stored_profile(&m.id).enabled};
                if !enabled{self.displays.retain(|d|d.monitor!=*m);continue}
                let scale=window_dpi(*corner).max(96) as f64/96.0;
                let (radius,_)=render_profile(m);
                // Existing PC corner radius is in backing pixels; the Mac controls are logical points.
                let g=Geometry::new(m.width as f64/scale,m.height as f64/scale,radius as f64/scale,settings);
                let idx=self.displays.iter().position(|d|d.monitor==*m);
                let i=if let Some(i)=idx{
                    if self.displays[i].geometry!=g||self.displays[i].scale!=scale{
                        self.displays[i]=Display::new(m,g,scale);
                    }i
                }else{
                    self.displays.push(Display::new(m,g,scale));self.displays.len()-1
                };
                self.displays[i].draw(*corner,&self.motion,settings);
            }
        });
    }
}
