# Arco for macOS · 0.1.0 experimental

A native Swift/AppKit port of Arco's adjustable display rounding. This lab is separate from the Windows Rust utility; no Windows sources, releases or settings have been changed.

## Requirements

- macOS 13 or later (Apple silicon and Intel).
- Full Xcode, selected as the active developer directory; Git.
- No Homebrew, Rust, paid developer account, Accessibility, Screen Recording, or mic permissions. The local Xcode build is ad hoc signed, not a notarized distribution.

## Build and run

From Terminal:

    mkdir -p ~/Development
    git clone --branch labs/macos --single-branch https://github.com/Gleptech/Arco.git ~/Development/Arco-Mac
    cd ~/Development/Arco-Mac/macos
    bash build.sh --run

The script builds Release, verifies the local code signature, runs geometry and preference self-tests, and launches Arco. If an existing Arco instance is running, quit it from its menu bar icon before launching the rebuilt version.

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

## Rendering

A tiny non-key, click-through panel is used for each enabled corner on each selected display. AppKit draws an anti-aliased quarter-circle mask at the display's own backing scale. Screen frames, rather than work areas, keep the masks at physical display edges. Existing panels are resized/reused while sliders move. Display and Space notifications reconcile the overlays; no render timer, polling loop, audio capture or display capture runs in the background.

The native curve is an approximation, not a known factory corner-radius measurement. The user should calibrate the built-in display by eye. Full-screen behavior, Stage Manager, multiple monitors, sleep/wake, and macOS changes need hardware verification.

## Hardware checklist

1. Inspect the lower-left and lower-right curves at 17 pt and compare them with the physical top corners. Adjust as necessary.
2. Turn the overlay off and on; check that an underlying window or desktop remains clickable through a corner.
3. Try a native full-screen app and switch Spaces. The overlay should remain visible without stealing focus. If an app or system surface outranks it, record the behavior; this is not a system modification.
4. Move the Dock, change desktop resolution, sleep/wake, and attach/detach an external display. Check alignment.
5. Quit and reopen, ensuring settings persist and only one icon appears.
6. Observe idle CPU and memory in Activity Monitor. There is no continuously scheduled animation; exact usage must be measured on hardware.

## Scope

This preview is corner rounding only. Spectrum Flow, Ambient Awareness, Privacy Fusion, animated radius guides, login startup, and system audio capture are future macOS work. Basic rounding requires none of their permissions.

MIT licensed, using the repository's existing license.
