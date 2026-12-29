// Arco · Refractive Harmonics — isolated Windows optical experiment.
// Desktop capture stays GPU-local; composed edge strips are copied transiently
// to native click-through windows. Audio is measured from the default render
// endpoint, never from the microphone. No recording, network, or settings writes.
#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <wtsapi32.h>
#include <d3d11_4.h>
#include <dxgi1_3.h>
#include <dwmapi.h>
#include <d3dcompiler.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <mmreg.h>
#include <winrt/base.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <initializer_list>
#include <memory>
#include <stdexcept>
#include <string>
#include <thread>
#include <vector>

using winrt::com_ptr;
using winrt::check_hresult;
using namespace winrt::Windows::Graphics::Capture;
using namespace winrt::Windows::Graphics::DirectX;
using Clock = std::chrono::steady_clock;
constexpr float PI = 3.14159265359f;
constexpr int MAX_BAND = 64; // physical-pixel hard limit, including dissolve
float clamp01(float v) { return std::clamp(v, 0.f, 1.f); }
float smooth(float from, float to, float dt, float attack, float decay) {
    return from + (to-from)*(1.f-std::exp(-dt/(to>from?attack:decay)));
}

struct Biquad {
    float b0{},b1{},b2{},a1{},a2{},z1{},z2{};
    Biquad() = default;
    Biquad(float rate,float cutoff,bool high) {
        const float w=2*PI*std::clamp(cutoff,10.f,rate*.45f)/rate;
        const float c=std::cos(w), alpha=std::sin(w)/std::sqrt(2.f), norm=1/(1+alpha);
        const float b=(high?1+c:1-c)*.5f;
        b0=b*norm; b1=(high?-2:2)*b*norm; b2=b0;
        a1=-2*c*norm; a2=(1-alpha)*norm;
    }
    float tick(float x) {
        float y=b0*x+z1; z1=b1*x-a1*y+z2; z2=b2*x-a2*y; return y;
    }
};
struct Band {
    Biquad hi,lo;
    Band(float rate,float lower,float upper):hi(rate,lower,true),lo(rate,upper,false){}
    float tick(float x) {return lo.tick(hi.tick(x));}
};
struct Channel {
    std::array<Band,3> bands;
    explicit Channel(float r):bands{Band(r,30,180),Band(r,180,2500),Band(r,2500,12000)}{}
};
struct Energy {float bass{},mid{},high{},hit{};};

class Audio {
    com_ptr<IAudioClient> client;
    com_ptr<IAudioCaptureClient> capture;
    WAVEFORMATEX* format{};
    std::vector<Channel> channels;
    bool floating{}, started{};
    int bits{}, bytes{};
    std::array<float,3> peak{.075f,.045f,.025f}, env{};
    float previousBass{}, baseline{}, impulse{}, sinceHit{1.f};
public:
    ~Audio(){if(started)client->Stop(); if(format)CoTaskMemFree(format);}
    void start(){
        com_ptr<IMMDeviceEnumerator> e;
        check_hresult(CoCreateInstance(__uuidof(MMDeviceEnumerator),nullptr,CLSCTX_ALL,
            __uuidof(IMMDeviceEnumerator),e.put_void()));
        com_ptr<IMMDevice> endpoint;
        check_hresult(e->GetDefaultAudioEndpoint(eRender,eConsole,endpoint.put()));
        check_hresult(endpoint->Activate(__uuidof(IAudioClient),CLSCTX_ALL,nullptr,client.put_void()));
        check_hresult(client->GetMixFormat(&format));
        auto tag=format->wFormatTag;
        if(tag==WAVE_FORMAT_EXTENSIBLE && format->cbSize>=22)
            tag=static_cast<WORD>(reinterpret_cast<WAVEFORMATEXTENSIBLE*>(format)->SubFormat.Data1);
        floating=tag==WAVE_FORMAT_IEEE_FLOAT;
        bits=format->wBitsPerSample; bytes=bits/8;
        if((!floating && tag!=WAVE_FORMAT_PCM) || (floating && bits!=32) ||
            (!floating && bits!=16 && bits!=24 && bits!=32) || !format->nChannels ||
            format->nBlockAlign < format->nChannels*bytes)
            throw std::runtime_error("Unsupported WASAPI mix format");
        for(unsigned i=0;i<format->nChannels;++i) channels.emplace_back(float(format->nSamplesPerSec));
        check_hresult(client->Initialize(AUDCLNT_SHAREMODE_SHARED,AUDCLNT_STREAMFLAGS_LOOPBACK,
            1000000,0,format,nullptr)); // 100 ms buffer, polled without blocking
        check_hresult(client->GetService(__uuidof(IAudioCaptureClient),capture.put_void()));
        check_hresult(client->Start()); started=true;
    }
    float sample(const BYTE* p) const {
        if(floating){float v; std::memcpy(&v,p,4);return std::isfinite(v)?std::clamp(v,-1.f,1.f):0.f;}
        if(bits==16){int16_t v;std::memcpy(&v,p,2);return v/32768.f;}
        if(bits==24){int32_t v=p[0]|(p[1]<<8)|(p[2]<<16);if(v&0x800000)v-=0x1000000;return v/8388608.f;}
        int32_t v;std::memcpy(&v,p,4);return v/2147483648.f;
    }
    Energy read(float dt) {
        std::array<double,3> sum{}; unsigned count=0;
        if(started){
            UINT32 packet=0; check_hresult(capture->GetNextPacketSize(&packet));
            // Cap work if the endpoint delivers a backlog.
            for(int n=0;packet && n<32;++n){
                BYTE* data=nullptr; UINT32 frames=0; DWORD flags=0;
                check_hresult(capture->GetBuffer(&data,&frames,&flags,nullptr,nullptr));
                bool silent=(flags&AUDCLNT_BUFFERFLAGS_SILENT)!=0 || !data;
                for(UINT32 i=0;i<frames;++i)for(unsigned ch=0;ch<channels.size();++ch){
                    float x=silent?0.f:sample(data+i*format->nBlockAlign+ch*bytes);
                    for(int j=0;j<3;++j){float y=channels[ch].bands[j].tick(x);sum[j]+=double(y)*y;}
                    ++count;
                }
                check_hresult(capture->ReleaseBuffer(frames));
                check_hresult(capture->GetNextPacketSize(&packet));
            }
        }
        constexpr std::array<float,3> floors{.075f,.045f,.025f};
        for(int j=0;j<3;++j){
            float raw=count?static_cast<float>(std::sqrt(sum[j]/count)):0.f;
            peak[j]=std::max({floors[j],raw,peak[j]*std::exp(-dt/4.f)});
            float target=clamp01((raw-.0006f)/peak[j]);
            env[j]=smooth(env[j],target,dt,j==2?.018f:.035f,j==0?.24f:j==1?.18f:.09f);
        }
        sinceHit+=dt;
        float rise=env[0]-previousBass;
        if(env[0]>.26f && rise>.045f && env[0]>baseline+.10f && sinceHit>.20f){
            impulse=std::max(impulse,clamp01(env[0]*.8f+rise*2.f)); sinceHit=0;
        }
        previousBass=env[0]; baseline=smooth(baseline,env[0],dt,.45f,.60f);
        impulse*=std::exp(-dt/.29f);
        return {env[0],env[1],env[2],impulse};
    }
};

// One pixel shader samples the actual captured background. RGB separation is
// separate texture sampling, not a rainbow overlay. The signed-distance mask
// is transparent outside the rounded edge band; the inward soft fade is C1.
const char* SHADER=R"HLSL(
cbuffer Params : register(b0) {
    float2 size; float time; float depth;
    float radius; float strength; float dispersion; float enabled;
    float bass; float mid; float high; float hit;
    float reduced; float preview; float clearGlass; float pad;
};
Texture2D desktop : register(t0);
SamplerState linearClamp : register(s0);
struct VOut {float4 position:SV_Position;};
VOut VS(uint id:SV_VertexID) {
    VOut o; float2 v=float2((id<<1)&2,id&2);
    o.position=float4(v*float2(2,-2)+float2(-1,1),0,1); return o;
}
float sdRound(float2 p,float2 halfSize,float r) {
    float2 q=abs(p)-halfSize+r;
    return min(max(q.x,q.y),0)+length(max(q,0))-r;
}
float3 spectrum(float t) {
    return .58+.42*cos(6.2831853*(t+float3(0,.67,.33)));
}
float4 PS(VOut i):SV_Target {
    float2 px=i.position.xy, halfSize=size*.5;
    // Secondary hard guard. Live rendering also scissors to edge strips.
    float2 border=min(px,size-px);
    // Native color-keyed windows need flattened RGB. Use the exact key for
    // pixels outside the optical mask; precompose the smooth falloff over
    // the original desktop at pixels inside it.
    const float3 key=float3(1.0/255.0,0,1.0/255.0);
    float4 base=float4(key,1);
    [branch] if(preview>.5) base=float4(desktop.SampleLevel(linearClamp,px/size,0).rgb,1);
    if(min(border.x,border.y)>64 || enabled<.001) return base;
    float2 p=px-halfSize;
    float r=min(radius,min(halfSize.x,halfSize.y)-1);
    float sd=sdRound(p,halfSize,r), d=-sd;
    if(d<-.75 || d>64) return base;
    float2 q=abs(p)-halfSize+r;
    float2 n=sign(p)*max(q,0);
    if(dot(n,n)<.0001) n=(q.x>q.y)?float2(sign(p.x),0):float2(0,sign(p.y));
    n=normalize(n+float2(1e-7,1e-7));
    float2 tangent=float2(-n.y,n.x);
    float phase=atan2(p.y/max(halfSize.y,1),p.x/max(halfSize.x,1));
    float travel=lerp(time,0,reduced);
    float wave=sin(phase*11-travel*3.1);
    float drift=sin(phase*5+travel*1.45);
    // Bass flexes the lens, mids undulate the surface, highs sharpen the glint.
    float width=clamp(depth*(.85+.13*mid*wave+.10*mid*drift+
        strength*(.28*bass+.48*hit)),4,60);
    if(d>width) return base;
    float u=saturate(d/width);
    float fall=1-smoothstep(.26,1,u);
    float edge=smoothstep(-.75,.85,d);
    float bell=sin(3.14159265*u);
    float3 color;
    [branch] if(clearGlass>.5) {
        // Cross-section of a continuously curved glass ridge. The surface
        // normal follows the derivative of its height instead of a painted
        // rainbow or an arbitrary RGB split. Approximate air-to-glass Snell
        // transmission with a nominal optical index of 1.50.
        const float ior=1.50;
        float height=width*(.46+strength*(.46+.42*bass+.56*hit));
        height*=1+.08*mid*wave;
        float slope=height/width*3.14159265*cos(3.14159265*u);
        float tangentSlope=mid*strength*.19*cos(phase*11-travel*3.1)*bell;
        float3 normal=normalize(float3(n*slope-tangent*tangentSlope,1));
        const float3 incident=float3(0,0,-1);
        float3 transmitted=refract(incident,normal,1/ior);
        float opticalDistance=width*(.66+strength*(.59+.34*bass+.50*hit))*(.55+.45*bell);
        float2 offset=transmitted.xy/max(.35,-transmitted.z)*opticalDistance;
        // One RGB sample: true source colors are preserved, no added hue,
        // artificial chromatic aberration, or channel separation.
        float2 lensUV=clamp((px+offset)/size,.5/size,1-.5/size);
        float3 refracted=desktop.SampleLevel(linearClamp,lensUV,0).rgb;
        // Schlick Fresnel approximation gives grazing-angle reflections.
        // Reflect only nearby background light plus a restrained neutral
        // glancing highlight, rather than injecting a colored light source.
        float f0=pow((ior-1)/(ior+1),2);
        float fresnel=f0+(1-f0)*pow(1-saturate(normal.z),5);
        float2 reflectedUV=clamp((px+n*min(5.5,width*.16)-offset*.15)/size,.5/size,1-.5/size);
        float3 reflected=desktop.SampleLevel(linearClamp,reflectedUV,0).rgb;
        color=lerp(refracted,reflected,saturate(fresnel*.85));
        float rim=exp(-pow((u-.12)/.093,2));
        float glint=pow(saturate(.5+.5*sin(phase*18-travel*5.2)),12);
        float3 halfLight=normalize(float3(-.28,-.38,1.8));
        float spec=pow(saturate(dot(normal,halfLight)),48);
        float luma=dot(reflected,float3(.2126,.7152,.0722));
        float highlight=rim*(.018+.12*fresnel+
            strength*(.045*hit+.048*high*glint))+.023*spec*(.5+.5*high);
        highlight*=.66+.34*luma;
        color=lerp(color,float3(.96,.96,.96),min(.16,highlight));
        // Tiny neutral transmission loss adds depth without a hard dark rim.
        color*=1-.028*bell*(1-normal.z);
    }else {
        float bend=bell*(2.0+strength*(4.5+bass*8+hit*13+mid*wave*2));
        float2 offset=(-n*bend+tangent*wave*mid*strength*3*bell);
        float spread=dispersion*bell*(.55+strength*(high*2+hit*.6));
        float2 uv=clamp((px+offset)/size,.5/size,1-.5/size);
        float2 split=(n+.26*tangent)*spread/size;
        float3 refracted=float3(desktop.SampleLevel(linearClamp,uv+split,0).r,
                              desktop.SampleLevel(linearClamp,uv,0).g,
                              desktop.SampleLevel(linearClamp,uv-split,0).b);
        float glint=pow(saturate(.5+.5*sin(phase*18-travel*5.2)),12);
        float rim=exp(-pow((u-.11)/.105,2));
        float inner=exp(-pow((u-.33)/.15,2));
        float3 hue=spectrum(phase*.28+travel*.13+mid*.16);
        // Mostly optical glass; color accents are bounded, not additive white.
        float reflect=saturate(.085+strength*(.10*mid+.23*hit+.30*high*glint));
        color=lerp(refracted,hue,dispersion*reflect*inner);
        color=lerp(color,lerp(hue,float3(.91,.96,1),.32),rim*reflect);
    }
    float a=saturate(edge*fall*enabled*(.72+strength*(.13+bass*.10+hit*.04)));
    if(preview>.5) return float4(lerp(base.rgb,saturate(color),a),1);
    if(a<.006) return base;
    float3 original=desktop.SampleLevel(linearClamp,px/size,0).rgb;
    float3 result=lerp(original,saturate(color),a);
    // Avoid punching an accidental hole if a real pixel quantizes to the key.
    if(all(abs(result-key)<.501/255.0)) result.r=3.0/255.0;
    return float4(result,1);
}
)HLSL";
com_ptr<ID3DBlob> compile(const char* entry,const char* target){
    com_ptr<ID3DBlob> code,err;
    HRESULT hr=D3DCompile(SHADER,std::strlen(SHADER),"portal.hlsl",nullptr,nullptr,
        entry,target,D3DCOMPILE_ENABLE_STRICTNESS|D3DCOMPILE_OPTIMIZATION_LEVEL3,0,code.put(),err.put());
    if(FAILED(hr) && err) std::cerr<<static_cast<const char*>(err->GetBufferPointer())<<"\n";
    check_hresult(hr);return code;
}
struct alignas(16) Params {
    float w,h,time,depth,radius,strength,dispersion,enabled;
    float bass,mid,high,hit,reduced,preview,clearGlass,pad;
};
static_assert(sizeof(Params)==64);
struct Options {
    float depth=23,radius=26,strength=.82f,dispersion=.65f;
    int fps=60; bool pulse=false,selftest=false,preview=false,duplication=false,clearGlass=true;
};
Options parse(int argc,char** argv){
    Options o;
    for(int i=1;i<argc;++i){
        std::string s=argv[i];
        auto value=[&](){if(++i>=argc)throw std::runtime_error("Missing option value");float v=std::stof(argv[i]);if(!std::isfinite(v))throw std::runtime_error("Nonfinite option");return v;};
        if(s=="--depth")o.depth=std::clamp(value(),5.f,44.f);
        else if(s=="--radius")o.radius=std::clamp(value(),1.f,48.f);
        else if(s=="--strength")o.strength=clamp01(value());
        else if(s=="--dispersion")o.dispersion=clamp01(value());
        else if(s=="--fps")o.fps=static_cast<int>(std::clamp(value(),30.f,144.f));
        else if(s=="--pulse")o.pulse=true;
        else if(s=="--self-test")o.selftest=true;
        else if(s=="--preview")o.preview=true;
        else if(s=="--glass"){
            if(++i>=argc)throw std::runtime_error("Missing glass mode (clear or spectral)");
            std::string mode=argv[i];
            if(mode=="clear")o.clearGlass=true;
            else if(mode=="spectral")o.clearGlass=false;
            else throw std::runtime_error("Unknown glass mode: "+mode);
        }
        else if(s=="--capture"){
            if(++i>=argc)throw std::runtime_error("Missing capture backend (duplication or wgc)");
            std::string backend=argv[i];
            if(backend=="duplication")o.duplication=true;
            else if(backend=="wgc")o.duplication=false;
            else throw std::runtime_error("Unknown capture backend: "+backend);
        }
        else throw std::runtime_error("Unknown option: "+s);
    } return o;
}
std::atomic<bool> running{true};
bool pulseMode=false, visible=true;
BOOL WINAPI console_exit(DWORD event){
    if(event==CTRL_C_EVENT||event==CTRL_BREAK_EVENT){
        running.store(false);return TRUE;
    }
    return FALSE;
}
struct ConsoleExit {
    bool registered=SetConsoleCtrlHandler(console_exit,TRUE)!=FALSE;
    ~ConsoleExit(){if(registered)SetConsoleCtrlHandler(console_exit,FALSE);}
};
struct Shortcut { UINT modifiers,key;const char* label; };
constexpr UINT CTRL_ALT=MOD_CONTROL|MOD_ALT|MOD_NOREPEAT;
const char* bind_shortcut(HWND hwnd,int id,std::initializer_list<Shortcut> choices){
    for(const auto& s:choices) if(RegisterHotKey(hwnd,id,s.modifiers,s.key)) return s.label;
    return "unavailable";
}
LRESULT CALLBACK proc(HWND hwnd,UINT msg,WPARAM wp,LPARAM lp){
    switch(msg){
        case WM_NCHITTEST:return HTTRANSPARENT;
        case WM_MOUSEACTIVATE:return MA_NOACTIVATE;
        case WM_HOTKEY:
            if(wp==1) running=false;
            if(wp==2){pulseMode=!pulseMode;std::cout<<(pulseMode?"Synthetic pulse mode\n":"Live audio mode\n");}
            if(wp==3)visible=!visible;
            return 0;
        case WM_DISPLAYCHANGE: case WM_CLOSE: case WM_DESTROY: running=false;return 0;
        case WM_WTSSESSION_CHANGE:if(wp==WTS_SESSION_LOCK)running=false;return 0;
        case WM_POWERBROADCAST:if(wp==PBT_APMSUSPEND)running=false;return TRUE;
    }
    return DefWindowProcW(hwnd,msg,wp,lp);
}
struct Window {
    HWND hwnd{};
    const char* exitLabel="unavailable";
    const char* pulseLabel="unavailable";
    const char* hideLabel="unavailable";
    ~Window(){if(hwnd){ShowWindow(hwnd,SW_HIDE);for(int i=1;i<=3;++i)UnregisterHotKey(hwnd,i);WTSUnRegisterSessionNotification(hwnd);DestroyWindow(hwnd);}}
    void create(RECT rect,bool preview){
        WNDCLASSW wc{};wc.lpfnWndProc=proc;wc.hInstance=GetModuleHandleW(nullptr);wc.lpszClassName=L"ArcoRefractiveLab";
        if(!RegisterClassW(&wc))winrt::throw_last_error();
        // Hidden control window receives hotkeys, WTS and display changes,
        // never participates in hit testing or desktop capture.
        (void)rect;(void)preview;
        hwnd=CreateWindowExW(WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE,
            wc.lpszClassName,L"Arco Refractive Harmonics control",WS_POPUP,0,0,1,1,
            nullptr,nullptr,wc.hInstance,nullptr);
        if(!hwnd)winrt::throw_last_error();
        // F12 is reserved by Windows for the debugger, even with modifiers.
        exitLabel=bind_shortcut(hwnd,1,{
            {CTRL_ALT,VK_F9,"Ctrl+Alt+F9"},
            {CTRL_ALT|MOD_SHIFT,'Q',"Ctrl+Alt+Shift+Q"},
            {CTRL_ALT|MOD_SHIFT,VK_F9,"Ctrl+Alt+Shift+F9"},
            {CTRL_ALT,VK_F8,"Ctrl+Alt+F8"}
        });
        if(std::strcmp(exitLabel,"unavailable")==0)
            throw std::runtime_error("All emergency exit shortcuts are unavailable; overlay not shown. Close shortcut managers and retry.");
        pulseLabel=bind_shortcut(hwnd,2,{
            {CTRL_ALT,VK_F11,"Ctrl+Alt+F11"},
            {CTRL_ALT|MOD_SHIFT,'P',"Ctrl+Alt+Shift+P"}
        });
        hideLabel=bind_shortcut(hwnd,3,{
            {CTRL_ALT,VK_F10,"Ctrl+Alt+F10"},
            {CTRL_ALT|MOD_SHIFT,'H',"Ctrl+Alt+Shift+H"}
        });
        if(std::strcmp(pulseLabel,"unavailable")==0)
            std::cerr<<"Pulse toggle hotkey unavailable. Use --pulse when launching.\n";
        if(std::strcmp(hideLabel,"unavailable")==0)
            std::cerr<<"Hide hotkey unavailable. Exit with "<<exitLabel<<".\n";
        if(!WTSRegisterSessionNotification(hwnd,NOTIFY_FOR_THIS_SESSION))
            throw std::runtime_error("Could not register lock notification.");
    }
};
constexpr COLORREF EDGE_KEY=RGB(1,0,1);
constexpr uint32_t EDGE_BGRA=0xff010001u;
struct EdgeSurface {
    HWND hwnd{};
    D3D11_RECT rect{};
    int w{},h{};
    std::vector<uint32_t> pixels;
    BITMAPINFO bitmap{};
    bool paintFailed=false;
    ~EdgeSurface(){if(hwnd)DestroyWindow(hwnd);}
    static LRESULT CALLBACK message(HWND hwnd,UINT msg,WPARAM wp,LPARAM lp){
        auto self=reinterpret_cast<EdgeSurface*>(GetWindowLongPtrW(hwnd,GWLP_USERDATA));
        if(msg==WM_NCCREATE){
            self=static_cast<EdgeSurface*>(reinterpret_cast<CREATESTRUCTW*>(lp)->lpCreateParams);
            SetWindowLongPtrW(hwnd,GWLP_USERDATA,reinterpret_cast<LONG_PTR>(self));
        }
        if(msg==WM_NCHITTEST)return HTTRANSPARENT;
        if(msg==WM_MOUSEACTIVATE)return MA_NOACTIVATE;
        if(msg==WM_ERASEBKGND)return 1;
        if(msg==WM_PAINT&&self){
            PAINTSTRUCT ps{};HDC dc=BeginPaint(hwnd,&ps);
            if(dc){
                int rows=SetDIBitsToDevice(dc,0,0,self->w,self->h,0,0,0,self->h,
                    self->pixels.data(),&self->bitmap,DIB_RGB_COLORS);
                if(rows==0 && !IsRectEmpty(&ps.rcPaint))self->paintFailed=true;
                EndPaint(hwnd,&ps);
            }
            return 0;
        }
        return DefWindowProcW(hwnd,msg,wp,lp);
    }
    void create(const RECT& monitor,D3D11_RECT bounds,bool preview){
        rect=bounds;w=rect.right-rect.left;h=rect.bottom-rect.top;
        pixels.assign(size_t(w)*h,EDGE_BGRA);
        bitmap.bmiHeader.biSize=sizeof(BITMAPINFOHEADER);
        bitmap.bmiHeader.biWidth=w;bitmap.bmiHeader.biHeight=-h;
        bitmap.bmiHeader.biPlanes=1;bitmap.bmiHeader.biBitCount=32;bitmap.bmiHeader.biCompression=BI_RGB;
        // Native OS hit testing passes *all* input through when BOTH styles
        // are set. No low-level input hooks, forwarding or cursor workarounds.
        hwnd=CreateWindowExW(WS_EX_TOPMOST|WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE|
            WS_EX_LAYERED|WS_EX_TRANSPARENT,L"ArcoRefractiveEdge",L"Arco Refractive Edge",
            WS_POPUP,monitor.left+rect.left,monitor.top+rect.top,w,h,nullptr,nullptr,
            GetModuleHandleW(nullptr),this);
        if(!hwnd)winrt::throw_last_error();
        // Color key + regular redirected painting, not UpdateLayeredWindow:
        // per-pixel-alpha ULW can conflict with WDA_EXCLUDEFROMCAPTURE.
        if(!SetLayeredWindowAttributes(hwnd,EDGE_KEY,255,LWA_COLORKEY|LWA_ALPHA))winrt::throw_last_error();
        const auto styles=GetWindowLongPtrW(hwnd,GWL_EXSTYLE);
        if((styles&(WS_EX_LAYERED|WS_EX_TRANSPARENT))!=(WS_EX_LAYERED|WS_EX_TRANSPARENT))
            throw std::runtime_error("Click-through window styles not set; overlay not shown.");
        (void)preview;
    }
    void paint(){
        InvalidateRect(hwnd,nullptr,FALSE);
        if(IsWindowVisible(hwnd))UpdateWindow(hwnd);
        if(paintFailed)throw std::runtime_error("Edge window paint failed.");
    }
    void show(){
        SetWindowPos(hwnd,HWND_TOPMOST,0,0,0,0,
            SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE|SWP_SHOWWINDOW);
        paint();
    }
    void hide()noexcept{if(hwnd)ShowWindow(hwnd,SW_HIDE);}
    void exclude(){
        if(!SetWindowDisplayAffinity(hwnd,WDA_EXCLUDEFROMCAPTURE)){
            std::cerr<<"Capture exclusion error: "<<GetLastError()<<"\n";
            throw std::runtime_error("Windows rejected click-through surface capture exclusion. Lab stopped; try --preview.");
        }
        DWORD affinity=0;
        if(!GetWindowDisplayAffinity(hwnd,&affinity)||affinity!=WDA_EXCLUDEFROMCAPTURE)
            throw std::runtime_error("Could not verify capture exclusion. Lab stopped; try --preview.");
    }
};
struct EdgeWindows {
    std::vector<std::unique_ptr<EdgeSurface>> surfaces;
    bool shown=false;
    ~EdgeWindows(){hide();}
    void create(RECT monitor,bool preview){
        WNDCLASSW wc{};wc.lpfnWndProc=EdgeSurface::message;wc.hInstance=GetModuleHandleW(nullptr);
        wc.lpszClassName=L"ArcoRefractiveEdge";
        if(!RegisterClassW(&wc))winrt::throw_last_error();
        const LONG w=monitor.right-monitor.left,h=monitor.bottom-monitor.top;
        const std::array<D3D11_RECT,4> rects={{{0,0,w,MAX_BAND},{0,h-MAX_BAND,w,h},
            {0,MAX_BAND,MAX_BAND,h-MAX_BAND},{w-MAX_BAND,MAX_BAND,w,h-MAX_BAND}}};
        auto add=[&](D3D11_RECT r){
            auto surface=std::make_unique<EdgeSurface>();surface->create(monitor,r,preview);
            surfaces.push_back(std::move(surface));
        };
        if(preview)add({0,0,w,h});else for(auto r:rects)add(r);
    }
    void show(){for(auto& s:surfaces)s->show();shown=true;}
    void hide()noexcept{for(auto& s:surfaces)s->hide();shown=false;}
    void exclude(){
        // Show fully color-keyed (invisible) windows first so DWM creates their
        // redirection surfaces; verify every exclusion before starting WGC.
        show();
        check_hresult(DwmFlush());
        for(auto& s:surfaces)s->exclude();
        check_hresult(DwmFlush());
    }
    void verify_hit_test(){
        // Sanity check after real content is first painted, not just on the
        // initial fully transparent surface. Windows' layered hit testing is
        // authoritative; this is an extra fail-safe check.
        for(auto& s:surfaces){
            RECT r{};if(!GetWindowRect(s->hwnd,&r))winrt::throw_last_error();
            // Pick a genuinely drawn pixel along the strip's middle
            // cross-section rather than a keyed-out pixel near its inner edge.
            const bool horizontal=s->w>s->h;
            int x=s->w/2,y=s->h/2;
            bool found=false;
            for(int k=0;k<(horizontal?s->h:s->w);++k){
                if(horizontal)y=k;else x=k;
                if((s->pixels[size_t(y)*s->w+x]&0xffffffu)!=(EDGE_BGRA&0xffffffu)){
                    found=true;break;
                }
            }
            if(!found)continue;
            POINT pt{r.left+x,r.top+y};
            HWND hit=WindowFromPoint(pt);
            for(auto& own:surfaces)if(hit==own->hwnd){
                hide();throw std::runtime_error("Click-through self-check failed; overlay hidden.");
            }
        }
    }
};
struct DisplayAdapter {
    com_ptr<IDXGIAdapter1> adapter;
    com_ptr<IDXGIOutput1> output;
};
DisplayAdapter find_display_adapter(HMONITOR monitor){
    com_ptr<IDXGIFactory1> factory;
    check_hresult(CreateDXGIFactory1(__uuidof(IDXGIFactory1),factory.put_void()));
    for(UINT ai=0;;++ai){
        com_ptr<IDXGIAdapter1> adapter;
        HRESULT hr=factory->EnumAdapters1(ai,adapter.put());
        if(hr==DXGI_ERROR_NOT_FOUND)break;
        check_hresult(hr);
        for(UINT oi=0;;++oi){
            com_ptr<IDXGIOutput> output;
            hr=adapter->EnumOutputs(oi,output.put());
            if(hr==DXGI_ERROR_NOT_FOUND)break;
            check_hresult(hr);
            DXGI_OUTPUT_DESC desc{};
            check_hresult(output->GetDesc(&desc));
            if(desc.AttachedToDesktop&&desc.Monitor==monitor){
                if(desc.Rotation!=DXGI_MODE_ROTATION_IDENTITY&&desc.Rotation!=DXGI_MODE_ROTATION_UNSPECIFIED)
                    throw std::runtime_error("Rotated output not supported by duplication lab; use --capture wgc.");
                return {std::move(adapter),output.as<IDXGIOutput1>()};
            }
        }
    }
    throw std::runtime_error("No DXGI adapter for the primary display. Use --capture wgc.");
}
struct Renderer {
    com_ptr<ID3D11Device> dev;com_ptr<ID3D11DeviceContext> ctx;
    com_ptr<IDXGIDevice> dxgi;
    com_ptr<ID3D11RenderTargetView> rtv;com_ptr<ID3D11Texture2D> texture,output;
    std::vector<com_ptr<ID3D11Texture2D>> staging;
    com_ptr<ID3D11Query> ready;
    bool pending=false;
    com_ptr<ID3D11ShaderResourceView> srv;
    com_ptr<ID3D11VertexShader> vs;com_ptr<ID3D11PixelShader> ps;
    com_ptr<ID3D11Buffer> constants;com_ptr<ID3D11SamplerState> sampler;com_ptr<ID3D11RasterizerState> raster;
    unsigned w{},h{};
    void start(unsigned width,unsigned height,const EdgeWindows& edges,IDXGIAdapter* adapter=nullptr){
        w=width;h=height;D3D_FEATURE_LEVEL level{};
        check_hresult(D3D11CreateDevice(adapter,adapter?D3D_DRIVER_TYPE_UNKNOWN:D3D_DRIVER_TYPE_HARDWARE,nullptr,D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            nullptr,0,D3D11_SDK_VERSION,dev.put(),&level,ctx.put()));
        auto multi=ctx.as<ID3D11Multithread>();multi->SetMultithreadProtected(TRUE);
        dxgi=dev.as<IDXGIDevice>();
        D3D11_TEXTURE2D_DESC tex{};tex.Width=w;tex.Height=h;tex.MipLevels=1;tex.ArraySize=1;
        tex.Format=DXGI_FORMAT_B8G8R8A8_UNORM;tex.SampleDesc.Count=1;tex.Usage=D3D11_USAGE_DEFAULT;
        tex.BindFlags=D3D11_BIND_SHADER_RESOURCE;
        check_hresult(dev->CreateTexture2D(&tex,nullptr,texture.put()));
        check_hresult(dev->CreateShaderResourceView(texture.get(),nullptr,srv.put()));
        auto renderDesc=tex;renderDesc.BindFlags=D3D11_BIND_RENDER_TARGET;
        check_hresult(dev->CreateTexture2D(&renderDesc,nullptr,output.put()));
        check_hresult(dev->CreateRenderTargetView(output.get(),nullptr,rtv.put()));
        for(const auto& s:edges.surfaces){
            auto readDesc=tex;readDesc.Width=s->w;readDesc.Height=s->h;
            readDesc.Usage=D3D11_USAGE_STAGING;readDesc.BindFlags=0;readDesc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
            com_ptr<ID3D11Texture2D> st;check_hresult(dev->CreateTexture2D(&readDesc,nullptr,st.put()));
            staging.push_back(std::move(st));
        }
        D3D11_QUERY_DESC q{D3D11_QUERY_EVENT,0};
        check_hresult(dev->CreateQuery(&q,ready.put()));
        auto v=compile("VS","vs_5_0"),p=compile("PS","ps_5_0");
        check_hresult(dev->CreateVertexShader(v->GetBufferPointer(),v->GetBufferSize(),nullptr,vs.put()));
        check_hresult(dev->CreatePixelShader(p->GetBufferPointer(),p->GetBufferSize(),nullptr,ps.put()));
        D3D11_BUFFER_DESC cb{};cb.ByteWidth=sizeof(Params);cb.Usage=D3D11_USAGE_DEFAULT;cb.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        check_hresult(dev->CreateBuffer(&cb,nullptr,constants.put()));
        D3D11_SAMPLER_DESC sd{};sd.Filter=D3D11_FILTER_MIN_MAG_MIP_LINEAR;
        sd.AddressU=sd.AddressV=sd.AddressW=D3D11_TEXTURE_ADDRESS_CLAMP;sd.ComparisonFunc=D3D11_COMPARISON_NEVER;sd.MaxLOD=D3D11_FLOAT32_MAX;
        check_hresult(dev->CreateSamplerState(&sd,sampler.put()));
        D3D11_RASTERIZER_DESC rd{};rd.FillMode=D3D11_FILL_SOLID;rd.CullMode=D3D11_CULL_NONE;
        rd.DepthClipEnable=TRUE;rd.ScissorEnable=TRUE;
        check_hresult(dev->CreateRasterizerState(&rd,raster.put()));
    }
    void copy(const Direct3D11CaptureFrame& frame){
        auto access=frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
        com_ptr<ID3D11Texture2D> src;check_hresult(access->GetInterface(__uuidof(ID3D11Texture2D),src.put_void()));
        if(frame.ContentSize().Width!=int(w)||frame.ContentSize().Height!=int(h))
            throw std::runtime_error("Capture size changed; restart experiment.");
        copy_texture(src.get());
    }
    void copy_texture(ID3D11Texture2D* src){
        D3D11_TEXTURE2D_DESC d{};src->GetDesc(&d);
        if(d.Width!=w || d.Height!=h || d.Format!=DXGI_FORMAT_B8G8R8A8_UNORM)
            throw std::runtime_error("Capture format or size changed; restart experiment.");
        // Unbind before writing the SRV's resource. GPU-to-GPU, never mapped.
        ID3D11ShaderResourceView* nil=nullptr;ctx->PSSetShaderResources(0,1,&nil);
        ctx->CopyResource(texture.get(),src);
    }
    void pattern(){
        // High-contrast architectural grid, generated once; no desktop capture.
        std::vector<uint32_t> pixels(size_t(w)*h);
        for(unsigned y=0;y<h;++y)for(unsigned x=0;x<w;++x){
            float a=float(x)/w,b=float(y)/h;
            float wave=std::sin(a*11.f+b*8.f);
            int r=int(30+75*a+30*wave),g=int(45+70*(1-b)+20*wave),bl=int(80+100*b+25*wave);
            if(x%32<2 || y%32<2){r+=62;g+=62;bl+=62;}
            if((x/96+y/96)%2==0){r+=15;g+=15;bl+=15;}
            pixels[size_t(y)*w+x]=0xff000000u|(uint32_t(std::clamp(r,0,255))<<16)|
                (uint32_t(std::clamp(g,0,255))<<8)|uint32_t(std::clamp(bl,0,255));
        }
        ctx->UpdateSubresource(texture.get(),0,nullptr,pixels.data(),w*4,0);
    }
    bool present(EdgeWindows& edges){
        if(!pending)return false;
        HRESULT hr=ctx->GetData(ready.get(),nullptr,0,D3D11_ASYNC_GETDATA_DONOTFLUSH);
        if(hr==S_FALSE)return false;
        check_hresult(hr);
        for(size_t i=0;i<staging.size();++i){
            auto& s=*edges.surfaces[i];
            D3D11_MAPPED_SUBRESOURCE m{};
            check_hresult(ctx->Map(staging[i].get(),0,D3D11_MAP_READ,0,&m));
            for(int y=0;y<s.h;++y)
                std::memcpy(s.pixels.data()+size_t(y)*s.w,
                    static_cast<const BYTE*>(m.pData)+size_t(y)*m.RowPitch,size_t(s.w)*4);
            ctx->Unmap(staging[i].get(),0);
        }
        for(auto& s:edges.surfaces)s->paint();
        pending=false;
        return true;
    }
    void draw(const Params& p,const EdgeWindows& edges){
        // Drop a render when the previous GPU transfer hasn't completed.
        // Never stall the UI or grow an unbounded queue.
        if(pending)return;
        const float clear[]={1.f/255.f,0,1.f/255.f,1};ctx->ClearRenderTargetView(rtv.get(),clear);
        D3D11_VIEWPORT vp{0,0,float(w),float(h),0,1};ctx->RSSetViewports(1,&vp);
        ID3D11RenderTargetView* rt=rtv.get();ctx->OMSetRenderTargets(1,&rt,nullptr);
        ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx->VSSetShader(vs.get(),nullptr,0);ctx->PSSetShader(ps.get(),nullptr,0);
        ctx->UpdateSubresource(constants.get(),0,nullptr,&p,0,0);
        ID3D11Buffer* cb=constants.get();ctx->PSSetConstantBuffers(0,1,&cb);
        ID3D11ShaderResourceView* s=srv.get();ctx->PSSetShaderResources(0,1,&s);
        ID3D11SamplerState* ss=sampler.get();ctx->PSSetSamplers(0,1,&ss);
        ctx->RSSetState(raster.get());
        for(const auto& s:edges.surfaces){
            ctx->RSSetScissorRects(1,&s->rect);ctx->Draw(3,0);
        }
        // Read back only the four composed edge strips (not the desktop
        // capture or center), asynchronously. The color-key output is already
        // composited in the shader, so GDI performs no optical math.
        ctx->OMSetRenderTargets(0,nullptr,nullptr);
        for(size_t i=0;i<staging.size();++i){
            const auto& r=edges.surfaces[i]->rect;
            D3D11_BOX box{UINT(r.left),UINT(r.top),0,UINT(r.right),UINT(r.bottom),1};
            ctx->CopySubresourceRegion(staging[i].get(),0,0,0,0,output.get(),0,&box);
        }
        ctx->End(ready.get());ctx->Flush();pending=true;
    }
};
// Desktop Duplication is an alternate documented DXGI capture backend. Unlike
// Windows.Graphics.Capture it does not create a WGC capture outline. It still
// captures only the selected local primary display and honors OS-masked content.
struct DesktopDuplication {
    com_ptr<IDXGIOutputDuplication> capture;
    bool held=false,haveFrame=false;
    ~DesktopDuplication(){if(held&&capture)capture->ReleaseFrame();}
    void start(IDXGIOutput1* output,Renderer& renderer){
        HRESULT hr=output->DuplicateOutput(renderer.dev.get(),capture.put());
        if(FAILED(hr)){
            std::cerr<<"Desktop Duplication setup HRESULT: 0x"<<std::hex<<uint32_t(hr)<<std::dec<<"\n";
            throw std::runtime_error("Desktop Duplication unavailable. Retry with --capture wgc.");
        }
        DXGI_OUTDUPL_DESC desc{};capture->GetDesc(&desc);
        if(desc.Rotation!=DXGI_MODE_ROTATION_IDENTITY&&desc.Rotation!=DXGI_MODE_ROTATION_UNSPECIFIED)
            throw std::runtime_error("Rotated output not supported; use --capture wgc.");
        if(desc.ModeDesc.Width!=renderer.w||desc.ModeDesc.Height!=renderer.h||
           desc.ModeDesc.Format!=DXGI_FORMAT_B8G8R8A8_UNORM)
            throw std::runtime_error("Desktop Duplication format/size mismatch. Use --capture wgc.");
    }
    bool poll(Renderer& renderer){
        if(!capture)return false;
        // Hold the frame until next poll, then release before AcquireNextFrame.
        // A timeout is normal on an unchanged desktop.
        if(held){
            HRESULT hr=capture->ReleaseFrame();held=false;
            if(hr==DXGI_ERROR_ACCESS_LOST)throw std::runtime_error("Desktop Duplication lost access; restart lab.");
            check_hresult(hr);
        }
        DXGI_OUTDUPL_FRAME_INFO info{};
        com_ptr<IDXGIResource> resource;
        HRESULT hr=capture->AcquireNextFrame(0,&info,resource.put());
        if(hr==DXGI_ERROR_WAIT_TIMEOUT)return false;
        if(hr==DXGI_ERROR_ACCESS_LOST)throw std::runtime_error("Desktop Duplication lost access; restart lab.");
        check_hresult(hr);held=true;
        if(!haveFrame||info.LastPresentTime.QuadPart!=0){
            auto tex=resource.as<ID3D11Texture2D>();
            renderer.copy_texture(tex.get());haveFrame=true;return true;
        }
        return false;
    }
};
Energy simulated(float t){
    float phase=std::fmod(t*1.45f,1.f);
    float hit=std::pow(1-phase,5.f);
    return {.26f+.66f*hit,.45f+.28f*std::sin(t*2.3f),.24f+.65f*std::pow(std::max(0.f,std::sin(t*13)),12.f),hit};
}
void test(){
    auto v=compile("VS","vs_5_0"),p=compile("PS","ps_5_0");
    for(int band=0;band<3;++band){
        Channel c(48000);std::array<double,3> power{};
        float freq=std::array<float,3>{75,700,8000}[band];
        for(int i=0;i<48000;++i){float x=.4f*std::sin(2*PI*freq*i/48000);
            for(int j=0;j<3;++j){float y=c.bands[j].tick(x);if(i>4800)power[j]+=double(y)*y;}}
        for(int j=0;j<3;++j)if(j!=band&&power[band]<power[j]*4)throw std::runtime_error("Band separation test failed");
    }
    if(smooth(0,1,.05f,.02f,.2f)<=smooth(1,0,.05f,.02f,.2f))
        throw std::runtime_error("Envelope test failed");
    std::cout<<"PASS: both HLSL shaders compile; three frequency bands separate; envelopes respond.\n";
}
int run(const Options& o){
    ConsoleExit consoleExit;
    if(!o.preview&&!o.duplication&&!GraphicsCaptureSession::IsSupported())
        throw std::runtime_error("Windows Graphics Capture not supported. Try --capture duplication or --preview.");
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    HMONITOR monitor=MonitorFromPoint(POINT{0,0},MONITOR_DEFAULTTOPRIMARY);
    MONITORINFO mi{sizeof(mi)};if(!GetMonitorInfoW(monitor,&mi))winrt::throw_last_error();
    auto rect=mi.rcMonitor;unsigned w=rect.right-rect.left,h=rect.bottom-rect.top;
    if(o.preview){
        unsigned pw=std::min(1000u,w*8/10),ph=std::min(600u,h*8/10);
        rect.left+=(w-pw)/2;rect.top+=(h-ph)/2;w=pw;h=ph;
        rect.right=rect.left+w;rect.bottom=rect.top+h;
    }
    if(w<2*MAX_BAND+1||h<2*MAX_BAND+1)throw std::runtime_error("Display too small.");
    Window window;window.create(rect,o.preview);
    EdgeWindows edges;edges.create(rect,o.preview);
    DisplayAdapter display;
    if(!o.preview&&o.duplication)display=find_display_adapter(monitor);
    Renderer renderer;renderer.start(w,h,edges,display.adapter.get());
    DesktopDuplication duplication;
    GraphicsCaptureItem item{nullptr};
    Direct3D11CaptureFramePool pool{nullptr};
    GraphicsCaptureSession session{nullptr};
    winrt::event_token token{};
    auto closed=std::make_shared<std::atomic<bool>>(false);
    if(!o.preview){
    edges.exclude();
    if(o.duplication){
        duplication.start(display.output.get(),renderer);
    }else{
    auto interop=winrt::get_activation_factory<GraphicsCaptureItem,IGraphicsCaptureItemInterop>();
    check_hresult(interop->CreateForMonitor(monitor,winrt::guid_of<GraphicsCaptureItem>(),winrt::put_abi(item)));
    auto sz=item.Size();
    if(sz.Width!=int(w)||sz.Height!=int(h))throw std::runtime_error("Display capture size mismatch.");
    com_ptr<::IInspectable> inspect;
    check_hresult(CreateDirect3D11DeviceFromDXGIDevice(renderer.dxgi.get(),inspect.put()));
    auto device=inspect.as<Direct3D11::IDirect3DDevice>();
    pool=Direct3D11CaptureFramePool::CreateFreeThreaded(device,DirectXPixelFormat::B8G8R8A8UIntNormalized,2,sz);
    session=pool.CreateCaptureSession(item);
    // Do not capture the cursor: it remains rendered by Windows above the effect.
    session.IsCursorCaptureEnabled(false);
    token=item.Closed([closed](auto&&,auto&&){closed->store(true);});
    }
    }else renderer.pattern();
    Audio audio;bool audioOk=true;
    try{audio.start();}catch(...){audioOk=false;std::cerr<<"WASAPI unavailable. Use Ctrl+Alt+F11 for pulse mode.\n";}
    std::cout<<"Arco Refractive Harmonics | "<<w<<"x"<<h<<" | "<<o.fps<<" fps cap\n"
        <<window.exitLabel<<": exit | "<<window.pulseLabel<<": live/pulse | "<<window.hideLabel<<": hide/show\n"
        <<"Ctrl+C in the launching console also stops the lab.\n"
        <<(o.preview?"Recordable grid preview; no desktop capture.\n":"Primary display only. Native click-through edge surfaces; capture stays GPU-local.\n");
    if(!o.preview)std::cout<<"Capture backend: "<<(o.duplication?"DXGI Desktop Duplication":"Windows Graphics Capture")<<"\n";
    std::cout<<"Optical mode: "<<(o.clearGlass?"Clear glass (no added color)":"Spectral glass")<<"\n";
    pulseMode=o.pulse;if(session)session.StartCapture();
    auto start=Clock::now(),last=start;bool haveFrame=o.preview,checkedInput=false;
    float activation=0;BOOL motion=TRUE;SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION,0,&motion,0);
    while(running&&!closed->load()){
        auto begin=Clock::now();
        MSG msg;while(PeekMessageW(&msg,nullptr,0,0,PM_REMOVE)){
            if(msg.message==WM_QUIT)running=false;TranslateMessage(&msg);DispatchMessageW(&msg);
        }
        if(!running)break;
        Direct3D11CaptureFrame latest{nullptr};
        // Drain at most two frames; keep only newest.
        if(pool)for(int i=0;i<2;++i){auto f=pool.TryGetNextFrame();if(!f)break;if(latest)latest.Close();latest=std::move(f);}
        if(latest){renderer.copy(latest);latest.Close();haveFrame=true;}
        if(o.duplication&&!o.preview&&duplication.poll(renderer))haveFrame=true;
        if(!haveFrame&&begin-start>std::chrono::seconds(5))throw std::runtime_error("No desktop frames received.");
        // A static desktop may not issue frames. On activity, use newest texture.
        float dt=std::clamp(std::chrono::duration<float>(begin-last).count(),.001f,.1f);last=begin;
        float t=std::chrono::duration<float>(begin-start).count();
        Energy e{};
        if(audioOk){try{e=audio.read(dt);}catch(...){audioOk=false;std::cerr<<"Audio endpoint changed; restart for live mode.\n";}}
        if(pulseMode)e=simulated(t);
        activation=smooth(activation,visible?1.f:0.f,dt,.18f,.15f);
        if(haveFrame){
            Params p{float(w),float(h),t,o.depth,o.radius,o.strength,o.dispersion,activation,
                e.bass,e.mid,e.high,e.hit,motion?0.f:1.f,o.preview?1.f:0.f,o.clearGlass?1.f:0.f,0};
            bool presented=renderer.present(edges);
            if(presented&&visible&&!edges.shown)edges.show();
            if(presented&&edges.shown&&!checkedInput&&!o.preview&&activation>.15f){
                edges.verify_hit_test();checkedInput=true;
                std::cout<<"Click-through surface self-check passed.\n";
            }
            if(edges.shown&&!visible&&activation<.005f)edges.hide();
            renderer.draw(p,edges);
        }
        std::this_thread::sleep_until(begin+std::chrono::duration_cast<Clock::duration>(std::chrono::duration<double>(1.0/o.fps)));
    }
    edges.hide();if(item)item.Closed(token);if(session)session.Close();if(pool)pool.Close();
    return 0;
}
int main(int argc,char** argv){
    try{
        auto o=parse(argc,argv);
        if(o.selftest){test();return 0;}
        winrt::init_apartment(winrt::apartment_type::multi_threaded);
        return run(o);
    }catch(const winrt::hresult_error& e){
        std::cerr<<"Windows error 0x"<<std::hex<<static_cast<uint32_t>(e.code().value)<<": "<<winrt::to_string(e.message())<<"\n";return 1;
    }catch(const std::exception& e){std::cerr<<e.what()<<"\n";return 1;}
}
