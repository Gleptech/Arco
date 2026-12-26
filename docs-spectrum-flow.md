# Spectrum Flow (experimental)

Right-click the Arco tray icon and open **Ambient Awareness / Spectrum Flow**.
Enable the feature, choose 1–10 physical pixels, and choose pulse intensity
from 0–100% in 10% increments. Select **Visual style > Polar Echo - Corner Resonance** (default),
**Polar Echo (Classic)**, or **Rainbow** (the original 4-second gradient). Both Polar styles expose a
**Gradient falloff** submenu (0–100% in 25% steps; default 75%).
The default is off, 1 px, 100%. Existing thickness and intensity are preserved
when upgrading; legacy Polar settings select Corner Resonance (saved Rainbow stays Rainbow). These settings
are separate from existing display profiles and persist in spectrum-flow.txt
beside settings.txt. The feature is independent of the existing camera/mic
Ambient Awareness switch, but follows each display's current radius and
Rounded corners enable state (including radius 0 while enabled).

Windows Global System Media Transport Controls (Windows 10 1809+) reports
whether any registered session is playing. The loopback thread captures only
the default multimedia render endpoint while a supported session is playing.
It uses RMS and a six-band filter bank, not a microphone or stored recordings.
No arbitrary sound starts the effect by itself. Unsupported players may
not register a media session; when the API is unavailable the feature stays
hidden. Audio routed to non-default endpoints may not pulse. If loopback
fails, Rainbow keeps moving with reduced intensity; Polar Echo emits no new
echoes until audio energy returns.

## Polar Echo
- Real render-endpoint audio onsets drive the lights; there is no fixed BPM
  or synthetic beat timer. A fast/slow adaptive energy detector rejects
  steady tones and brief gaps in packet delivery.
- Three overlapping, mirrored echo layers travel from the top center to
  the configured curved corners. Stronger onsets produce brighter,
  faster lights. Each light has a white core, icy-blue shoulders and
  a transparent falloff on both ends, with no permanent baseline.
- Thickness remains fixed at the chosen setting except during the existing
  transport entry/retraction. The falloff changes the echo length, not
  screen curvature or stroke thickness.
- At pulse intensity 0%, Polar Echo is intentionally invisible; quiet passages
  can become fully transparent. Rainbow is still available for continuous motion.
- Playback-state and capture-device limitations are the same as Rainbow.
  The detector is energy-based, not a guaranteed musical beat tracker.

## Polar Echo - Corner Resonance / Audio Engine 2

- Six independent sixth-order frequency-selective filters analyze the actual
  render-endpoint signal. Sub-bass (20–60 Hz) and bass (60–250 Hz) preserve
  broad primary pulses. Low mids (250–500 Hz) produce rolling secondary
  waves; mids (500 Hz–2 kHz) follow voice and instruments; presence (2–4 kHz)
  and treble (4–20 kHz) add smaller, quicker highlights.
- Per-band adaptive RMS normalization and a quiet-signal gate prevent the
  loudest bass from controlling all the other response. The audio gains are
  applied once at rendering, with independent control over each band.
- Transient echoes still travel from the center into the corners. Sustained
  sound drives a second layer with time-delayed audio envelopes and smooth,
  band-specific wave motion. It fades to transparency during silence and
  does not manufacture repeating beat events without audio onsets.
- A separate soft-knee mix reserves contrast for vocal and treble details
  when the bass pulses are strong, retaining the original icy Polar palette.
- **Audio response** now offers six 0–100% controls in 5% increments, plus
  **Reset to balanced response** (80/80/85/90/80/75 percent, low to high).
  Legacy custom bass/midrange/treble values are copied into the corresponding
  frequency pairs; unchanged legacy defaults migrate to the balanced preset.
  The legacy three setting lines remain readable by earlier builds.
- **Corner emphasis** (default 80%, adjustable in 10% steps) briefly pools
  real arriving energy at the rounded corner midpoint. No permanent outline
  is visible, and no corner boost is applied if the radius is zero.
- Gradient falloff, the existing 1–10 px thickness, transport timings,
  multi-monitor behavior and Classic Polar/Rainbow styles are unchanged.
- During silence the energy history fades out. Pausing still starts the
  original 450 ms overlay retraction.

The gradient repeats every 4 seconds; entry is 600 ms and exit 450 ms,
including the last 120 ms of thickness collapse. Rainbow retains its 50/220 ms envelope; the revised Corner mode uses
frequency-specific attacks of 14–45 ms and releases of 110–240 ms, in
addition to the transient echo timing. The per-display narrow overlay is placed behind existing
privacy/corner overlays and shares Arco's refresh-aware motion clock.
The capture worker shuts down when disabled or the screen locks. There is a
brief polling delay (typically under 250 ms) in transport-state detection.

## Windows manual verification

- Exit an existing Arco instance, then build and launch this branch.
- Enable Spectrum Flow; start Spotify or a browser media session, pause,
  resume midway through the retraction, and stop. Verify no abrupt jumps.
- Change thickness 1 through 10 px, intensity 0 through 100%, radius 0
  through the maximum and per-display radius. Check geometry and colour seam.
- Verify privacy dots, Secure Arrival, tray behaviour, display hotplug,
  device switching, lock/unlock and shutdown. Confirm no microphone capture
  and no Spectrum Flow motion/capture when disabled.
- Use music with a quiet vocal or cymbal over a strong bass line; switch each
  Audio response band between 0% and 100% and verify a visible independent
  change. Try acoustic music and sustained instruments, and verify silence
  and pause/restart. Reset to balanced response for the recommended starting mix.
- Check CPU/GPU usage and refresh rate on real monitors.

Unit tests cover the pure timing, envelope, colour seam and pixel geometry,
plus Polar Echo silence, onset gating, symmetric fades and premultiplied alpha.
Six-band tests check tone discrimination at common sample rates, quiet detail
in mixed energy, gain controls, sustained movement, silence and companded signal precision.
The CI job builds and runs tests on Windows; audio/visual interaction still
requires a real Windows desktop and media session.
