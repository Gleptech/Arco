// Shared original Secure Arrival optics, used by the manual preview and rare music impact.
pub(crate) const ARRIVAL_SECONDS:f32=1.8;
fn smooth_glow(value:f32)->f32{let t=value.clamp(0.0,1.0);t*t*(3.0-2.0*t)}
// Single cyclic spectrum, with the first and final colors matching at the seam.
pub(crate) fn arrival_color(turn: f32) -> [f32; 3] {
    // BGRA order for the layered DIB; restrained, luminous accents.
    const PALETTE: [[f32; 3]; 7] = [
        [113., 77., 255.], [68., 159., 255.], [101., 222., 249.],
        [174., 230., 91.], [255., 184., 72.], [255., 112., 121.],
        [113., 77., 255.],
    ];
    let p = turn.rem_euclid(1.0) * 6.0;
    let i = (p.floor() as usize).min(5);
    let t = smooth_glow(p - i as f32);
    std::array::from_fn(|c| PALETTE[i][c] + (PALETTE[i + 1][c] - PALETTE[i][c]) * t)
}
pub(crate) fn arrival_envelope(elapsed: f32) -> f32 {
    smooth_glow(elapsed / 0.28) *
        (1.0 - smooth_glow((elapsed - 0.72) / (ARRIVAL_SECONDS - 0.72)))
}

#[derive(Clone,Copy,Debug)]
pub(crate) struct Sample { turn:f32, profile:f32 }
impl Sample{
    pub(crate) fn new(x:f32,y:f32,w:f32,h:f32,radius:f32)->Option<Self>{
        if w<2.0||h<2.0{return None}
        let r=radius.max(0.0).min(w/2.0).min(h/2.0);
        let u=x.min(w-x);let v=y.min(h-y);
        if u.min(v)>=r+9.0{return None}
        let depth=if u<r&&v<r{r-(r-u).hypot(r-v)}else{u.min(v)};
        if !(0.0..9.0).contains(&depth){return None}
        let turn=(y/h-0.5).atan2(x/w-0.5)/std::f32::consts::TAU;
        let core=(-0.5*((depth-1.0)/0.9).powi(2)).exp();
        let halo=(-0.5*((depth-1.0)/3.0).powi(2)).exp()*(1.0-smooth_glow((depth-6.0)/3.0));
        Some(Self{turn,profile:0.76*core+0.23*halo})
    }
}
#[derive(Clone,Copy,Debug)]
pub(crate) struct Flash{rotation:f32, envelope:f32}
impl Flash{
    pub(crate) fn new(elapsed:f32,strength:f32)->Option<Self>{
        if !(0.0..ARRIVAL_SECONDS).contains(&elapsed)||strength<=0.0{return None}
        Some(Self{rotation:0.35*smooth_glow(elapsed/ARRIVAL_SECONDS),
            envelope:arrival_envelope(elapsed)*strength.clamp(0.0,1.0)})
    }
    fn color_alpha(self,sample:Sample)->([f32;3],f32){
        (arrival_color(sample.turn-self.rotation),self.envelope*sample.profile)
    }
    // Original preview blends behind the opaque corner mask.
    pub(crate) fn behind(self,sample:Sample,pixel:&mut [u8]){
        let (color,alpha)=self.color_alpha(sample);
        let contribution=alpha*(255.0-pixel[3] as f32);
        for c in 0..3{pixel[c]=(pixel[c] as f32+color[c]*contribution/255.0).round().clamp(0.0,255.0) as u8;}
        pixel[3]=(pixel[3] as f32+contribution).round().min(255.0) as u8;
    }
    // Harmonic's window sits below the corner mask. Composite the saturated
    // spectrum on its steady trace, not under it, using premultiplied BGRA.
    pub(crate) fn over(self,sample:Sample,pixel:&mut [u8]){
        let (color,alpha)=self.color_alpha(sample);
        let a=(alpha*255.0+pixel[3] as f32*(1.0-alpha)).round().clamp(0.0,255.0) as u8;
        for c in 0..3{pixel[c]=(color[c]*alpha+pixel[c] as f32*(1.0-alpha)).round().clamp(0.0,a as f32) as u8;}
        pixel[3]=a;
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn all_four_edges_lit_and_center_clear(){
        let flash=Flash::new(0.5,1.0).unwrap();
        let mut colors=Vec::new();
        for (x,y) in [(960.,1.),(1919.,540.),(960.,1079.),(1.,540.)]{
            let mut p=[0;4];
            flash.over(Sample::new(x,y,1920.,1080.,25.).unwrap(),&mut p);
            assert!(p[3]>180);assert!(p[..3].iter().all(|&c|c<=p[3]));colors.push(p);
        }
        assert_ne!(colors[0],colors[2]);
        assert!(Sample::new(960.,540.,1920.,1080.,25.).is_none());
        assert!(Sample::new(0.5,0.5,1920.,1080.,25.).is_none());
        assert!(Flash::new(ARRIVAL_SECONDS,1.0).is_none());
    }
    #[test]fn zero_time_and_zero_intensity_are_invisible(){
        let sample=Sample::new(50.,1.,100.,80.,25.).unwrap();
        let mut p=[8,20,32,64];let original=p;
        Flash::new(0.0,1.0).unwrap().over(sample,&mut p);
        assert_eq!(p,original);assert!(Flash::new(0.5,0.0).is_none());
    }
    #[test]fn full_spectrum_has_no_bottom_center_or_wrap_seam(){
        for (w,h) in [(1920.,1080.),(3440.,1440.),(1280.,1024.)]{
            for age in [0.12,0.5,0.9,1.4]{
                let flash=Flash::new(age,1.0).unwrap();
                for (x1,y1,x2,y2) in [(w/2.-0.5,h-1.,w/2.+0.5,h-1.),(1.,h/2.-0.5,1.,h/2.+0.5)]{
                    let mut left=[0;4];let mut right=[0;4];
                    flash.over(Sample::new(x1,y1,w,h,25.).unwrap(),&mut left);
                    flash.over(Sample::new(x2,y2,w,h,25.).unwrap(),&mut right);
                    assert!(left.iter().zip(right).all(|(l,r)|l.abs_diff(r)<=2));
                }
            }
        }
    }

}
