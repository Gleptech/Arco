// Native Windows backing-pixel adapter for the Mac Harmonic contour.
use super::*;
use crate::harmonic::{Geometry, Motion, Pixel, Reading, Settings, tile_rects};

// Diagnostics-only helpers: retain the existing narrow raster tiles, then
// either present them normally or copy their exact BGRA pixels into one DIB.
struct Tile{surface:Surface,lookup:Vec<Pixel>,first_steady:usize,rendered:bool}
struct Display{monitor:MonitorRect,geometry:Geometry,scale:f64,tiles:Vec<Tile>,unified:Option<Surface>}
unsafe fn present(s:&mut Surface,m:&MonitorRect,corner:HWND)->bool{
    let dst=POINT{x:m.left+s.x,y:m.top+s.y};let src=POINT{x:0,y:0};
    let size=SIZE{cx:s.w,cy:s.h};
    let blend=BLENDFUNCTION{BlendOp:AC_SRC_OVER as u8,BlendFlags:0,SourceConstantAlpha:255,AlphaFormat:AC_SRC_ALPHA as u8};
    if UpdateLayeredWindow(s.hwnd,ptr::null_mut(),&dst,&size,s.dc,&src,0,&blend,ULW_ALPHA)==0{return false}
    if !s.shown{
        ShowWindow(s.hwnd,SW_SHOWNOACTIVATE);
        SetWindowPos(s.hwnd,corner,0,0,0,0,SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_NOOWNERZORDER);
        s.shown=true;
    }
    true
}
fn copy_bgra_tile(dst:&mut [u8],width:usize,src:&[u8],x:usize,y:usize,w:usize,h:usize){
    for row in 0..h{
        let start=((y+row)*width+x)*4;
        dst[start..start+w*4].copy_from_slice(&src[row*w*4..(row+1)*w*4]);
    }
}
fn alpha_bitmap(width:usize,height:usize,alpha:&[u8])->Vec<u8>{
    // Standard uncompressed top-down 24-bit BMP, no image dependency.
    let stride=(width*3+3)&!3;
    let size=54+stride*height;
    let mut out=vec![0u8;size];
    out[0..2].copy_from_slice(b"BM");
    out[2..6].copy_from_slice(&(size as u32).to_le_bytes());
    out[10..14].copy_from_slice(&54u32.to_le_bytes());
    out[14..18].copy_from_slice(&40u32.to_le_bytes());
    out[18..22].copy_from_slice(&(width as i32).to_le_bytes());
    out[22..26].copy_from_slice(&(-(height as i32)).to_le_bytes());
    out[26..28].copy_from_slice(&1u16.to_le_bytes());
    out[28..30].copy_from_slice(&24u16.to_le_bytes());
    out[34..38].copy_from_slice(&((stride*height) as u32).to_le_bytes());
    for y in 0..height{for x in 0..width{
        let i=54+y*stride+x*3;out[i..i+3].fill(alpha[y*width+x]);
    }}
    out
}
impl Display{
    unsafe fn new(m:&MonitorRect,g:Geometry,scale:f64)->Self{
        let rects=tile_rects(g,m.width,m.height,scale);
        let mut tiles=Vec::new();
        for (x,y,w,h) in rects{
            if w<=0||h<=0||w as i64*h as i64>=1_500_000{continue}
            if let Some(surface)=Surface::new(m,x,y,w,h){
                let mut lookup=Vec::with_capacity(w as usize*h as usize);
                for row in 0..h{for col in 0..w{
                    lookup.push(g.sample((x as f64+col as f64+0.5)/scale,(y as f64+row as f64+0.5)/scale));
                }}
                let first_steady=lookup.iter().filter_map(|p|p.steady_index()).min().unwrap_or(usize::MAX);
                tiles.push(Tile{surface,lookup,first_steady,rendered:false});
            }
        }
        Self{monitor:m.clone(),geometry:g,scale,tiles,unified:None}
    }
    unsafe fn raster(&mut self,motion:&Motion,settings:Settings){
        let frame=motion.frame(self.geometry,settings);
        for tile in &mut self.tiles {
            let s=&mut tile.surface;
            tile.rendered=false;
            if !frame.tile_visible(tile.first_steady){continue}
            let pixels=std::slice::from_raw_parts_mut(s.bits,s.w as usize*s.h as usize*4);
            for (p,lookup) in pixels.chunks_exact_mut(4).zip(&tile.lookup){
                let rgba=frame.pixel(*lookup);tile.rendered|=rgba[3]>0;p.copy_from_slice(&rgba);
            }
        }
    }
    unsafe fn publish(&mut self,corner:HWND,unified:bool)->bool{
        if unified{
            // A full-monitor DIB is intentionally diagnostic-only. Reuse
            // the sparse cached tiles rather than allocating a full Pixel LUT.
            let w=self.monitor.width;let h=self.monitor.height;
            if w>0&&h>0&&w as i64*h as i64<=16_777_216{
                if self.unified.is_none(){self.unified=Surface::new(&self.monitor,0,0,w,h);}
                if let Some(s)=self.unified.as_mut(){
                    let dst=std::slice::from_raw_parts_mut(s.bits,w as usize*h as usize*4);
                    dst.fill(0);
                    for t in self.tiles.iter().filter(|t|t.rendered){
                        let b=&t.surface;
                        let src=std::slice::from_raw_parts(b.bits,b.w as usize*b.h as usize*4);
                        copy_bgra_tile(dst,w as usize,src,b.x as usize,b.y as usize,b.w as usize,b.h as usize);
                    }
                    let any=self.tiles.iter().any(|t|t.rendered);
                    if !any||present(s,&self.monitor,corner){
                        if !any{s.hide();}
                        for t in &mut self.tiles{t.surface.hide();}
                        return true
                    }
                }
            }
            eprintln!("Arco diagnostic: unified surface unavailable; using tiles");
        }
        if let Some(mut s)=self.unified.take(){s.hide();}
        for t in &mut self.tiles{
            if t.rendered{present(&mut t.surface,&self.monitor,corner);}else{t.surface.hide();}
        }
        !unified
    }
    unsafe fn export(&self,folder:&std::path::Path,index:usize)->std::io::Result<()>{
        let w=self.monitor.width as usize;let h=self.monitor.height as usize;
        if w==0||h==0||w.saturating_mul(h)>16_777_216{
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput,"Display too large for diagnostic export"))
        }
        let mut alpha=vec![0u8;w*h];
        // In unified mode inspect the exact full surface; otherwise assemble
        // the raw tile alpha buffers without reading any desktop pixels.
        if let Some(s)=self.unified.as_ref(){
            let pixels=std::slice::from_raw_parts(s.bits,w*h*4);
            for (a,b) in alpha.iter_mut().zip(pixels.chunks_exact(4)){*a=b[3];}
        }else{
            for t in self.tiles.iter().filter(|t|t.rendered){
                let b=&t.surface;
                let src=std::slice::from_raw_parts(b.bits,b.w as usize*b.h as usize*4);
                for y in 0..b.h as usize{
                    let start=(b.y as usize+y)*w+b.x as usize;
                    for x in 0..b.w as usize{alpha[start+x]=src[(y*b.w as usize+x)*4+3];}
                }
            }
        }
        std::fs::write(folder.join(format!("alpha-display-{index}.bmp")),alpha_bitmap(w,h,&alpha))?;
        let mut meta=format!("Display {index}: {w}x{h}, DPI scale {}\nActual mode: {}\nGeometry: {:?}\n",
            self.scale,if self.unified.is_some(){"unified"}else{"tiled"},self.geometry);
        for t in &self.tiles{
            let s=&t.surface;
            meta.push_str(&format!("Tile: x={} y={} width={} height={} active={}\n",s.x,s.y,s.w,s.h,t.rendered));
        }
        std::fs::write(folder.join(format!("display-{index}.txt")),meta)
    }
}
#[derive(Default)]
pub(super) struct Renderer{motion:Motion,displays:Vec<Display>,last:Option<Instant>,frozen:bool,unified:bool}
impl Renderer{
    pub(super) fn visible(&self)->bool{self.motion.visible()}
    pub(super) fn clear(&mut self){self.motion.restart();self.displays.clear();self.last=None;self.frozen=false;}
    pub(super) fn frozen(&self)->bool{self.frozen}
    pub(super) fn unified(&self)->bool{self.unified}
    pub(super) fn toggle_freeze(&mut self)->Result<(),String>{
        if !self.frozen&&!self.displays.iter().any(|d|d.tiles.iter().any(|t|t.rendered)){
            return Err("Play music and wait for the glow before freezing.".into())
        }
        self.frozen=!self.frozen;self.last=None;Ok(())
    }
    pub(super) unsafe fn toggle_unified(&mut self)->Result<(),String>{
        self.unified=!self.unified;
        let mut ok=true;
        OVERLAYS.with(|o|{
            let overlays=o.borrow();
            for d in &mut self.displays{
                if let Some((corner,_))=overlays.iter().find(|(_,m)|*m==d.monitor){
                    ok&=d.publish(*corner,self.unified);
                }
            }
            if !ok{
                self.unified=false;
                for d in &mut self.displays{
                    if let Some((corner,_))=overlays.iter().find(|(_,m)|*m==d.monitor){d.publish(*corner,false);}
                }
            }
        });
        if ok{Ok(())}else{Err("Unified surface allocation or upload failed; tiled mode restored.".into())}
    }
    pub(super) unsafe fn export_alpha(&self)->Result<std::path::PathBuf,String>{
        if !self.displays.iter().any(|d|d.tiles.iter().any(|t|t.rendered)){
            return Err("No glow is visible. Play music, freeze a visible frame, then export.".into())
        }
        let root=std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        let folder=root.join("Arco").join("RenderDiagnostics").join(format!("{stamp}-{}",if self.unified{"unified"}else{"tiled"}));
        std::fs::create_dir_all(&folder).map_err(|e|e.to_string())?;
        for (i,d) in self.displays.iter().enumerate(){d.export(&folder,i+1).map_err(|e|e.to_string())?;}
        std::fs::write(folder.join("capture.txt"),format!("Frozen: {}\nRequested unified: {}\nNo desktop content is captured.\n",self.frozen,self.unified)).map_err(|e|e.to_string())?;
        Ok(folder)
    }
    pub(super) unsafe fn raise(&self){for d in &self.displays{
        if let Some(s)=d.unified.as_ref(){if s.shown{raise_overlay(s.hwnd);}}
        for t in &d.tiles{if t.surface.shown{raise_overlay(t.surface.hwnd);}}
    }}
    pub(super) unsafe fn tick(&mut self,reading:Reading,intelligence:bool,settings:Settings,reduced:bool){
        if self.frozen{return} // Preserve the exact cached frame until resumed.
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
                self.displays[i].raster(&self.motion,settings);
                self.displays[i].publish(*corner,self.unified);
            }
        });
    }
}

#[cfg(test)]
mod diagnostics_tests{
    use super::*;
    #[test]fn diagnostic_bgra_blit_keeps_exact_pixels_and_bounds(){
        let mut dst=vec![0;4*3*4];
        let src=[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16];
        copy_bgra_tile(&mut dst,4,&src,1,1,2,2);
        assert_eq!(&dst[20..28],&src[0..8]);
        assert_eq!(&dst[36..44],&src[8..16]);
        assert!(dst[..20].iter().all(|&v|v==0));
        assert!(dst[28..36].iter().all(|&v|v==0));
        assert!(dst[44..].iter().all(|&v|v==0));
    }
    #[test]fn alpha_bmp_preserves_values_and_top_down_orientation(){
        let bmp=alpha_bitmap(3,2,&[0,128,255,1,2,3]);
        assert_eq!(&bmp[..2],b"BM");
        assert_eq!(i32::from_le_bytes(bmp[22..26].try_into().unwrap()),-2);
        assert_eq!(bmp.len(),78);
        assert_eq!(&bmp[54..66],&[0,0,0,128,128,128,255,255,255,0,0,0]);
        assert_eq!(&bmp[66..78],&[1,1,1,2,2,2,3,3,3,0,0,0]);
    }
}
