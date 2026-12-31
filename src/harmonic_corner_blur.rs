//! Small, padded, separable corner blur for the Windows Harmonics lab.
//! This is a raster-space gap fill, not a change to the contour or animation.
//! Three running-sum box passes approximate a Gaussian without a large kernel.
use super::{Frame, Geometry, Pixel};

type Ink = [f32; 4]; // premultiplied BGRA in 0..255
type Rect = (i32,i32,i32,i32);

fn smooth(t:f64)->f64{let t=t.clamp(0.0,1.0);t*t*(3.0-2.0*t)}

// Zero outside the padded grid. Fixed normalization prevents the border
// from amplifying the glow. Each line costs O(n), independent of radius.
fn box_axis(src:&[Ink],dst:&mut [Ink],n:usize,r:usize,horizontal:bool){
    let inv=1.0/(2*r+1) as f32;
    for line in 0..n{
        let idx=|p:usize|if horizontal{line*n+p}else{p*n+line};
        let mut sum=[0.0;4];
        for p in 0..=r.min(n-1){
            for c in 0..4{sum[c]+=src[idx(p)][c];}
        }
        for p in 0..n{
            let out=&mut dst[idx(p)];
            for c in 0..4{out[c]=(sum[c]*inv).max(0.0);}
            if p>=r{let v=src[idx(p-r)];for c in 0..4{sum[c]-=v[c];}}
            if p+r+1<n{let v=src[idx(p+r+1)];for c in 0..4{sum[c]+=v[c];}}
        }
    }
}
fn blur(data:&mut [Ink],scratch:&mut [Ink],n:usize,r:usize){
    for _ in 0..3{
        box_axis(data,scratch,n,r,true);
        box_axis(scratch,data,n,r,false);
    }
}

struct Patch{
    lookup:Vec<Pixel>,data:Vec<Ink>,scratch:Vec<Ink>,active:bool,
}
impl Patch{
    fn new(g:Geometry,scale:f64,n:usize,step:f64,pad:usize,bottom:bool)->Self{
        let mut lookup=Vec::with_capacity(n*n);
        for y in 0..n{
            for x in 0..n{
                let lx=(x as f64-pad as f64+0.5)*step/scale;
                let ly=(y as f64-pad as f64+0.5)*step/scale;
                lookup.push(if lx>=0.0&&ly>=0.0&&lx<g.width&&ly<g.height{
                    g.sample(lx,if bottom{g.height-ly}else{ly})
                }else{Pixel::default()});
            }
        }
        Self{lookup,data:vec![[0.0;4];n*n],scratch:vec![[0.0;4];n*n],active:false}
    }
    fn render(&mut self,frame:&Frame,n:usize,r:usize){
        self.active=false;
        for (out,p) in self.data.iter_mut().zip(&self.lookup){
            let color=frame.pixel(*p);
            self.active|=color[3]!=0;
            *out=color.map(|v|v as f32);
        }
        if self.active{blur(&mut self.data,&mut self.scratch,n,r);}
    }
}

#[derive(Clone,Copy,Default)]
struct Sample{index:usize,fx:f32,fy:f32,weight:f32}
impl Sample{
    fn sample(self,data:&[Ink],n:usize)->Ink{
        let a=data[self.index];let b=data[self.index+1];
        let c=data[self.index+n];let d=data[self.index+n+1];
        std::array::from_fn(|j|{
            let left=a[j]+(c[j]-a[j])*self.fy;
            let right=b[j]+(d[j]-b[j])*self.fy;
            left+(right-left)*self.fx
        })
    }
}

// Keep the exact original bright core. Only restore light where the
// blurred neighborhood is brighter than the current pixel. Blend under
// the core using premultiplied color; never exceed the alpha channel.
fn fill_gap(pixel:&mut [u8],halo:Ink,weight:f32)->bool{
    let ha=halo[3];
    if ha<=0.001||weight<=0.0{return false}
    let base=pixel[3] as f32;
    let target=(ha*1.65).min(255.0);
    let extra=(target-base).max(0.0)*weight;
    let alpha=(base+extra).round().clamp(0.0,255.0) as u8;
    if alpha<=pixel[3]{return false}
    let extra=alpha as f32-base;
    for c in 0..3{
        pixel[c]=(pixel[c] as f32+extra*(halo[c]/ha).clamp(0.0,1.0))
            .round().clamp(0.0,alpha as f32) as u8;
    }
    pixel[3]=alpha;true
}
fn overlap(a:Rect,b:Rect)->Option<(i32,i32,i32,i32)>{
    let x0=a.0.max(b.0);let y0=a.1.max(b.1);
    let x1=(a.0+a.2).min(b.0+b.2);let y1=(a.1+a.3).min(b.1+b.3);
    (x0<x1&&y0<y1).then_some((x0,y0,x1,y1))
}

// The existing contour is exactly mirrored horizontally. Two shared
// low-resolution source buffers therefore cover all four corners. They
// are rebuilt only when the display geometry changes, and reused at 60 Hz.
pub struct CornerBlur{
    width:i32,height:i32,extent:i32,n:usize,r:usize,
    samples:Vec<Sample>,patches:[Patch;2],
}
impl CornerBlur{
    pub fn new(g:Geometry,width:i32,height:i32,scale:f64)->Self{
        let coverage=(g.inset+g.bloom+g.feather()).max(g.radius);
        // Fade out while still inside the original four backing rectangles.
        // The convolution itself has a halo beyond this output footprint.
        let extent=(((g.radius+18.0).min(coverage-1.0).max(0.0)*scale).floor() as i32)
            .clamp(0,width.min(height).max(0)/2);
        // Normally one grid point per ~2.5 logical pixels. Also cap the
        // interior grid resolution on unusually large / high-DPI corners.
        let step=(2.5*scale).round().max(2.0).max((extent as f64/36.0).ceil());
        let sigma=(g.radius*0.43).clamp(6.0,16.0)*scale/step;
        // Three radius-r boxes have combined variance r*(r+1).
        let r=((sigma*sigma+0.25).sqrt()-0.5).round().clamp(1.0,8.0) as usize;
        let pad=3*r+2;
        let n=(extent as f64/step).ceil() as usize+2*pad+2;
        let mut samples=Vec::with_capacity(extent as usize*extent as usize);
        let edge=extent as f64/scale;
        let start=(g.radius*0.8).min(edge*0.72);
        for y in 0..extent{
            for x in 0..extent{
                let lx=(x as f64+0.5)/scale;let ly=(y as f64+0.5)/scale;
                // No new light outside the rounded display mask. The
                // additional field fades both at the rim and along the join.
                let rim=if lx<g.radius&&ly<g.radius{
                    g.radius-(g.radius-lx).hypot(g.radius-ly)
                }else{lx.min(ly)};
                let safe=smooth((rim-g.inset*0.35)/(2.0+g.bloom*0.55));
                let fade=1.0-smooth((lx.max(ly)-start)/(edge-start).max(0.01));
                let sx=(x as f64+0.5)/step+pad as f64-0.5;
                let sy=(y as f64+0.5)/step+pad as f64-0.5;
                let ix=sx.floor() as usize;let iy=sy.floor() as usize;
                samples.push(Sample{index:iy*n+ix,fx:(sx-ix as f64) as f32,
                    fy:(sy-iy as f64) as f32,weight:(safe*fade) as f32});
            }
        }
        Self{width,height,extent,n,r,samples,patches:[
            Patch::new(g,scale,n,step,pad,false),Patch::new(g,scale,n,step,pad,true)]}
    }
    pub fn render(&mut self,frame:&Frame){
        if self.extent==0{return}
        for p in &mut self.patches{p.render(frame,self.n,self.r);}
    }
    fn rect(&self,right:bool,bottom:bool)->Rect{
        (if right{self.width-self.extent}else{0},if bottom{self.height-self.extent}else{0},self.extent,self.extent)
    }
    pub fn affects(&self,tile:Rect)->bool{
        if self.extent==0{return false}
        for bottom in [false,true]{
            if !self.patches[bottom as usize].active{continue}
            for right in [false,true]{
                if overlap(self.rect(right,bottom),tile).is_some(){return true}
            }
        }
        false
    }
    pub fn apply_to_tile(&self,pixels:&mut [u8],tile:Rect)->bool{
        if self.extent==0{return false}
        debug_assert_eq!(pixels.len(),tile.2 as usize*tile.3 as usize*4);
        let mut added=false;
        for bottom in [false,true]{
            let patch=&self.patches[bottom as usize];
            if !patch.active{continue}
            for right in [false,true]{
                let Some((x0,y0,x1,y1))=overlap(self.rect(right,bottom),tile)else{continue};
                for gy in y0..y1{
                    let ly=if bottom{self.height-1-gy}else{gy};
                    for gx in x0..x1{
                        let lx=if right{self.width-1-gx}else{gx};
                        let sample=self.samples[(ly*self.extent+lx) as usize];
                        if sample.weight<=0.001{continue}
                        let i=(((gy-tile.1)*tile.2+(gx-tile.0))*4) as usize;
                        added|=fill_gap(&mut pixels[i..i+4],sample.sample(&patch.data,self.n),sample.weight);
                    }
                }
            }
        }
        added
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use super::super::{Motion,Reading,Settings,tile_rects};
    use std::time::Instant;

    fn lit_motion(settings:Settings)->Motion{
        let mut m=Motion::default();
        let mut r=Reading{rms:0.12,bass:0.9,mid:0.45,treble:0.42,adaptive_bass:0.9,
            bass_hit_impact:0.95,bass_hit_confidence:0.95,..Reading::default()};
        for i in 0..170{
            r.timestamp=Some(Instant::now());
            if i==140{r.bass_hit_serial=1;}
            m.advance(r,1.0/60.0,true,settings,false);
        }
        m
    }
    #[test] fn local_convolution_is_symmetric_and_spreads_light_into_empty_pixels(){
        let n=41;let mid=n/2;let mut data=vec![[0.0;4];n*n];
        data[mid*n+mid]=[80.0,100.0,120.0,160.0];
        let mut scratch=vec![[0.0;4];n*n];
        blur(&mut data,&mut scratch,n,4);
        let a=data[mid*n+mid+3];let b=data[(mid+3)*n+mid];
        assert!(a[3]>0.0&&(a[3]-b[3]).abs()<0.001);
        assert!((a[3]-data[mid*n+mid-3][3]).abs()<0.001);
        assert_eq!(data[0],[0.0;4]); 
        assert!((data.iter().map(|v|v[3]).sum::<f32>()-160.0).abs()<0.01);
        assert!(data.iter().all(|v|v[..3].iter().all(|&c|c<=v[3]+0.001)));
    }
    #[test] fn gap_fill_never_dims_core_or_changes_pixels_outside_weight(){
        let bright=[90,100,125,150];let mut p=bright;
        assert!(!fill_gap(&mut p,[15.0,20.0,25.0,30.0],1.0));assert_eq!(p,bright);
        let mut empty=[0;4];
        assert!(fill_gap(&mut empty,[24.0,30.0,36.0,40.0],0.9));
        assert!(empty[3]>40&&empty[..3].iter().all(|&c|c<=empty[3]));
        let before=empty;assert!(!fill_gap(&mut empty,[90.0;4],0.0));assert_eq!(empty,before);
    }
    #[test] fn mirrored_corner_fill_is_identical_across_backing_tile_boundaries(){
        let settings=Settings{intensity:65,..Settings::default()};
        let g=Geometry::new(640.0,360.0,32.0,settings);
        let motion=lit_motion(settings);let frame=motion.frame(g,settings);
        let mut b=CornerBlur::new(g,640,360,1.0);b.render(&frame);
        let mut original=vec![0;640*360*4];
        for y in 0..360{for x in 0..640{
            let i=(y*640+x)*4;
            original[i..i+4].copy_from_slice(&frame.pixel(g.sample(x as f64+0.5,y as f64+0.5)));
        }}
        let mut whole=original.clone();
        assert!(b.apply_to_tile(&mut whole,(0,0,640,360)));
        // Exact result regardless of how disjoint Win32 surfaces split it.
        let mut tiled=original.clone();
        for (x,y,w,h) in tile_rects(g,640,360,1.0){
            let mut tile=vec![0;w as usize*h as usize*4];
            for row in 0..h as usize{
                let start=((y as usize+row)*640+x as usize)*4;
                tile[row*w as usize*4..(row+1)*w as usize*4].copy_from_slice(&original[start..start+w as usize*4]);
            }
            b.apply_to_tile(&mut tile,(x,y,w,h));
            for row in 0..h as usize{
                let start=((y as usize+row)*640+x as usize)*4;
                tiled[start..start+w as usize*4].copy_from_slice(&tile[row*w as usize*4..(row+1)*w as usize*4]);
            }
        }
        assert_eq!(whole,tiled);
        let mut lifted=0;
        for y in 0..360{for x in 0..640{
            let i=(y*640+x)*4;let mi=(y*640+639-x)*4;
            assert_eq!(whole[i..i+4],whole[mi..mi+4]);
            assert!(whole[i+3]>=original[i+3]);
            assert!(whole[i..i+3].iter().all(|&v|v<=whole[i+3]));
            if whole[i+3]>original[i+3]{
                lifted+=1;assert!(x.min(639-x)<b.extent as usize&&y.min(359-y)<b.extent as usize);
            }
        }}
        assert!(lifted>0);
        // Silence neither leaves a stale blur nor forces an unused tile on.
        let silent=Motion::default().frame(g,settings);
        b.render(&silent);
        assert!(!b.affects((0,0,640,360)));
    }
    #[test] fn corner_work_is_bounded_at_common_dpi_scales(){
        for scale in [1.0,1.25,1.5,2.0]{
            let settings=Settings::default();
            let g=Geometry::new(1920.0/scale,1080.0/scale,32.0/scale,settings);
            let b=CornerBlur::new(g,1920,1080,scale);
            assert!(b.n<=90);
            assert!(b.extent<=100);
            assert!(b.patches.iter().map(|p|p.lookup.len()).sum::<usize>()<17_000);
        }
    }
    #[test]
    #[ignore = "informational release-mode timing, not a CI hardware threshold"]
    fn corner_blur_cost_report(){
        let settings=Settings{intensity:65,..Settings::default()};
        let g=Geometry::new(1920.0,1080.0,32.0,settings);
        let m=lit_motion(settings);let frame=m.frame(g,settings);
        let mut b=CornerBlur::new(g,1920,1080,1.0);
        let rects=tile_rects(g,1920,1080,1.0);
        let mut tiles:Vec<Vec<u8>>=rects.iter().map(|r|vec![0;r.2 as usize*r.3 as usize*4]).collect();
        // Reset base surfaces outside the measured interval, as the native
        // renderer already supplies a fresh raster on each real frame.
        let mut elapsed=std::time::Duration::ZERO;
        for _ in 0..100{
            for tile in &mut tiles{tile.fill(0);}
            let start=Instant::now();
            b.render(&frame);
            for (tile,rect) in tiles.iter_mut().zip(rects.iter()){
                std::hint::black_box(b.apply_to_tile(tile,*rect));
            }
            elapsed+=start.elapsed();
        }
        println!("Corner-only 1080p raster pass: {:.3} ms/frame ({} grid samples, extent {} px)",
            elapsed.as_secs_f64()*10.0,b.n*b.n*2,b.extent);
    }
}
