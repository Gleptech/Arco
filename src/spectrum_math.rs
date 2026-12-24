// Pure geometry and timing for Spectrum Flow (physical pixels).
pub const ENTER: f32 = 0.600;
pub const EXIT: f32 = 0.450;
pub const COLLAPSE: f32 = 0.120;
pub const LOOP: f32 = 4.0;
pub const ATTACK: f32 = 0.050;
pub const DECAY: f32 = 0.220;

#[derive(Clone, Copy, Default)]
pub struct Transition {
    pub target: bool,
    from: f32,
    from_width: f32,
    elapsed: f32,
    pub progress: f32,
    pub width: f32,
}
fn cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0*t*t*t } else { 1.0-(-2.0*t+2.0).powi(3)/2.0 }
}
impl Transition {
    pub fn step(&mut self, target: bool, dt: f32) {
        if target != self.target {
            self.target = target;
            self.from = self.progress;
            self.from_width = self.width;
            self.elapsed = 0.0;
            return;
        }
        self.elapsed += dt.max(0.0);
        let duration = if target { ENTER } else { EXIT };
        let to = if target { 1.0 } else { 0.0 };
        self.progress = self.from + (to-self.from)*cubic(self.elapsed/duration);
        self.width = if target {
            self.from_width + (1.0-self.from_width)*cubic(self.elapsed/0.120)
        } else {
            self.from_width * (1.0-((self.elapsed-(EXIT-COLLAPSE))/COLLAPSE).clamp(0.0,1.0).powi(3))
        };
        if self.elapsed >= duration { self.progress = to; self.width = to; }
    }
}
pub fn envelope(old: f32, sample: f32, dt: f32) -> f32 {
    let sample = sample.clamp(0.0,1.0);
    let tau = if sample > old { ATTACK } else { DECAY };
    old + (sample-old)*(1.0-(-dt.max(0.0)/tau).exp())
}

// Centerline of the top edge, inset by half the stroke so no part extends
// outside the display. Path distance is measured from the top center.
pub fn raster(pixels: &mut [u8], w: usize, h: usize, radius: f32, thickness: f32,
              progress: f32, phase: f32, intensity: f32, pulse: f32) {
    pixels.fill(0);
    if w == 0 || h == 0 || thickness <= 0.001 || progress <= 0.00001 { return; }
    let half = (thickness/2.0).min(w as f32/2.0);
    let mid = w as f32/2.0;
    let outer = radius.clamp(0.0, mid);
    let r = (outer-half).max(0.0);
    let straight = (mid-outer.max(half)).max(0.0);
    let length = straight + r*std::f32::consts::FRAC_PI_2;
    let reach = length*progress.clamp(0.0,1.0);
    let phase = phase.rem_euclid(1.0);
    let gain = 1.0 - intensity.clamp(0.0,1.0)*0.55*(1.0-pulse.clamp(0.0,1.0));
    for y in 0..h {
        let yy = y as f32+0.5;
        // Below the horizontal stroke only the corners can contain colour.
        let corner = (outer+half+1.0).ceil() as usize;
        let ranges = if yy <= thickness+1.0 {
            [(0,w),(0,0)]
        } else { [(0,corner.min(w/2)),(w-corner.min(w/2),w)] };
        for (lo,hi) in ranges {
            for x in lo..hi {
                let xx = x as f32+0.5;
                let u = (xx-mid).abs();
                let along = if u <= straight || r == 0.0 { u.min(straight) }
                    else { straight+r*((u-straight).atan2(outer-yy)).clamp(0.0,std::f32::consts::FRAC_PI_2) };
                let s = along.min(reach);
                let (cx,cy) = if s <= straight || r == 0.0 { (s,half) }
                    else { let angle=(s-straight)/r; (straight+r*angle.sin(),outer-r*angle.cos()) };
                let dist=(u-cx).hypot(yy-cy);
                let alpha = (half+0.5-dist).clamp(0.0,1.0) * gain * (progress*20.0).min(1.0);
                if alpha <= 0.0 { continue; }
                // One complete spectrum per monitor; phase travels left to right.
                let hue = ((if xx<mid {-s} else {s})/(2.0*length.max(1.0))+0.5-phase).rem_euclid(1.0);
                let color = rainbow(hue);
                let i=(y*w+x)*4;
                for c in 0..3 { pixels[i+c]=(color[c]*alpha).round() as u8; }
                pixels[i+3]=(255.0*alpha).round() as u8;
            }
        }
    }
}
pub fn rainbow(hue: f32) -> [f32;3] {
    const STOPS: [[f32;3];7] = [
        [95.,55.,255.], [10.,159.,255.], [90.,227.,255.],
        [160.,209.,48.], [230.,173.,50.], [242.,90.,191.], [95.,55.,255.]
    ];
    let p=hue.rem_euclid(1.0)*6.0;
    let i=(p.floor() as usize).min(5);
    let f=p-i as f32;
    std::array::from_fn(|c| STOPS[i][c]+(STOPS[i+1][c]-STOPS[i][c])*f)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn transitions_and_reversal() {
        let mut s=Transition::default();
        s.step(true,0.0); s.step(true,0.3);
        assert!((s.progress-0.5).abs()<1e-5);
        let before=s.progress; let width=s.width;
        s.step(false,0.01); assert_eq!(s.progress,before); assert_eq!(s.width,width);
        s.step(false,EXIT); assert_eq!(s.progress,0.0); assert_eq!(s.width,0.0);
        s.step(true,0.0); s.step(true,ENTER); assert_eq!(s.progress,1.0);
    }
    #[test] fn collapse_and_envelope() {
        let mut s=Transition::default();
        s.step(true,0.0); s.step(true,ENTER);
        s.step(false,0.0); s.step(false,EXIT-COLLAPSE);
        assert_eq!(s.width,1.0);
        s.step(false,COLLAPSE/2.0); assert!(s.width>0.0 && s.width<1.0);
        assert!((envelope(0.,1.,ATTACK)-0.63212).abs()<1e-4);
        assert!((envelope(1.,0.,DECAY)-0.36788).abs()<1e-4);
        assert_eq!(rainbow(0.),rainbow(1.));
    }
    #[test] fn geometry_and_alpha() {
        let mut buf=vec![0;200*40*4];
        for r in [0.,1.,11.,32.] {
            raster(&mut buf,200,40,r,3.,1.,0.,0.,0.);
            assert!(buf[(100*4)+3]>0);
            assert_eq!(buf[(39*200+100)*4+3],0);
            assert!(buf.chunks_exact(4).all(|p|p[..3].iter().all(|&c|c<=p[3])));
            if r>3. {assert_eq!(buf[3],0);}
        }
        raster(&mut buf,200,40,32.,1.,0.1,0.,0.,0.);
        assert_eq!(buf[3],0); assert!(buf[100*4+3]>0);
        raster(&mut buf,200,40,32.,1.,0.,0.,0.,0.);
        assert!(buf.iter().all(|&p|p==0));
    }
}
