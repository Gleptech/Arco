# Harmonic Intelligence on Windows — experimental Mac-source port

This branch starts from Windows Spectrum Flow commit 04d9c70 and the
user-provided Arco-Mac-Source.zip, especially HarmonicAscent.swift and
HarmonicAudio.swift. No main/public branch changes. The previously approved
Ambient Breath, Writing glow, rounded corners, and privacy features remain.
The music response now has exactly one exposed style: Harmonic Intelligence.

## Run
```powershell
cd C:\Development\Arco-Spectrum
Get-Process arco -ErrorAction SilentlyContinue | Stop-Process -Force
git fetch origin
git switch labs/harmonic-windows
git pull --ff-only
cargo test --locked
cargo build --locked --release
.\target\release\arco.exe
```

Right-click Arco in the notification area and select Spectrum Flow > Harmonic
Intelligence to toggle music response. Open Spectrum Flow settings to
calibrate it. Ambient Breath and Writing glow remain independent. Ascent,
Rainbow and Polar music choices and their inactive six-band menu are no
longer exposed on this experimental branch; earlier code remains in history.

## Approved calibration
New installations and Restore visual defaults use the user's selected values:
bottom placement, 0 logical px inset, 5 logical px bloom, 44% intensity,
Expressive personality, 45% responsiveness, 22% maximum side reach,
70% Silk diffusion, 100% Edge dissolve, Both bass travel, and bass activation
wave enabled. Existing saved calibration and audio enablement survive; the
only forced migrations are the Intelligence style and bottom placement.
New installations still require explicit audio enablement.

## Instant awakening and bass energy
The selected Instant motion reveals in 250 ms and finishes dissolving in
450 ms total. It does not restart for bass hits. After the startup sweep, real
adaptive bass onsets generate a concentrated center impact and two outward
crests. At full responsiveness/power, the crests cross the reachable contour
in about 420 ms; quieter hits travel more gently (up to 640 ms). Each impulse
broadens and loses brightness as it expands, with a 200 ms dissipating tail.
Silk diffusion controls the crest's broadening. Bass travel can be Both,
Across, or Sides; Both launches from bottom center. Combined peaks are
bounded instead of summed, and the steady visualizer remains underneath.
The optional bass activation toggle restores the earlier broad bass bounce
when off. Windows reduced motion suppresses traveling transients.

## Continuous corner dissolve
The rectangular backing surfaces are disjoint, using the same inward feather
for the bottom and adjacent sides. The new shared longitudinal taper applies
to steady light, startup bloom and bass crests. At very low side reach, the
rounded corner still completes; a short translucent feather fades past the
bright-core extent rather than cutting abruptly across the curve. At 0% the
bright line does not extend up the straight side. The maximum side reach
controls the core's length, not a hard clipping rectangle.

## Setup
The original first-run marker is respected, so this update does not reopen
completed onboarding. Open Spectrum Flow > Harmonic setup at any time.
The setup is now a single-style bottom-edge introduction, with an isolated
visual-only simulated bass preview and calibration for intensity, bloom,
side reach and dissolve. Finish applies the draft; Skip and close leave the
existing calibration. All remaining controls are in Spectrum Flow settings.

Mac Core Audio is replaced by WASAPI default-render-endpoint loopback. Audio
analysis is local; no PCM is retained, stored, transmitted, or replayed.
Lock and sleep clear the visual state. Ambient Breath/typing resume when
music winds down. Tests cover real onset detection, instant reveal, bass
energy expansion, low-reach continuous alpha, geometry at multiple DPI
scales, and settings migration. The actual monitor appearance and behavior
still require PC testing.
