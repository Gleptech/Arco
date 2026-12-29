# Arco · Refractive Harmonics

A deliberately separate, native Windows GPU prototype based on the latest
Harmonics bass-explosion experiment. It does **not** modify the Rust executable,
Arco settings, or the public release.

## Try the portal

Windows 11 (or Windows 10 2004+), current Windows SDK/C++ Build Tools, and a
D3D11 GPU are required. Start in the repository root with PowerShell:

```powershell
.\labs\refractive-harmonics\build.cmd
if ($LASTEXITCODE -ne 0) { throw "Portal build failed" }
Get-Process arco -ErrorAction SilentlyContinue | Stop-Process
.\labs\refractive-harmonics\out\arco-portal.exe
```

Play music through the default output device. Put a textured wallpaper or a
browser/document with visible lines near the screen edge; move it slowly and
watch the glass bend the *real* pixels. The default is 23 px glass depth, a
26 px corner radius, and a 60 fps target. The center is not composited. Input should pass through every visible edge.

- **Ctrl+Alt+F9**: exit (if occupied, the app tries alternative shortcuts and prints the one it registered).
- **Ctrl+Alt+F11**: toggle actual output-audio response / simulated pulses.
- **Ctrl+Alt+F10**: hide or show the overlay (useful if an edge blocks input).
- In the launching console, Ctrl+C requests a graceful exit; Task Manager can also terminate the process. The console prints the actual registered shortcuts.

Optional more expressive lens:
```powershell
.\labs\refractive-harmonics\out\arco-portal.exe --depth 34 --radius 32 --strength 1 --dispersion 0.8
```

To record/test without capturing a real desktop:
```powershell
.\labs\refractive-harmonics\out\arco-portal.exe --preview --pulse --depth 34
```
This displays a smaller procedural grid; the same shader refracts the grid at
its perimeter. Live system audio also works with `--preview` alone.
`--fps 30` caps rendering for an older GPU; `--fps 120` or `--fps 144`
requests higher rates subject to the display and compositor.

## Optical modes

Clear glass is now the default. It uses a curved cross-section, approximate
Snell-law refraction (nominal IOR 1.50), Schlick Fresnel reflections, and very
subtle neutral glare. It preserves the actual colors of the desktop without
injecting generated hues or independently shifting RGB channels. The bass still
flexes the lens; mids alter the surface and highs affect restrained highlights.

```powershell
.\labs\refractive-harmonics\out\arco-portal.exe --capture duplication --glass clear --depth 34 --radius 32 --strength 0.95
```

To restore the previous colorful optical shader exactly, choose
`--glass spectral --dispersion 0.7`. Dispersion is only used by spectral mode.
Neither mode is a full ray-traced simulation; both use a local GPU sample of the
desktop and a physically inspired surface model.

## Alternate capture backend

Windows Graphics Capture draws a system capture indicator. To test the same
portal with the normal DXGI Desktop Duplication capture API instead:

```powershell
.\labs\refractive-harmonics\out\arco-portal.exe --capture duplication --depth 30 --radius 32 --strength 0.9 --dispersion 0.7
```

The duplication path selects the graphics adapter associated with the primary
monitor, polls frames without blocking, and requires the same verified overlay
capture exclusion before capture begins. The existing WGC path remains the
default; explicitly select it with `--capture wgc`. Some display/GPU modes may
not support duplication or may mask excluded content differently; if feedback,
black artifacts or capture errors occur, exit and use WGC. Protected content
remains masked by the OS. No borderless WGC permission is requested.

## Pipeline

Windows Graphics Capture or DXGI Desktop Duplication → GPU texture → HLSL rounded edge signed-distance
mask → GPU-flattened color-keyed edge strips → native layered windows.
The four visible windows use WS_EX_LAYERED + WS_EX_TRANSPARENT for OS-level
mouse pass-through, including the corners and taskbar. The GPU shader still
composes the optical distortion; only the rendered narrow strips are read back
asynchronously for Windows presentation. No full-screen readback, mouse hooks,
or input forwarding.
WASAPI loopback computes independent 30–180 Hz, 180–2500 Hz and 2500–12000 Hz
envelopes; bass affects optical displacement and depth, mids affect the surface
undulation, highs control channel split and traveling specular accents.
The glass has exact zero alpha past its bounded edge mask, not a full-screen tint.
No captured frames, composed output pixels or audio samples are saved or transmitted. The cursor is
excluded from the capture. No microphone is opened.

## Lab limitations

- One primary SDR display only. No HDR calibration, no exclusive-fullscreen
  support, no automatic monitor/device changes; exit and restart on changes.
- The live overlay is explicitly excluded from screen capture to prevent
  recursive refraction. OBS display capture may therefore omit it. The
  recordable grid preview is the alternative.
- WGC may show its own capture indicator/border. It is not hidden by this lab.
  Optional DXGI capture does not invoke WGC's indicator. Actual appearance must be tested.
- The four native layered windows are explicitly click-through. There is no center
  window. The lab checks the actual hit test after rendering and hides itself on
  detected failure. Hardware mouse/drag testing remains necessary. The flattened
  edge composite adds a small presentation latency, which may affect rapid desktop motion.
- If capture exclusion is rejected, the lab exits before starting capture.
  If you see recursive visuals, use the exit shortcut and report them.
- Self-test compiles both HLSL shader stages and checks three-band filter
  isolation and envelope response; it does not claim to validate visual
  compositing, real hardware latency, GPU load, or the capture exclusion on
  the user's Windows machine.
