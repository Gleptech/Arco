# Spectrum Flow / Ambient Breath (experimental)

Open Arco's main settings and choose **Spectrum Flow** in the Appearance
section. The tray also has a single **Open Spectrum Flow settings** shortcut.
The panel changes the live effect immediately, supports slider dragging and
keyboard adjustments, and persists changes when the adjustment is completed.

## Simple controls

- **Music response** enables render-endpoint audio capture and the selected
  reactive visual style. The default Polar Echo has six adaptive frequency bands
  underneath one responsiveness control. Classic Polar and Rainbow remain available.
- **Ambient Breath** enables a slow, soft field of illumination without music.
- **Writing glow** optionally enables or strengthens the ambient field during
  recent keyboard activity. It is deliberately independent of the idle toggle.
- **Audio responsiveness** controls the audio drive, independently of optical
  brightness. **Brightness** is capped below a fully opaque overlay.
- **Wave softness** changes both gradients and pulse width. **Corner emphasis**
  controls the strength of the pools of light at the turns.
- **Side extension** (0–100%) controls how far the current top-edge path continues
  down each side, with a soft terminal fade before the bottom corners.
- **Glow size** scales the inward gradient depth; **Breathing speed** changes the
  slow ambient cycle from about 12 seconds to 4 seconds.
- **Restore visual defaults** preserves the music/idle/writing enable switches,
  restoring the balanced visual controls (75% response, 62% brightness,
  65% softness, 75% corner emphasis, 35% side extension, glow size 3/10,
  40% breathing speed). Optional individual bands remain in the tray's
  Advanced audio response submenu.

All switches and controls are separate from the existing privacy indicator
and rounded corner configuration. Geometry uses the current physical radius
and enabled state of each display; a radius of zero remains valid.

## Soft dissolve and music response

One continuous normalized path starts at the top center and follows each
straight edge, quarter-circle and adjustable side extension. Narrow cached
DIB tiles share this path and never overlap. Coverage is a smooth inward
gradient clipped to the display's actual rounded shape; there is no hard
opaque stroke. The side tiles are created only when the extension reaches
below the top tile, and removed when unnecessary. Music and ambient modes use
the same geometry.

Polar Echo analyzes actual WASAPI RMS in six sixth-order frequency ranges:
20–60 Hz, 60–250 Hz, 250–500 Hz, 500 Hz–2 kHz, 2–4 kHz and 4–20 kHz.
Independent adaptive references preserve quiet musical detail. The
dominant wave wins with only a small amount of secondary-band blending,
reducing saturation. The palette keeps blue chroma even at high energy.
Narrower wave shapes and faster, audio-driven presence ripples preserve
dark gaps while retaining the bass pulse. The responsiveness and brightness
controls are independent. Sustained sound drives motion using delayed actual
energy; no fixed beat clock or stored recording is used.

Ambient Breath softly modulates the existing palette across the entire
top edge, curves and sides. The writing glow changes only its intensity,
not the configured radius or extension. Audio takes over smoothly when
music is audible, and quiet passages fade back to ambient if enabled.
The original 600 ms activation and 450 ms retraction remain.
Ambient-only raster updates are limited to about 30 Hz; normal music uses
the existing refresh-aware motion clock.

## Capture, privacy and compatibility

Windows Global System Media Transport Controls (Windows 10 1809+) reports
playback state; audio analysis captures only the default multimedia render
endpoint while a supported session plays. Unsupported players may not register
a media session; non-default endpoints may not pulse. Ambient Breath does not
require any audio worker when Music response is off. No microphone or audio
recording is used.

Writing glow is opt-in and is off by default, as is Ambient Breath.
Windows raw input reports keyboard activity to Arco only while writing glow
is enabled and the session is unlocked. Arco reads only the raw-input header
(device type), not virtual keys, scan codes, typed characters, text, application
contents or input sequences. It retains the latest activity timestamp in memory
only; it is not saved or transmitted. The effect fades after activity stops
(about 1.35 seconds plus smoothing). This is keyboard activity, not a text-entry
or application-context detector. Locking shuts down capture/registration and
clears light; disabling writing removes registration.

The settings file remains spectrum-flow.txt beside settings.txt. The earlier
three-band and six-band lines are preserved for backwards compatibility.
V2 custom values (including individual band settings and style) survive
upgrade; the new visual properties take their defaults. Old thickness values
become glow size, and pulse intensity becomes audio responsiveness. Idle and
writing modes remain disabled until explicitly enabled.

## Windows manual verification

- Exit existing Arco, build and launch the experimental branch.
- Open the Spectrum Flow button in the main Arco settings; enable Music response.
  Adjust responsiveness and brightness while music plays. Confirm the blue
  detail remains separated under strong bass; try quiet vocals and percussion.
- Enable Ambient Breath with music off. Adjust softness, side extension from
  0–100%, breathing speed, corner emphasis and glow size. Verify gradients are
  seamless across each corner and top/side tile boundary.
- Test with different radii, radius zero, differing per-display profiles,
  scaled desktops and multi-monitor placement. Verify no glow appears outside
  rounded masks, below the side fade, or on a disabled display.
- With Music response and Ambient Breath enabled, play/pause/resume; verify
  crossfades, including quiet music and complete silence.
- Enable Writing glow, type in another application, then stop; verify the glow
  settles and disabling the option stops keyboard activity registration.
- Test the settings panel with mouse and keyboard (Tab, arrows, Home/End),
  close/reopen, restore defaults, and restart Arco to verify persistence.
- Verify privacy dots, Secure Arrival, tray behavior, display hotplug,
  endpoint switching, lock/unlock and shutdown. Inspect CPU/GPU usage.

CI builds and tests Windows code, including signal discrimination, settings
migration, gradient geometry, tile continuity, highlight color protection and
silence behavior. Real desktop visual quality, actual input behavior, and
performance remain manual Windows checks.
