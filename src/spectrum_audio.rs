// Windows GSMTC transport state + render-endpoint WASAPI loopback.
// All COM/WinRT objects are confined to the worker MTA. No audio is stored.
use super::harmonic::{Channel, Energy, Meter, Reading, stereo_balance};
use super::{AudioCom, NetworkGuid, CoCreateInstance};
use super::spectrum_math::{BandFilter, BandCoefficients, BAND_COUNT};
use std::{ffi::c_void, mem, ptr, sync::{Arc, atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering}}, thread, time::{Duration, Instant}};

const fn guid(a:u32,b:u16,c:u16,d:[u8;8])->NetworkGuid { NetworkGuid {a,b,c,d} }
const STATICS:NetworkGuid=guid(0x2050c4ee,0x11a0,0x57de,[0xae,0xd7,0xc9,0x7c,0x70,0x33,0x82,0x45]);
const ASYNC_INFO:NetworkGuid=guid(0x00000036,0,0,[0xc0,0,0,0,0,0,0,0x46]);
const ENUMERATOR_CLSID:NetworkGuid=guid(0xbcde0395,0xe52f,0x467c,[0x8e,0x3d,0xc4,0x57,0x92,0x91,0x69,0x2e]);
const ENUMERATOR_IID:NetworkGuid=guid(0xa95664d2,0x9614,0x4f35,[0xa7,0x46,0xde,0x8d,0xb6,0x36,0x17,0xe6]);
const CLIENT:NetworkGuid=guid(0x1cb9ad4c,0xdbfa,0x4c32,[0xb1,0x78,0xc2,0xf5,0x68,0xa7,0x03,0xb2]);
const CAPTURE:NetworkGuid=guid(0xc8adbd64,0xe71e,0x48a0,[0xa4,0xde,0x18,0x5c,0x39,0x5c,0xd3,0x17]);

#[link(name="runtimeobject")]
extern "system" {
    fn RoInitialize(kind:u32)->i32;
    fn RoUninitialize();
    fn WindowsCreateString(src:*const u16,len:u32,out:*mut *mut c_void)->i32;
    fn WindowsDeleteString(s:*mut c_void)->i32;
    fn RoGetActivationFactory(class:*mut c_void,iid:*const NetworkGuid,out:*mut *mut c_void)->i32;
}
#[link(name="ole32")]
extern "system" { fn CoTaskMemFree(p:*mut c_void); }

unsafe fn object(obj:&AudioCom,slot:usize)->Option<AudioCom>{
    let f:unsafe extern "system" fn(*mut c_void,*mut *mut c_void)->i32=mem::transmute(obj.slot(slot));
    let mut p=ptr::null_mut();
    AudioCom::from_result(f(obj.0,&mut p),p)
}
unsafe fn query(obj:&AudioCom,iid:&NetworkGuid)->Option<AudioCom>{
    let f:unsafe extern "system" fn(*mut c_void,*const NetworkGuid,*mut *mut c_void)->i32=mem::transmute(obj.slot(0));
    let mut p=ptr::null_mut();
    AudioCom::from_result(f(obj.0,iid,&mut p),p)
}
unsafe fn status(obj:&AudioCom,slot:usize)->Option<i32>{
    let f:unsafe extern "system" fn(*mut c_void,*mut i32)->i32=mem::transmute(obj.slot(slot));
    let mut value=0;
    (f(obj.0,&mut value)>=0).then_some(value)
}
unsafe fn manager(stop:&AtomicBool)->Option<AudioCom>{
    let name:Vec<u16>="Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager".encode_utf16().collect();
    let mut h=ptr::null_mut();
    if WindowsCreateString(name.as_ptr(),name.len() as u32,&mut h)<0{return None}
    let mut p=ptr::null_mut();
    let hr=RoGetActivationFactory(h,&STATICS,&mut p);
    WindowsDeleteString(h);
    let factory=AudioCom::from_result(hr,p)?;
    let operation=object(&factory,6)?; // RequestAsync
    let info=query(&operation,&ASYNC_INFO)?;
    let deadline=Instant::now()+Duration::from_secs(3);
    while !stop.load(Ordering::Relaxed) && Instant::now()<deadline {
        match status(&info,7)? { 0=>thread::sleep(Duration::from_millis(20)), 1=>return object(&operation,8), _=>return None }
    }
    None
}
unsafe fn playing(manager:&AudioCom)->Option<bool>{
    let list=object(manager,7)?; // GetSessions / IVectorView
    let n=status(&list,7)?;
    let get:unsafe extern "system" fn(*mut c_void,u32,*mut *mut c_void)->i32=mem::transmute(list.slot(6));
    for i in 0..n.max(0) as u32{
        let mut p=ptr::null_mut();
        if let Some(session)=AudioCom::from_result(get(list.0,i,&mut p),p){
            if let Some(info)=object(&session,9){
                if status(&info,7)==Some(4){return Some(true)} // Playing
            }
        }
    }
    Some(false)
}

#[derive(Clone,Copy)]
enum Sample { Float, I16, I24, I32 }
struct Format { channels:usize, rate:f32, stride:usize, sample:Sample, bytes:usize }
unsafe fn format(p:*const u8)->Option<Format>{
    let word=|off|ptr::read_unaligned(p.add(off).cast::<u16>());
    let tag=word(0); let channels=word(2) as usize; let rate=ptr::read_unaligned(p.add(4).cast::<u32>()) as f32;
    let stride=word(12) as usize; let bits=word(14); let extra=word(16);
    let actual=if tag==0xfffe && extra>=22 {ptr::read_unaligned(p.add(24).cast::<u32>()) as u16} else {tag};
    let sample=match (actual,bits){(3,32)=>Sample::Float,(1,16)=>Sample::I16,(1,24)=>Sample::I24,(1,32)=>Sample::I32,_=>return None};
    let bytes=(bits/8) as usize;
    if channels==0 || channels>64 || stride<channels*bytes || rate<1000.0 {return None}
    Some(Format{channels,rate,stride,sample,bytes})
}
unsafe fn default_device(enumerator:&AudioCom)->Option<AudioCom>{
    let get:unsafe extern "system" fn(*mut c_void,i32,i32,*mut *mut c_void)->i32=mem::transmute(enumerator.slot(4));
    let mut p=ptr::null_mut();
    AudioCom::from_result(get(enumerator.0,0,1,&mut p),p) // eRender, eMultimedia
}
unsafe fn device_id(device:&AudioCom)->Option<Vec<u16>>{
    let f:unsafe extern "system" fn(*mut c_void,*mut *mut u16)->i32=mem::transmute(device.slot(5));
    let mut p=ptr::null_mut();
    if f(device.0,&mut p)<0 || p.is_null(){return None}
    let mut n=0;
    while *p.add(n)!=0 {n+=1}
    let id=std::slice::from_raw_parts(p,n).to_vec();
    CoTaskMemFree(p.cast());
    Some(id)
}
struct Loopback { client:AudioCom, capture:AudioCom, format:Format, filters:Vec<BandFilter>, coefficients:BandCoefficients, id:Vec<u16>, harmonic:Vec<Channel> }
impl Drop for Loopback {
    fn drop(&mut self){unsafe{
        let stop:unsafe extern "system" fn(*mut c_void)->i32=mem::transmute(self.client.slot(11));
        stop(self.client.0);
    }}
}
impl Loopback {
    unsafe fn open(device:&AudioCom,harmonic:bool)->Option<Self>{
        let id=device_id(device)?;
        let activate:unsafe extern "system" fn(*mut c_void,*const NetworkGuid,u32,*mut c_void,*mut *mut c_void)->i32=mem::transmute(device.slot(3));
        let mut p=ptr::null_mut();
        let client=AudioCom::from_result(activate(device.0,&CLIENT,23,ptr::null_mut(),&mut p),p)?;
        let mix:unsafe extern "system" fn(*mut c_void,*mut *mut u8)->i32=mem::transmute(client.slot(8));
        let mut fmt=ptr::null_mut();
        if mix(client.0,&mut fmt)<0 || fmt.is_null(){return None}
        let format=format(fmt);
        let init:unsafe extern "system" fn(*mut c_void,i32,u32,i64,i64,*const u8,*const NetworkGuid)->i32=mem::transmute(client.slot(3));
        let hr=if format.is_some(){init(client.0,0,0x00020000,1_000_000,0,fmt,ptr::null())}else{-1};
        CoTaskMemFree(fmt.cast());
        if hr<0{return None}
        let format=format?;
        let service:unsafe extern "system" fn(*mut c_void,*const NetworkGuid,*mut *mut c_void)->i32=mem::transmute(client.slot(14));
        p=ptr::null_mut();
        let capture=AudioCom::from_result(service(client.0,&CAPTURE,&mut p),p)?;
        let start:unsafe extern "system" fn(*mut c_void)->i32=mem::transmute(client.slot(10));
        if start(client.0)<0{return None}
        let filters=vec![BandFilter::default();format.channels];
        let coefficients=BandFilter::coefficients(format.rate);
        let harmonic=if harmonic{vec![Channel::new(format.rate as f64);format.channels.min(2)]}else{vec![]};
        Some(Self{client,capture,format,filters,coefficients,id,harmonic})
    }
    unsafe fn read(&mut self)->Option<Option<(f32,[f32;BAND_COUNT],Energy,f64,f64)>>{
        let next:unsafe extern "system" fn(*mut c_void,*mut u32)->i32=mem::transmute(self.capture.slot(5));
        let get:unsafe extern "system" fn(*mut c_void,*mut *mut u8,*mut u32,*mut u32,*mut u64,*mut u64)->i32=mem::transmute(self.capture.slot(3));
        let release:unsafe extern "system" fn(*mut c_void,u32)->i32=mem::transmute(self.capture.slot(4));
        let mut sum=0.0f64; let mut classic_bass=0.0f64; let mut bands=[0.0f64;BAND_COUNT]; let mut count=0u64; let mut harmonic=Energy::default();let mut harmonic_count=0u64;let mut stereo_power=[0.0_f64;2];
        for _ in 0..64 {
            let mut packet=0;
            if next(self.capture.0,&mut packet)<0{return None}
            if packet==0{break}
            let mut p=ptr::null_mut(); let mut frames=0; let mut flags=0;
            if get(self.capture.0,&mut p,&mut frames,&mut flags,ptr::null_mut(),ptr::null_mut())<0{return None}
            for i in 0..frames as usize{
                for c in 0..self.format.channels{
                    let v=if flags&2!=0 || p.is_null(){0.0}else{
                        let b=p.add(i*self.format.stride+c*self.format.bytes);
                        match self.format.sample {
                            Sample::Float=>ptr::read_unaligned(b.cast::<f32>()),
                            Sample::I16=>ptr::read_unaligned(b.cast::<i16>()) as f32/32768.0,
                            Sample::I24=>(((i32::from(*b)|i32::from(*b.add(1))<<8|i32::from(*b.add(2))<<16)<<8)>>8) as f32/8388608.0,
                            Sample::I32=>ptr::read_unaligned(b.cast::<i32>()) as f32/2147483648.0,
                        }
                    };
                    if let Some(channel)=self.harmonic.get_mut(c) {
                        let energy=channel.process(v as f64);
                        stereo_power[c]+=energy.rms;
                        harmonic.add(energy);harmonic_count+=1;
                    }
                    let v=if v.is_finite(){v.clamp(-1.0,1.0)}else{0.0};
                    if self.harmonic.is_empty(){
                        let band=self.filters[c].sample(v,&self.coefficients);
                        for j in 0..BAND_COUNT{bands[j]+=f64::from(band[j]*band[j]);}
                        let low=self.filters[c].classic_low();classic_bass+=f64::from(low*low);
                    }
                    sum+=f64::from(v*v);count+=1;
                }
            }
            if release(self.capture.0,frames)<0{return None}
        }
        if count==0{return Some(None)}
        let rms=(sum/count as f64).sqrt() as f32;
        let band_rms=bands.map(|v|(v/count as f64).sqrt() as f32);
        let low=(classic_bass/count as f64).sqrt() as f32;
        // The render engine normalizes each raw RMS band independently.
        let duration=count as f64/self.format.channels as f64/self.format.rate as f64;
        let pan=if self.harmonic.len()==2{
            // Equal sample counts for both front channels; normalize before
            // checking the quiet floor so buffer length can't change balance.
            let n=(harmonic_count as f64*0.5).max(1.0);
            stereo_balance(stereo_power[0]/n,stereo_power[1]/n)
        }else{0.0};
        Some(Some(((rms*1.5+low*2.5).clamp(0.,1.),band_rms,harmonic.rms(harmonic_count.max(1) as f64),duration,pan)))
    }
}
#[derive(Default)]
pub struct Signal {pub playing:AtomicBool,pub level:AtomicU32, pub available:AtomicBool,bands:AtomicU64,harmonic:std::sync::Mutex<Reading>}
impl Signal {
    pub fn harmonic(&self)->Reading{self.harmonic.lock().map(|r|*r).unwrap_or_default()}
    fn publish_harmonic(&self,reading:Reading){if let Ok(mut r)=self.harmonic.try_lock(){*r=reading;}}

    pub fn bands(&self)->[f32;BAND_COUNT]{
        let packed=self.bands.load(Ordering::Relaxed);
        // 10-bit square-root companding preserves quiet detail and allows
        // all six bands to be read together in one atomic snapshot.
        std::array::from_fn(|i|(((packed>>(i*10))&1023) as f32/1023.).powi(2))
    }
    fn publish(&self,level:f32,bands:[f32;BAND_COUNT]){
        self.level.store(level.to_bits(),Ordering::Relaxed);
        let packed=bands.iter().enumerate().fold(0u64,|a,(i,v)|
            a|(((v.clamp(0.,1.).sqrt()*1023.).round() as u64)<<(i*10)));
        self.bands.store(packed,Ordering::Relaxed);
    }
}
pub struct Worker {pub signal:Arc<Signal>,pub harmonic:bool,stop:Arc<AtomicBool>,thread:Option<thread::JoinHandle<()>>}
impl Worker {
    pub fn start(harmonic:bool)->Self{
        let signal=Arc::new(Signal::default()); let stop=Arc::new(AtomicBool::new(false));
        let s=signal.clone();let quit=stop.clone();
        let thread=thread::spawn(move||unsafe{
            if RoInitialize(1)<0{return}
            run(&s,&quit,harmonic);
            RoUninitialize();
        });
        Self{signal,stop,thread:Some(thread),harmonic}
    }
}
impl Drop for Worker{
    fn drop(&mut self){self.stop.store(true,Ordering::Relaxed);if let Some(t)=self.thread.take(){let _=t.join();}}
}
unsafe fn run(signal:&Signal,stop:&AtomicBool,harmonic:bool){
    let origin=Instant::now();let mut meter=Meter::default();
    let mut sessions=None;let mut audio:Option<Loopback>=None;let mut enumerator=None;
    let mut last_media=Instant::now()-Duration::from_secs(4);
    let mut last_endpoint=last_media; let mut last_manager=last_media;
    let mut last_packet=last_media;
    while !stop.load(Ordering::Relaxed){
        let now=Instant::now();
        if !harmonic && sessions.is_none() && now.duration_since(last_manager)>=Duration::from_secs(3){
            last_manager=now;sessions=manager(stop);
        }
        if !harmonic && now.duration_since(last_media)>=Duration::from_millis(150){
            last_media=now;
            let result=sessions.as_ref().and_then(|m|playing(m));
            if result.is_none(){sessions=None;}
            signal.available.store(result.is_some(),Ordering::Relaxed);
            signal.playing.store(result.unwrap_or(false),Ordering::Relaxed);
        }
        if harmonic || signal.playing.load(Ordering::Relaxed){
            if now.duration_since(last_endpoint)>=Duration::from_secs(1){
                last_endpoint=now;
                if enumerator.is_none(){
                    let mut p=ptr::null_mut();
                    enumerator=AudioCom::from_result(CoCreateInstance(&ENUMERATOR_CLSID,ptr::null_mut(),23,&ENUMERATOR_IID,&mut p),p);
                }
                let device=enumerator.as_ref().and_then(|e|default_device(e));
                let id=device.as_ref().and_then(|d|device_id(d));
                if audio.as_ref().map(|a|&a.id)!=id.as_ref() || audio.is_none(){
                    audio=device.as_ref().and_then(|d|Loopback::open(d,harmonic));
                }
            }
            // WASAPI may report no packet on individual polls. Hold the
            // previous sample briefly rather than invent zero-to-peak beats.
            match audio.as_mut().and_then(|a|a.read()) {
                Some(Some((value,bands,energy,duration,pan)))=>{
                    last_packet=Instant::now();
                    signal.publish(value,bands);
                    if harmonic{
                        meter.update(energy,duration,origin.elapsed().as_secs_f64());
                        meter.reading.stereo_balance=pan;
                        signal.publish_harmonic(meter.reading);
                        signal.playing.store(meter.reading.active(),Ordering::Relaxed);
                    }
                }
                Some(None) if last_packet.elapsed()<Duration::from_millis(80)=>{},
                Some(None)=>signal.publish(0.,[0.;BAND_COUNT]),
                None=>{audio=None;signal.publish(0.,[0.;BAND_COUNT]);if harmonic{meter.reading.rms=0.0;signal.publish_harmonic(meter.reading);}}
            }
        }else{
            audio=None;signal.publish(0.,[0.;BAND_COUNT]);
            last_endpoint=now-Duration::from_secs(1);
        }
        if harmonic{
            signal.available.store(audio.is_some(),Ordering::Relaxed);
            signal.playing.store(signal.harmonic().active(),Ordering::Relaxed);
        }
        thread::sleep(Duration::from_millis(if harmonic || signal.playing.load(Ordering::Relaxed){15}else{100}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn companded_six_band_signal_keeps_quiet_detail(){
        let signal=Signal::default();
        let bands=[0.25,0.12,0.012,0.005,0.001,0.0005];
        signal.publish(0.5,bands);
        for (i,actual) in signal.bands().iter().enumerate(){
            assert!((actual-bands[i]).abs()<0.0006);
            assert!(*actual>0.);
        }
        signal.publish(0.,[0.;BAND_COUNT]);
        assert_eq!(signal.bands(),[0.;BAND_COUNT]);
    }
}
