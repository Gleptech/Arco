# Harmonic on Windows — experimental Mac-source port

Based on the user-provided Arco-Mac-Source.zip, especially HarmonicAscent.swift and
HarmonicAudio.swift. This branch starts from Windows Spectrum Flow commit 04d9c70.
No main/public branch changes. Existing Polar Echo, Classic Polar, Rainbow, Ambient
Breath, Writing glow, per-display rounded corners, and privacy features remain.
 
## Run
```powershell
cd C:\Development\Arco-Spectrum
git fetch origin
git switch --track origin/labs/harmonic-windows
cargo test --locked
cargo build --locked --release
Get-Process arco -ErrorAction SilentlyContinue | Stop-Process -Force
.\target\release\arco.exe
```

Right-click Arco in the notification area, Spectrum Flow > Harmonic Intelligence
or Harmonic Ascent. The shortcuts select the mode and enable music response.
Open Spectrum Flow settings to change visual style, placement and parameters.
Existing saved style is preserved; a new config starts with Intelligence selected,
but the audio feature is disabled until explicitly enabled.

Source defaults transferred from Mac: bottom placement, 2 logical px inset, 7
logical px bloom, 40% intensity, Adaptive profile, 45% responsiveness, 75% side
reach, 65% diffusion, Both bass travel. Top is selectable. The existing Windows
corner radius is reused per monitor; Windows DPI determines scaling. The Mac
source stores different top/bottom radii; Windows has one radius per display.
 
Intelligence copies the source's current-audio swell, color phase, onset bounce,
1.6 s quadratic activation front, 2.2 s inward bloom/echo, 200 ms activation and
600 ms release time constants. Ascent copies the white, genuine bass-onset pulse
fields and side/across modes. No fabricated rhythm. The user's archive actually
evaluates a symmetrical signed-distance field for the activation, rather than an
independent right-to-left sweep. The port follows the code, not older descriptions.

Mac Core Audio is replaced by WASAPI default-render-endpoint loopback; the Mac
modes gate on non-silent fresh PCM, rather than Windows media-session metadata.
Other Windows modes keep the original media-session detection. No PCM is retained,
stored, transmitted, or replayed. Old six-band controls are for the original modes.
Windows settings preserve audio enablement across launches (as previously); Mac
audio enablement is session-only. Disable Music response to release capture.
Lock and sleep clear the visual state; Windows animation accessibility setting
disables transient travel. Ambient Breath/typing resume when Mac music winds down.

Tests cover filter separation, authentic bass onset detection, geometry joins,
activation/release, premultiplied alpha, and saved options migration. CI runs the
Windows tests and release build. Actual frame appearance, audio-device transitions,
DPI, multi-monitor, fullscreen and overlay latency need visual testing on a PC.

## Bass activation wave
Harmonic Intelligence now reuses its startup crest and soft trailing echo for
real adaptive bass onsets after the initial activation. A short 750–1020 ms
accelerating contour sweep follows each hit, with a 180 ms release tail. Stronger
hits brighten and move the crest faster. The existing maximum side reach bounds
travel; responsiveness and personality scale the intensity. Multiple waves use
a maximum rather than adding white light. Only the moving crest gets the inward
feather, and the steady music visualizer is never reset. Windows reduced motion
disables the traveling crest. Open Spectrum Flow > Bass activation wave
(Intelligence) to toggle it independently; off restores the original broad bass
bounce. Existing saved settings enable this new option by default.

## Harmonic setup and continuous edge dissolve
On the first foreground launch after this update, the three-step native setup
opens automatically. It can always be reopened from the tray's Spectrum Flow
> Harmonic setup. Choose a style, tune position/intensity/bloom/edge dissolve,
replay the startup animation in a live visual-only preview, and choose whether
to enable system-audio response and bass activation. Preview uses simulated
scalar energy; it does not play sound or open a capture session. Finish applies
the draft; Skip keeps existing preferences; closing the window allows setup on
the next foreground launch. Hidden startup does not interrupt the desktop.
Ambient and writing settings and the previous motion calibration are preserved.
The first-run completion marker is separate from the Spectrum settings file.

Harmonic's five overlapping backing surfaces are replaced by three disjoint
surfaces whose support includes the complete feather, independent of corner
radius and DPI. The underlying contour blends across deep corner joins rather
than abruptly switching side/anchor coordinates. The glow has a smooth,
zero-alpha inward tail and a soft longitudinal exit. Edge dissolve is an
independent 0–100% control (default 75%) in setup and Spectrum Flow settings;
Silk diffusion retains its earlier meaning and existing calibration. Music
analysis, bass onset timing, startup timing, crest travel, responsiveness,
placement and profile settings are unchanged. Existing settings files migrate
without a reset. Geometry tests check non-overlap, backing-pixel coverage,
smooth corner joins and feather termination.

## Perimeter awakening and side settle

The original 1.6 s quadratic awakening is retained at its original travel
rate along the old path. Rather than disappearing at the far-side margin,
the two mirrored crests continue around the adjacent corners, up the sides,
around the opposite corners, and meet in one soft glow at the opposite
center. Bottom remains the origin when Bottom is selected; Top mirrors the
same behavior. On a typical widescreen display the fronts meet at about
two seconds; the full-perimeter bloom dissolves during a further 600 ms.
There is no extra permanent top lighting or double-composited center.

During the awakening, the broad music glow temporarily rises to the physical
center of each side. When the perimeter bloom has finished, a wider feather
eases downward over six seconds to the user's exact stored Maximum side
reach. Preferences already higher than the midpoint are never shortened.
The stored setting is not modified. Bass onset wave timing, responsiveness,
colors, profile, and the bass crest's configured travel range are unchanged.
After settling, the original steady rendering resumes. Reduced Motion
bypasses the wraparound and temporary side extension. Onboarding's isolated
visual preview uses the same kernel, including the new perimeter.
Four disjoint backing rectangles cover the full rounded contour; unused
opposite bands are hidden when no light remains. Tests check continuous
midpoint geometry, a shared opposite-center crest, smooth retraction to
22% and the absence of permanent opposite-edge light.

## Bass hit threshold and slower side dissolve

The separate Bass hit threshold control is live and defaults to 60%. It
qualifies discrete bass events from the real 30–180 Hz analysis, combining
low-band energy relative to overall and higher-band energy with a distinct
new rise. Near-silent bass leakage and ordinary fluctuations do not count.
A detector rearms after a meaningful trough (or a substantially stronger
attack) and separates hits by at least 220 ms. The threshold is independent
of the steady adaptive RMS response and the Responsiveness setting: higher
threshold means fewer visible discrete crests, not a weaker continuous glow.
Each event is consumed only once; changing the slider never replays a stale
onset. Accepted bass crests retain their previous duration, easing and
impact shaping. Existing saved settings retain every other value and gain a
60% threshold automatically. The simulated onboarding preview also uses the
qualified event channel.

The Perimeter Awakening travel and top-center dissolve retain their original
timing. Only the temporary midpoint-to-preference settling interval is doubled
from 3 to 6 seconds, following the same gradual easing and preserving the
saved Maximum side reach.

## Sustained energy and independent mid/high motion

Harmonic Intelligence can temporarily lift the steady trace toward each side
midpoint when three qualified bass events occur within two seconds, or
sustained loudness charges the energy gate (raw RMS >= 0.14, roughly -17 dBFS,
for about 650 ms; gaps discharge it). Continued qualified hits sustain the
lift. The independent eased lift takes 1.35 s; it dissolves back over six
seconds once the rhythm or loudness subsides. The extra side trace has at most
40% of the normal trace opacity before the soft tip taper and does not carry
the bright crest, startup bloom or new mid/high accents. It cannot shorten a
saved reach above the midpoint, change saved preferences, or illuminate the
opposite edge. Reduced Motion disables this automatic extension.

The existing 180–2500 Hz mid band and 2500–12000 Hz treble band now also have
independent real onset channels. Each uses its own energy floor, band share,
rise, slow baseline, trough/rearm and minimum event interval. Repeated
vocal-range changes produce broad, slow silk swells; repeated hi-hat-range
changes produce finer, short inward shimmers near the corners. These are
frequency-based responses, not source separation or instrument recognition.
They are independently timed, bounded in brightness, and fade inside the
saved reach. They do not create bass events or bypass the Bass hit threshold.
The original bass crest and full-perimeter awakening retain their speeds,
colors and geometry. Other visual modes and saved settings are unchanged.
The onboarding visual-only simulation demonstrates the same three bands.

## Continuous bass overflow and silk shoulder

The screen recording shows the wider side bloom terminating at a nearly
horizontal seam while a thin edge remains visible above it. Harmonic
Intelligence now blends its normal longitudinal falloff into a longer,
low-opacity shoulder on the same contour. Maximum side reach remains the
nominal steady brightness boundary, not an abrupt clipping plane. The
residual steady feather is capped at 18% of the normal trace before its
taper, including at very small reach preferences.

An accepted bass onset retains the original quadratic front and its
750–1020 ms travel to the nominal reach. The same front continues for
420 ms into a strength-scaled outer shoulder toward the side midpoint
(or a small additional feather if the preference already exceeds that
point). The level beyond the saved reach is at most 34% of the crest
before taper and temporal release. The contour and its temporal tail
dissolve continuously, overlap by maximum, and cannot activate the
opposite edge. There is no second discrete event, no threshold change
and no change to the full-screen awakening, independent mids/highs,
six-second sustained energy settle, or saved settings. Reduced Motion
and the Bass activation wave option retain their existing behavior.

## Color saturation

Spectrum Flow's Harmonic controls now feature a live Saturation slider from
0–200%. Zero produces a neutral grayscale glow; 100% retains the exact original
palette and is the migration/reset default; higher values increase chroma with
gamut clamping. The slider affects every Harmonic palette render, including
the startup, bass and steady states, without changing the opacity envelope,
intensity, geometry, movement or audio detection. The value is saved as an
optional trailing field; existing configurations preserve all prior settings.

## Expressive accents and variable awakening

Intelligence now recognizes smaller genuine changes in its mid and treble
bands, with independent shorter rearm intervals and spectral floors. Vocal
swells are wider and last up to 1.04 s; high-frequency shimmers last up to
460 ms, with a delicate local echo. The per-band maxima have stronger
brightness headroom and their own bounded feather bloom, rather than
adding multiple white flashes. Sustained notes cannot fabricate bass hits.
The bass threshold, bass crest timing and side-overflow calibration remain.

Successive non-reduced Intelligence activations cycle through the original
full-perimeter awakening, a midpoint rise and a higher side sweep. Each
retains the original quadratic contour travel speed; the two shorter
variants dissolve at their own endpoint without lighting the opposite edge.
The broad steady glow still settles toward the saved side reach over six
seconds. The live renderer and onboarding replay preserve the next variant
when their visual state resets. The first activation in a fresh process
retains the original full-perimeter sweep. No settings are reset or added.

## Rare Resonance Surge

Exceptional bass impacts trigger the original Secure Arrival rainbow around the
entire rounded perimeter. Windows unlock continues to launch the same effect;
the manual Secure Arrival preview remains available as well. This uses a strict second-stage detector, not
a timer or normalized bass amplitude alone: the genuine bass onset is
followed by a roughly 75 ms peak probe. Its measured bass must dominate
the band mix, exceed the recent decaying peak by 23%, the typical onset
peak by 55%, and the pre-hit baseline by 70%. A three-second audio warmup,
minimum absolute energy and stronger onset confidence reject quiet leakage,
ordinary repeated kicks and vocal/high-frequency peaks.

The visual gate respects Bass hit threshold, Bass activation wave, and
Reduced Motion, and enforces at least 14 seconds between explosions. The
original 1.8-second spectrum envelope, clockwise 0.35-turn rotation, rounded
edge profile and palette are shared by manual preview and music rendering.
The music path composites only cached perimeter pixels into the existing
Harmonic tiles; no extra full-screen overlay or timer is created. Ordinary
bass, mid/high, startup and steady-state behavior are unchanged. The
onboarding preview also demonstrates the effect.

## Corner-origin beat-drop exception

A separate contextual gate detects a bass-light musical section of at least
1.15 seconds (not silence) followed by a genuinely strong, bass-dominant
onset. It also checks warmup, onset confidence, absolute bass, contrast to
the pre-hit bass baseline and recent/typical peaks, and a 12-second cooldown.
This is an audio-energy heuristic, not semantic beat-drop recognition.

When the event passes the existing Bass hit threshold, that hit's normal
center-origin crest is replaced by a corner-origin expansion. Both selected
edge corners launch toward the edge center and up the sides, with a softened
side overflow. Top/bottom placement mirrors the same geometry. The corner
crest takes 1.18 s to travel plus a 420 ms release; no startup reset occurs.
A particularly powerful confirmed drop (confidence and impact at least 0.78,
respecting the configured threshold and 14-second cooldown) instead triggers
the full-perimeter Secure Arrival spectrum. Other accepted bass hits keep their
approved center-out motion. Bass activation wave and Reduce
Motion retain their behavior. Onboarding demonstrates the exception visually.

## Counterflow bass response

Harmonic Intelligence's ordinary qualified bass impacts now create independent
inward and outward currents on a single signed contour. They alternate direction
on real hits and bias strength from stereo balance. Overlap uses existing bounded
headroom and soft side reach; the signed contour meets continuously at the anchor
center. Startup, Secure Arrival on unlock, rare full-border explosions, and
mid/high accents remain independent. The full-border palette is cyclic and a
regression checks adjacent pixels at bottom center and the angular wrap seam.
