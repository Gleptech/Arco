# Arco for macOS · 0.2.1 experimental

A native Swift/AppKit port of Arco's adjustable display rounding with opt-in Harmonic Ascent system-audio lighting. This lab is separate from the Windows Rust utility; no Windows sources, releases or settings have been changed.

## Requirements

- macOS 13 or later (Apple silicon and Intel) for rounding; macOS 14.2 or later for Harmonic Ascent.
- Full Xcode, selected as the active developer directory; Git.
- No Homebrew, Rust, paid developer account, Accessibility, microphone or screen-video capture is needed. Harmonic Ascent requires macOS system-audio capture permission. The local Xcode build is ad hoc signed, not a notarized distribution.

## Build and run

From Terminal:

    mkdir -p ~/Development
    git clone --branch labs/macos --single-branch https://github.com/Gleptech/Arco.git ~/Development/Arco-Mac
    cd ~/Development/Arco-Mac/macos
    bash build.sh --run

For an existing clone, quit Arco via its menu first and run:

    cd ~/Development/Arco-Mac
    git pull --ff-only
    cd macos
    bash build.sh --run

The script builds Release, verifies the local code signature, runs geometry, preference, band separation, and pulse travel self-tests, and launches Arco. If an existing Arco instance is running, quit it from its menu bar icon before launching the rebuilt version.

Open the Xcode project instead with:

    open ArcoMac.xcodeproj

Select the ArcoMac scheme and My Mac, then Run. For a direct build, use:

    xcodebuild -project ArcoMac.xcodeproj -scheme ArcoMac -configuration Release -destination 'platform=macOS' -derivedDataPath .build CODE_SIGN_IDENTITY=- CODE_SIGNING_REQUIRED=NO build

The app is at `.build/Build/Products/Release/Arco.app`. Run `--self-test` against its `Contents/MacOS/Arco` executable to repeat the checks.

If Xcode is installed but `xcodebuild` reports that only command-line tools are selected, choose the full Xcode installation in Xcode > Settings > Locations > Command Line Tools. No global developer-directory change is required if you set `DEVELOPER_DIR` for that Terminal session.

## Calibration

- The menu bar icon opens Settings, enables/disables rounding, and quits.
- On first launch, Settings opens automatically.
- Default: **17 logical points on the bottom, 0 on the top**. On a Retina 2x screen, 17 points are 34 backing pixels.
- Adjust top and bottom independently from 0–64 points; `0` leaves a corner untouched.
- Disable external displays if you only want rounding on the built-in display.
- Changes save automatically. Reset radii returns to 0/17 without changing the enabled or external display switches.
- Quitting Arco removes all its overlays immediately.

## Harmonic Ascent (experimental)

1. In the Arco menu, enable **Harmonic Ascent**, then choose **Harmonic Settings…** (or the Harmonic tab in Settings). Accept macOS system-audio capture permission if prompted.
2. Play audio in Apple Music, a browser or another app. Watch the status in Settings: **Live · system audio** confirms non-silent audio samples are being received.
3. Tune the effect live: choose **Bottom** or **Top** position, adjust **Edge inset** from 0–12 logical points, and **Bloom width** from 2–12 points. The default look is 2 pt inset and 7 pt bloom, with increased contrast and a 40% initial intensity for new settings. Existing saved intensity is preserved. Try 45–55% if it is still too faint.
4. To recover the original thin edge, choose Bottom, 0 pt inset, and 3 pt bloom. Reset placement restores the updated defaults.

- Monochrome white only, with no change to the black rounding masks.
- With Bottom selected, bass transients travel upward along both vertical sides; with Top selected the motion is mirrored downward. Quiet transients travel partway and strong transients approach the opposite end, fading before its corners. The horizontal center remains untouched.
- Midrange and treble remain localized around the chosen corners, including a short dissolving horizontal tail. No constant white glow.
- The straight side panels and soft curved strokes are bounded by the chosen 2–12 pt bloom width. Inset moves the light inward symmetrically without changing the black corner masks. A continuous side alpha mask and layered curve falloff keep the edges soft, not a hard border. At maximum width and inset, the effect occupies at most the outer 24 pt on the straight sides.
- The top position on a built-in display follows the calibrated lower radius if the top mask is disabled; exact factory curvature still needs visual calibration.
- Respects reduced-motion settings (stationary lower-corner response instead of traveling pulses).
- Uses a private, unmuted Core Audio process tap of the system mix, including nonmusic sounds. No microphone input, files, retained PCM, display capture or network transfer. The analyzer retains only scalar envelopes and filter state. The real playback device is not reassigned or muted.
- Enablement is session-only for privacy; intensity, position, inset, and bloom persist. Turning off or quitting releases the private device and tap. Sleep releases the tap; wake restarts it if explicitly enabled for the current run.
- If audio permissions or protected playback prevent access, the animation stays dark. Check System Settings > Privacy & Security > Screen & System Audio Recording (or System Audio Recording), and toggle Harmonic Ascent off/on. If necessary, quit and reopen after granting permission. Verify protected Apple Music tracks and headphone/output changes on the actual Mac; system audio can vary by source and OS.

## Rendering

A tiny non-key, click-through panel is used for each enabled corner on each selected display. AppKit draws an anti-aliased quarter-circle mask at the display's own backing scale. Screen frames, rather than work areas, keep the masks at physical display edges. Existing panels are resized/reused while sliders move. Display and Space notifications reconcile the overlays. While Harmonic Ascent is disabled there is no render timer, polling loop, audio capture or display capture.

The native curve is an approximation, not a known factory corner-radius measurement. The user should calibrate the built-in display by eye. Full-screen behavior, Stage Manager, multiple monitors, sleep/wake, and macOS changes need hardware verification.

## Hardware checklist

1. Inspect the lower-left and lower-right curves at 17 pt and compare them with the physical top corners. Adjust as necessary.
2. Turn the overlay off and on; check that an underlying window or desktop remains clickable through a corner.
3. Try a native full-screen app and switch Spaces. The overlay should remain visible without stealing focus. If an app or system surface outranks it, record the behavior; this is not a system modification.
4. Move the Dock, change desktop resolution, sleep/wake, and attach/detach an external display. Check alignment.
5. Quit and reopen, ensuring settings persist and only one icon appears.
6. Observe idle CPU and memory in Activity Monitor. The 60 Hz visual update and analysis run only with Harmonic Ascent enabled; silent edges hide and there is no animation when disabled. Exact usage must be measured on hardware.
7. Enable the visualizer, grant audio permission, and test Apple Music, a browser, headphones and a different output. Confirm audio continues normally; verify strong bass travels along both sides and mids/treble remain at the selected corners. Move between Top and Bottom, adjust inset and bloom during playback, and verify the live change without restarting. Silence should fade to darkness.
8. Turn the visualizer off and verify the system-audio indicator disappears, without changing corner rounding.

## Scope

This preview adds Harmonic Ascent to corner rounding. Spectrum Flow, Ambient Awareness, Privacy Fusion, animated radius guides, and login startup remain future macOS work.

MIT licensed, using the repository's existing license.
