# Arco
**A softer edge to Windows.**

Arco is an independent native Windows utility that adds adjustable rounded display corners, fluid motion and subtle system awareness. Built with Rust and Win32.

## Public beta

Download the portable Windows ZIP from [Arco v0.9.0-beta.2](https://github.com/Gleptech/Arco/releases/tag/v0.9.0-beta.2). Extract it and run Arco.exe. The executable is unsigned; Windows may display a security prompt. Only run software from sources you trust.

- Adjustable corner rounding
- Magnetic Glide and Split Sweep motion
- Ambient Awareness and multi-display support
- Persistent settings and system tray controls
- Adaptive Radius Guide and refined privacy signals
- Secure Arrival unlock animation
- Fluent 2 adaptive interface and motion studies

## Design gallery

These are original engineering illustrations and motion studies. They show selected design explorations, not necessarily features or dimensions in the published beta.

| Display geometry | Corner anatomy |
| --- | --- |
| ![Display geometry](docs/design/display-geometry.svg) | ![Corner anatomy](docs/design/corner-anatomy.svg) |
| ![Slider assembly](docs/design/slider-assembly.svg) | ![Design foundations](docs/design/design-foundations.svg) |
| ![Split Sweep](docs/design/split-sweep.svg) | ![Magnetic Glide](docs/design/magnetic-glide.svg) |
| ![Radius Guide](docs/design/radius-guide.svg) | ![Secure Arrival](docs/design/secure-arrival.svg) |

## Build from source

Windows with Rust stable (MSVC) and Visual Studio C++ Build Tools:

    cargo build --release --locked
    .\target\release\arco.exe

## Limitations

This is prerelease software. Compatibility across all Windows versions, DPI settings, fullscreen applications and monitor configurations has not been fully verified. Report issues with your Windows version, display setup and reproduction steps.

MIT licensed. See LICENSE and THIRD_PARTY_NOTICES.txt.

Designed and developed by Gleptech.