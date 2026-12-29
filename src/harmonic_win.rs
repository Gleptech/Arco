// Native Windows backing-pixel adapter for the Mac Harmonic contour.
use super::*;
use crate::harmonic::{Geometry, Motion, Pixel, Reading, Settings, Frame, tile_rects};

// Diagnostics-only helpers: retain the existing narrow raster tiles, then
// either present them normally or copy their exact BGRA pixels into one DIB.
// Half-resolution-style sampling on a single global DIP-aligned grid.
// Each strip has enough neighboring input for the same Gaussian convolution
// at a join as if the whole monitor had been rendered into one image.
const HALO_STEP:i32=3;
type LinearPixel=[f32;4];
fn gaussian_weights(sigma:f64)->Vec<f32>{
    let r=(3.0*sigma).ceil().max(1.0) as i32;
    let mut k:Vec<f32>=(-r..=r).map(|x|(-0.5*(x as f64/sigma).powi(2)).exp() as f32).collect();
    let sum=k.iter().sum::<f32>();for v in &mut k{*v/=sum;}k
}
fn gaussian_passes(input:&[LinearPixel],temp:&mut [LinearPixel],out:&mut [LinearPixel],w:usize,h:usize,k:&[f32]){
    let r=k.len()/2;
    // Clear previous frames; transparent rows do not need convolution.
    temp.fill([0.;4]);out.fill([0.;4]);
    let mut spans=vec![(0usize,0usize);h];
    for (y,row) in input.chunks_exact(w).enumerate(){
        let Some(first)=row.iter().position(|p|p[3]>0.) else{continue};
        let last=row.iter().rposition(|p|p[3]>0.).unwrap();
        let lo=first.saturating_sub(r).max(r);
        let hi=(last+r+1).min(w-r);
        if lo>=hi{continue}
        spans[y]=(lo,hi);
        for x in lo..hi{
            let mut v=[0.;4];
            for (j,&a) in k.iter().enumerate(){
                let p=row[x-r+j];
                for c in 0..4{v[c]+=p[c]*a;}
            }
            temp[y*w+x]=v;
        }
    }
    for y in r..h-r{
        let (mut lo,mut hi)=(w-r,r);
        for &(a,b) in &spans[y-r..=y+r]{
            if a<b{lo=lo.min(a);hi=hi.max(b);}
        }
        for x in lo..hi{
            let mut v=[0.;4];
            for (j,&a) in k.iter().enumerate(){
                let p=temp[(y-r+j)*w+x];
                for c in 0..4{v[c]+=p[c]*a;}
            }
            out[y*w+x]=v;
        }
    }
}
fn mix_halo(core:[u8;4],blur:LinearPixel,sharp:f32)->[u8;4]{
    if sharp>=1.0{return core}
    if sharp==0.0&&blur[3]<0.5{return [0;4]}
    let mut out=[0;4];
    for c in 0..4{
        out[c]=(core[c] as f32*sharp+blur[c]*(1.0-sharp)).round().clamp(0.0,255.0) as u8;
    }
    for c in 0..3{out[c]=out[c].min(out[3]);}out
}
struct HaloGrid{x0:i32,y0:i32,w:usize,h:usize,lookup:Vec<Pixel>,input:Vec<LinearPixel>,temp:Vec<LinearPixel>,out:Vec<LinearPixel>}
impl HaloGrid{
    fn new(g:Geometry,scale:f64,rect:(i32,i32,i32,i32),radius:i32,screen_w:i32,screen_h:i32)->Self{
        let (x,y,w,h)=rect;
        let x0=x.div_euclid(HALO_STEP)-radius-1;let y0=y.div_euclid(HALO_STEP)-radius-1;
        let x1=(x+w-1).div_euclid(HALO_STEP)+radius+2;
        let y1=(y+h-1).div_euclid(HALO_STEP)+radius+2;
        let w=(x1-x0+1) as usize;let h=(y1-y0+1) as usize;
        let mut lookup=Vec::with_capacity(w*h);
        for gy in y0..=y1{for gx in x0..=x1{
            let px=gx*HALO_STEP;let py=gy*HALO_STEP;
            lookup.push(if px>=0&&px<screen_w&&py>=0&&py<screen_h{
                g.sample((px as f64+0.5)/scale,(py as f64+0.5)/scale)
            }else{Pixel::default()});
        }}
        Self{x0,y0,w,h,lookup,input:vec![[0.;4];w*h],temp:vec![[0.;4];w*h],out:vec![[0.;4];w*h]}
    }
    fn raster(&mut self,frame:&Frame,k:&[f32]){
        for (p,&s) in self.input.iter_mut().zip(&self.lookup){*p=frame.pixel(s).map(|v|v as f32);}
        gaussian_passes(&self.input,&mut self.temp,&mut self.out,self.w,self.h,k);
    }
    fn at(&self,x:i32,y:i32)->LinearPixel{
        let gx=(x.div_euclid(HALO_STEP)-self.x0) as usize;
        let gy=(y.div_euclid(HALO_STEP)-self.y0) as usize;
        let fx=x.rem_euclid(HALO_STEP) as f32/HALO_STEP as f32;
        let fy=y.rem_euclid(HALO_STEP) as f32/HALO_STEP as f32;
        let i=gy*self.w+gx;
        if self.out[i][3]==0.0&&self.out[i+1][3]==0.0&&self.out[i+self.w][3]==0.0&&self.out[i+self.w+1][3]==0.0{return [0.;4]}
        std::array::from_fn(|c|{
            let a=self.out[i][c]*(1.0-fx)+self.out[i+1][c]*fx;
            let b=self.out[i+self.w][c]*(1.0-fx)+self.out[i+self.w+1][c]*fx;
            a*(1.0-fy)+b*fy
        })
    }
}
fn padded_tile_rects(g:Geometry,w:i32,h:i32,scale:f64,pad:i32)->[(i32,i32,i32,i32);4]{
    let original=tile_rects(g,w,h,scale);
    let depth=(original[0].3+pad).min(h/2);let wide=(original[1].2+pad).min(w/2);
    let center=(w-2*wide).max(0);
    [(wide,if g.top{0}else{h-depth},center,depth),(0,0,wide,h),
        (w-wide,0,wide,h),(wide,if g.top{h-depth}else{0},center,depth)]
}
struct CoreSample{offset:usize,pixel:Pixel,weight:f32}
struct Tile{surface:Surface,core:Vec<CoreSample>,arrival:Vec<(usize,crate::arrival::Sample)>,first_steady:usize,rendered:bool,halo:HaloGrid}
struct Display{monitor:MonitorRect,geometry:Geometry,scale:f64,arrival_radius:f32,tiles:Vec<Tile>,unified:Option<Surface>,kernel:Vec<f32>}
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
    unsafe fn new(m:&MonitorRect,g:Geometry,scale:f64,arrival_radius:f32)->Self{
        // 3.5–6.5 DIP sigma; transparency beyond the old feather is
        // included in the backing surfaces, never abruptly clipped.
        let kernel=gaussian_weights((3.5+3.0*g.softness)*scale/HALO_STEP as f64);
        let kr=(kernel.len()/2) as i32;
        let rects=padded_tile_rects(g,m.width,m.height,scale,(kr+2)*HALO_STEP);
        let mut tiles=Vec::new();
        for (x,y,w,h) in rects{
            if w<=0||h<=0||w as i64*h as i64>=1_500_000{continue}
            if let Some(surface)=Surface::new(m,x,y,w,h){
                // Full-resolution samples only affect the luminous core.
                // A zero sharp weight means the exact old result was halo-only.
                let mut core=Vec::new();let mut arrival=Vec::new();
                let mut first_steady=usize::MAX;
                for row in 0..h{for col in 0..w{
                    let pixel=g.sample((x as f64+col as f64+0.5)/scale,(y as f64+row as f64+0.5)/scale);
                    if let Some(i)=pixel.steady_index(){first_steady=first_steady.min(i);}
                    let weight=pixel.sharp_weight();
                    if weight>0.0{core.push(CoreSample{offset:(row*w+col) as usize,pixel,weight});}
                    if let Some(sample)=crate::arrival::Sample::new((x+col) as f32+0.5,(y+row) as f32+0.5,m.width as f32,m.height as f32,arrival_radius){arrival.push(((row*w+col) as usize*4,sample));}
                }}
                core.shrink_to_fit();
                let halo=HaloGrid::new(g,scale,(x,y,w,h),kr,m.width,m.height);
                first_steady=first_steady.min(halo.lookup.iter().filter_map(|p|p.steady_index()).min().unwrap_or(usize::MAX));
                arrival.shrink_to_fit();tiles.push(Tile{surface,core,arrival,first_steady,rendered:false,halo});
            }
        }
        Self{monitor:m.clone(),geometry:g,scale,arrival_radius,tiles,unified:None,kernel}
    }
    unsafe fn raster(&mut self,motion:&Motion,settings:Settings){
        let frame=motion.frame(self.geometry,settings);
        for tile in &mut self.tiles {
            let s=&mut tile.surface;
            tile.rendered=false;
            if !frame.tile_visible(tile.first_steady){continue}
            let pixels=std::slice::from_raw_parts_mut(s.bits,s.w as usize*s.h as usize*4);
            tile.halo.raster(&frame,&self.kernel);
            let mut core=tile.core.iter().peekable();
            for (row,line) in pixels.chunks_exact_mut(s.w as usize*4).enumerate(){
                for (col,p) in line.chunks_exact_mut(4).enumerate(){
                    let i=row*s.w as usize+col;
                    let (rgba,sharp)=if core.peek().is_some_and(|c|c.offset==i){
                        let c=core.next().unwrap();(frame.pixel(c.pixel),c.weight)
                    }else{([0;4],0.0)};
                    let result=if sharp>=1.0{rgba}else{
                        mix_halo(rgba,tile.halo.at(s.x+col as i32,s.y+row as i32),sharp)
                    };
                    tile.rendered|=result[3]>0;p.copy_from_slice(&result);
                }
            }
            if let Some(flash)=frame.arrival(){
                for &(offset,sample) in &tile.arrival{
                    let p=&mut pixels[offset..offset+4];
                    flash.over(sample,p);tile.rendered|=p[3]>0;
                }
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
    pub(super) unsafe fn tick(&mut self,reading:Reading,intelligence:bool,settings:Settings,reduced:bool,interactive:bool){
        if self.frozen{return} // Preserve the exact cached frame until resumed.
        let now=Instant::now();
        let dt=self.last.map(|t|now.duration_since(t).as_secs_f64()).unwrap_or(1.0/60.0);
        // Match the source Mac 60 Hz motion cadence even on a high-refresh PC.
        // Yield UI time during window movement and geometry-slider drags.
        if dt<1.0/(if interactive{32.0}else{65.0}){return}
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
                    if self.displays[i].geometry!=g||self.displays[i].scale!=scale||self.displays[i].arrival_radius!=radius{
                        self.displays[i]=Display::new(m,g,scale,radius);
                    }i
                }else{
                    self.displays.push(Display::new(m,g,scale,radius));self.displays.len()-1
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
    #[test]fn sparse_gaussian_matches_dense_reference(){
        fn dense(input:&[LinearPixel],temp:&mut [LinearPixel],out:&mut [LinearPixel],w:usize,h:usize,k:&[f32]){
    let r=k.len()/2;
    // Only valid, padded output cells are used by the reconstruction.
    for y in 0..h{for x in r..w-r{
        let mut v=[0.;4];
        for (j,&a) in k.iter().enumerate(){
            let p=input[y*w+x-r+j];
            for c in 0..4{v[c]+=p[c]*a;}
        }
        temp[y*w+x]=v;
    }}
    for y in r..h-r{for x in r..w-r{
        let mut v=[0.;4];
        for (j,&a) in k.iter().enumerate(){
            let p=temp[(y-r+j)*w+x];
            for c in 0..4{v[c]+=p[c]*a;}
        }
        out[y*w+x]=v;
    }}
}
        let (w,h)=(73,51);let mut input=vec![[0.;4];w*h];
        for y in 11..33{for x in 9..25{
            if (x+y)%5==0{let a=((x*y)%231+1) as f32;input[y*w+x]=[a*0.2,a*0.6,a*0.9,a];}
        }}
        let k=gaussian_weights(2.1);
        let mut a=vec![[0.;4];w*h];let mut b=a.clone();
        let mut temp=vec![[99.;4];w*h];let mut out=temp.clone();
        dense(&input,&mut a,&mut b,w,h,&k);
        gaussian_passes(&input,&mut temp,&mut out,w,h,&k);
        assert_eq!(out,b);
        input.fill([0.;4]);
        gaussian_passes(&input,&mut temp,&mut out,w,h,&k);
        assert!(out.iter().all(|p|*p==[0.;4]));
    }
    #[test]fn continuous_blur_kernel_preserves_energy_and_core(){
        let k=gaussian_weights(2.0);
        assert!((k.iter().sum::<f32>()-1.0).abs()<1e-6);
        assert_eq!(k,k.iter().rev().copied().collect::<Vec<_>>());
        let w=41;let h=41;let mut src=vec![[0.;4];w*h];
        src[20*w+20]=[40.,60.,80.,100.];
        let mut tmp=vec![[0.;4];w*h];let mut out=tmp.clone();
        gaussian_passes(&src,&mut tmp,&mut out,w,h,&k);
        assert!((out.iter().map(|p|p[3]).sum::<f32>()-100.0).abs()<0.001);
        assert!((out[20*w+18][3]-out[18*w+20][3]).abs()<1e-6);
        assert_eq!(mix_halo([4,8,12,20],[90.,80.,70.,100.],1.),[4,8,12,20]);
        assert_eq!(mix_halo([0;4],[5.,6.,7.,8.],0.),[5,6,7,8]);
    }
    #[test]fn continuous_blur_padded_tiles_share_identical_global_samples(){
        let g=Geometry::new(1920.,1080.,28.,Settings::default());
        let k=gaussian_weights(2.0);let r=(k.len()/2) as i32;
        let mut a=HaloGrid::new(g,1.,(0,0,101,100),r,1920,1080);
        let mut b=HaloGrid::new(g,1.,(101,0,100,100),r,1920,1080);
        // Populate both padding areas from the exact same nonuniform field.
        for t in [&mut a,&mut b]{
            for y in 0..t.h{for x in 0..t.w{
                let gx=t.x0+x as i32;let gy=t.y0+y as i32;
                let v=((gx*gx+gy*gy).rem_euclid(81)) as f32;
                t.input[y*t.w+x]=[v,v,v,v];
            }}
            gaussian_passes(&t.input,&mut t.temp,&mut t.out,t.w,t.h,&k);
        }
        for y in 5..95{
            assert_eq!(a.at(100,y),b.at(100,y));
            assert_eq!(a.at(101,y),b.at(101,y));
        }
    }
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
