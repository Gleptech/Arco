// Native Windows backing-pixel adapter for the Mac Harmonic contour.
// Diagnostic lab: same contour samples, but one layered window per display.
// Only the perimeter is rasterized; the transparent center is cleared once.
use super::*;
use crate::harmonic::{Frame, Geometry, Motion, Pixel, Reading, Settings, tile_rects};
use std::io::Write;

type Rect=(i32,i32,i32,i32);
struct Tile{rect:Rect,surface:Option<Surface>,lookup:Vec<Pixel>,first_steady:usize,lit:bool}
struct Display{
    monitor:MonitorRect,geometry:Geometry,scale:f64,tiles:Vec<Tile>,
    single:Option<Surface>,diagnostics:bool,last_log:Option<Instant>,
}

// Same BGRA values and same edge sampling in both layouts. A destination
// stride allows narrow tiles to write directly into a shared backing DIB.
fn raster_region(dst:&mut [u8],stride:usize,rect:Rect,lookup:&[Pixel],frame:&Frame)->bool{
    let (x,y,w,h)=rect;let w=w as usize;
    let mut visible=false;
    for row in 0..h as usize{
        let offset=((y as usize+row)*stride+x as usize)*4;
        let line=&mut dst[offset..offset+w*4];
        for (p,sample) in line.chunks_exact_mut(4).zip(&lookup[row*w..(row+1)*w]){
            let rgba=frame.pixel(*sample);visible|=rgba[3]>0;p.copy_from_slice(&rgba);
        }
    }
    visible
}
fn clear_region(dst:&mut [u8],stride:usize,rect:Rect){
    let (x,y,w,h)=rect;
    for row in 0..h as usize{
        let offset=((y as usize+row)*stride+x as usize)*4;
        dst[offset..offset+w as usize*4].fill(0);
    }
}
unsafe fn present(s:&mut Surface,m:&MonitorRect,corner:HWND)->bool{
    let dst=POINT{x:m.left+s.x,y:m.top+s.y};let src=POINT{x:0,y:0};
    let size=SIZE{cx:s.w,cy:s.h};
    let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
    let ok=UpdateLayeredWindow(s.hwnd,ptr::null_mut(),&dst,&size,s.dc,&src,0,&blend,ULW_ALPHA)!=0;
    if ok&&!s.shown{
        ShowWindow(s.hwnd,SW_SHOWNOACTIVATE);
        SetWindowPos(s.hwnd,corner,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOOWNERZORDER);
        s.shown=true;
    }
    ok
}

// Sample the actual alpha of a long, straight portion at and beyond the
// old horizontal backing-window edge. Independent of the chosen compositor.
// Offset 0 = last row inside the old band, positive = farther inward.
fn boundary_alpha(g:Geometry,w:i32,h:i32,scale:f64,frame:&Frame)->[u8;9]{
    let (_,y,_,depth)=tile_rects(g,w,h,scale)[0];
    let inner=if g.top{depth-1}else{y};
    let dir=if g.top{1}else{-1};
    let offsets=[-16,-8,-4,-2,-1,0,1,2,8];
    std::array::from_fn(|i|{
        let py=inner+dir*offsets[i];
        if py<0||py>=h{return 0}
        ((w/4)..(w*3/4)).step_by(8).map(|px|
            frame.pixel(g.sample((px as f64+0.5)/scale,(py as f64+0.5)/scale))[3]
        ).max().unwrap_or(0)
    })
}

// In single-window mode include a small transparent guard beyond the old
// support. This also checks for source pixels beyond the old tile boundary
// without doing any full-screen CPU rasterization. Rectangles remain disjoint.
fn guarded_rects(g:Geometry,w:i32,h:i32,scale:f64,guard:bool)->[Rect;4]{
    if !guard{return tile_rects(g,w,h,scale)}
    let original=tile_rects(g,w,h,scale);
    let extra=(12.0*scale).ceil() as i32;
    let depth=(original[0].3+extra).min(h/2);
    let wide=(original[1].2+extra).min(w/2);
    let center=(w-2*wide).max(0);
    [(wide,if g.top{0}else{h-depth},center,depth),(0,0,wide,h),
     (w-wide,0,wide,h),(wide,if g.top{h-depth}else{0},center,depth)]
}
impl Display{
    unsafe fn new(m:&MonitorRect,g:Geometry,scale:f64)->Self{
        let mode=std::env::var("ARCO_HARMONIC_COMPOSITOR").unwrap_or_else(|_|"single".into());
        // This is a diagnostic, not the future optimized production path.
        // Avoid pathological allocations above UHD; retain the tiled fallback.
        let single=if mode!="tiles"&&m.width as i64*m.height as i64<=8_500_000{
            Surface::new(m,0,0,m.width,m.height)
        }else{None};
        if let Some(s)=single.as_ref(){
            std::slice::from_raw_parts_mut(s.bits,s.w as usize*s.h as usize*4).fill(0);
        }
        let rects=guarded_rects(g,m.width,m.height,scale,single.is_some()&&mode!="single-exact");
        let mut tiles=Vec::new();
        for rect @ (x,y,w,h) in rects{
            if w<=0||h<=0||w as i64*h as i64>=1_500_000{continue}
            let surface=if single.is_some(){None}else{
                let Some(s)=Surface::new(m,x,y,w,h)else{continue};
                Some(s)
            };
            let mut lookup=Vec::with_capacity(w as usize*h as usize);
            for row in 0..h{for col in 0..w{
                lookup.push(g.sample((x as f64+col as f64+0.5)/scale,(y as f64+row as f64+0.5)/scale));
            }}
            let first_steady=lookup.iter().filter_map(|p|p.steady_index()).min().unwrap_or(usize::MAX);
            tiles.push(Tile{rect,surface,lookup,first_steady,lit:false});
        }
        Self{monitor:m.clone(),geometry:g,scale,tiles,single,
            diagnostics:std::env::var("ARCO_HARMONIC_DIAGNOSTICS").ok().as_deref()==Some("1"),last_log:None}
    }
    unsafe fn draw(&mut self,corner:HWND,motion:&Motion,settings:Settings){
        let started=Instant::now();
        let frame=motion.frame(self.geometry,settings);
        let mut submitted=true;
        if let Some(s)=self.single.as_mut(){
            // A single Window / UpdateLayeredWindow call, one alpha field.
            // No surface joins can appear between the anchor and side runs.
            let dst=std::slice::from_raw_parts_mut(s.bits,s.w as usize*s.h as usize*4);
            let stride=s.w as usize;
            let mut visible=false;
            for tile in &mut self.tiles{
                if frame.tile_visible(tile.first_steady){
                    tile.lit=raster_region(dst,stride,tile.rect,&tile.lookup,&frame);
                }else if tile.lit{
                    clear_region(dst,stride,tile.rect);tile.lit=false;
                }
                visible|=tile.lit;
            }
            if visible{submitted=present(s,&self.monitor,corner);}else{s.hide();}
        }else{
            for tile in &mut self.tiles{
                let Some(s)=tile.surface.as_mut()else{continue};
                if !frame.tile_visible(tile.first_steady){s.hide();continue}
                let dst=std::slice::from_raw_parts_mut(s.bits,s.w as usize*s.h as usize*4);
                if !raster_region(dst,s.w as usize,(0,0,s.w,s.h),&tile.lookup,&frame){s.hide();continue}
                submitted&=present(s,&self.monitor,corner);
            }
        }
        if self.diagnostics&&self.last_log.is_none_or(|t|t.elapsed().as_secs_f64()>=2.0){
            self.last_log=Some(Instant::now());
            let alpha=boundary_alpha(self.geometry,self.monitor.width,self.monitor.height,self.scale,&frame);
            let mode=if self.single.is_some(){"single"}else{"tiles"};
            let pixels:usize=self.tiles.iter().map(|t|t.lookup.len()).sum();
            // Bounded, opt-in numeric log. No audio, window content, display
            // names, or user identifiers are recorded.
            if let Ok(mut f)=std::fs::OpenOptions::new().create(true).append(true)
                .open(std::env::temp_dir().join("Arco-Harmonic-Diagnostics.txt")){
                let _=writeln!(f,"mode={mode} {}x{} dpi_scale={:.2} radius={:.1} inset={} bloom={} dissolve={} intensity={} top={} old_band={} alpha[-16,-8,-4,-2,-1,0,+1,+2,+8]={alpha:?} raster_pixels={pixels} submit_ms={:.2} ok={submitted}",
                    self.monitor.width,self.monitor.height,self.scale,self.geometry.radius,settings.inset,settings.bloom,
                    settings.edge_dissolve,settings.intensity,settings.top,
                    tile_rects(self.geometry,self.monitor.width,self.monitor.height,self.scale)[0].3,
                    started.elapsed().as_secs_f64()*1000.0);
            }
        }
    }
    unsafe fn raise(&self){
        if let Some(s)=self.single.as_ref(){if s.shown{raise_overlay(s.hwnd);}}
        for tile in &self.tiles{
            if let Some(s)=tile.surface.as_ref(){if s.shown{raise_overlay(s.hwnd);}}
        }
    }
}
#[derive(Default)]
pub(super) struct Renderer{motion:Motion,displays:Vec<Display>,last:Option<Instant>}
impl Renderer{
    pub(super) fn visible(&self)->bool{self.motion.visible()}
    pub(super) fn clear(&mut self){self.motion.restart();self.displays.clear();self.last=None;}
    pub(super) unsafe fn raise(&self){for d in &self.displays{d.raise();}}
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

#[cfg(test)]
mod seam_tests{
    use super::*;
    fn motion(settings:Settings)->Motion{
        let mut m=Motion::default();
        let mut r=Reading{rms:0.16,bass:0.95,mid:0.45,treble:0.60,adaptive_bass:0.96,
            bass_hit_impact:1.0,bass_hit_confidence:0.99,..Reading::default()};
        for i in 0..160{
            r.timestamp=Some(Instant::now());
            if i==140{r.bass_hit_serial=1;}
            m.advance(r,1.0/60.0,true,settings,false);
        }
        m
    }
    #[test]fn shared_raster_matches_tiled_bytes_and_leaves_center_clear(){
        let (w,h)=(640i32,360i32);
        let settings=Settings{intensity:90,..Settings::default()};
        let g=Geometry::new(w as f64,h as f64,32.0,settings);
        let m=motion(settings);let frame=m.frame(g,settings);
        let mut shared=vec![0;w as usize*h as usize*4];
        let mut expected=shared.clone();
        for rect @ (x,y,rw,rh) in tile_rects(g,w,h,1.0){
            let lookup:Vec<_>=(0..rh).flat_map(|row|(0..rw).map(move |col|g.sample((x+col) as f64+0.5,(y+row) as f64+0.5))).collect();
            let mut tile=vec![0;rw as usize*rh as usize*4];
            raster_region(&mut tile,rw as usize,(0,0,rw,rh),&lookup,&frame);
            raster_region(&mut shared,w as usize,rect,&lookup,&frame);
            for row in 0..rh as usize{
                let offset=((y as usize+row)*w as usize+x as usize)*4;
                expected[offset..offset+rw as usize*4].copy_from_slice(&tile[row*rw as usize*4..(row+1)*rw as usize*4]);
            }
        }
        assert_eq!(shared,expected);
        assert!(shared.iter().any(|&v|v>0));
        let center=((h/2*w+w/2)*4) as usize;assert_eq!(shared[center..center+4],[0;4]);
        for rect in tile_rects(g,w,h,1.0){clear_region(&mut shared,w as usize,rect);}
        assert!(shared.iter().all(|&v|v==0));
    }
    #[test]fn old_straight_boundary_reaches_transparency_during_active_motion(){
        for top in [false,true]{
            for scale in [1.0,1.5,2.0]{
                for dissolve in [0,75,100]{
                    let s=Settings{top,intensity:100,bloom:12,inset:12,edge_dissolve:dissolve,saturation:200,..Settings::default()};
                    let g=Geometry::new(1920.0/scale,1080.0/scale,32.0/scale,s);
                    let m=motion(s);let f=m.frame(g,s);
                    let a=boundary_alpha(g,1920,1080,scale,&f);
                    assert!(a[5..].iter().all(|&v|v<=1),"alpha at boundary: {a:?}");
                }
            }
        }
    }
    #[test]fn guarded_perimeter_is_disjoint_and_leaves_middle_unallocated(){
        let s=Settings::default();let g=Geometry::new(1920.0,1080.0,32.0,s);
        let rects=guarded_rects(g,1920,1080,1.0,true);
        assert_eq!(rects[0].3,tile_rects(g,1920,1080,1.0)[0].3+12);
        let area:i32=rects.iter().map(|r|r.2*r.3).sum();assert!(area<1920*1080/4);
        for (i,a) in rects.iter().enumerate(){for b in &rects[i+1..]{
            assert!(a.0+a.2<=b.0||b.0+b.2<=a.0||a.1+a.3<=b.1||b.1+b.3<=a.1);
        }}
    }
}
