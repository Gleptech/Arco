# Spectrum Flow (experimental)

Right-click the Arco tray icon and open **Ambient Awareness / Spectrum Flow**.
Enable the feature, choose 1–10 physical pixels, and choose pulse intensity
from 0–100% in 10% increments. Select **Visual style > Polar Echo** (default)
or **Rainbow** (the original 4-second gradient). Polar Echo also exposes a
**Gradient falloff** submenu (0–100% in 25% steps; default 75%).
The default is off, 1 px, 100%. Existing thickness and intensity are preserved
when upgrading; legacy settings without a style select Polar Echo. These settings
are separate from existing display profiles and persist in spectrum-flow.txt
beside settings.txt. The feature is independent of the existing camera/mic
Ambient Awareness switch, but follows each display's current radius and
Rounded corners enable state (including radius 0 while enabled).

Windows Global System Media Transport Controls (Windows 10 1809+) reports
whether any registered session is playing. The loopback thread captures only
the default multimedia render endpoint while a supported session is playing.
It uses RMS and low-frequency energy, not a microphone or stored recordings.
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

The gradient repeats every 4 seconds; entry is 600 ms and exit 450 ms,
including the last 120 ms of thickness collapse. Audio attack/release are
50/220 ms. The per-display narrow overlay is placed behind existing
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
- Check CPU/GPU usage and refresh rate on real monitors.

Unit tests cover the pure timing, envelope, colour seam and pixel geometry,
plus Polar Echo silence, onset gating, symmetric fades and premultiplied alpha.
The CI job builds and runs tests on Windows; audio/visual interaction still
requires a real Windows desktop and media session.
