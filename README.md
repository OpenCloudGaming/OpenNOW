<p align="center">
  <img src="opennow-qt/res/brand/opennow-mark.png" alt="OpenNOW cloud logo" width="96" height="52" />
</p>

<h1 align="center">OpenNOW (volturine fork)</h1>

<p align="center"><strong>An open-source GeForce NOW client for desktop and iOS.</strong><br />
A maintained spin of <a href="https://github.com/OpenCloudGaming/OpenNOW">OpenCloudGaming/OpenNOW</a>.</p>

<p align="center">
  <a href="https://github.com/volturine/OpenNOW/releases">
    <img src="https://img.shields.io/badge/Download-Desktop_builds-56E6A5?style=for-the-badge&logo=github&logoColor=white&labelColor=101916" alt="Download desktop builds" />
  </a>
  <a href="https://testflight.apple.com/join/sJpHCPZ7">
    <img src="https://img.shields.io/badge/Try-iOS_on_TestFlight-56E6A5?style=for-the-badge&logo=apple&logoColor=white&labelColor=101916" alt="Try the iOS app on TestFlight" />
  </a>
</p>

<p align="center">
  <a href="https://github.com/volturine/OpenNOW/releases"><img src="https://img.shields.io/github/downloads/volturine/OpenNOW/total?style=for-the-badge&label=Downloads&color=56E6A5&labelColor=101916" alt="Total GitHub release downloads" /></a>
  <a href="https://github.com/volturine/OpenNOW/stargazers"><img src="https://img.shields.io/github/stars/volturine/OpenNOW?style=for-the-badge&label=Stars&color=7FD4FF&labelColor=101916" alt="GitHub stars" /></a>
</p>

<p align="center">
  <a href="#what-this-fork-adds">What this fork adds</a> ·
  <a href="#get-opennow">Downloads</a> ·
  <a href="#inside-the-client">Features</a> ·
  <a href="#how-it-works">Architecture</a> ·
  <a href="#build-from-source">Build from source</a> ·
  <a href="#contributing">Contribute</a>
</p>

<p align="center">
  <img src="docs/assets/readme/desktop-home.webp" alt="Paper design preview of current OpenNOW Home, with a compact sidebar, full-width continue-playing card, and favourites." width="100%" />
</p>

<p align="center"><em>Desktop Home, from the OpenNOW Paper design.</em></p>

OpenNOW is a community-built GeForce NOW client. The desktop app uses Qt Quick for
the interface and Rust for account services and streaming. Use a keyboard and mouse,
or switch to the console layout for a controller. Both layouts run in the same app.
The iOS app in [`ios/OpenNOWiOS`](ios/OpenNOWiOS) is a native SwiftUI client.

This repository is a fork of [OpenCloudGaming/OpenNOW](https://github.com/OpenCloudGaming/OpenNOW),
created by Zortos and its contributors. Nearly all of the desktop client, the native streamer and
the original iOS app are their work. This fork merges upstream regularly and adds the changes
below. Problems that also happen in upstream builds are best reported upstream.

> [!IMPORTANT]
> You need your own GeForce NOW account. Your subscription, region, and hardware
> determine which games and stream settings you can use. OpenNOW is not affiliated
> with, endorsed by, or sponsored by NVIDIA. NVIDIA and GeForce NOW are trademarks
> of NVIDIA Corporation.

> [!WARNING]
> The Qt app is still under development. Expect bugs, including platform-specific
> streaming and GPU issues. It has no Chromium/WebRTC fallback. Publishing a build
> does not mean it has passed every check in the [acceptance checklist](docs/qt-acceptance.md).

## What this fork adds

**iOS app**

- Session reports with a per-second timeline: arrival jitter, network silences, late
  decoder frames, display refresh rate, peer-to-peer Wi-Fi activity, and where stutters
  and lost frames come from.
- Game audio that stays in step with the picture, including after network pauses, with
  its delay shown in session reports.
- Steam Controller support over Bluetooth, with imported Steam Input layouts and
  per-control remapping.
- A redesigned in-game menu and Settings built around tabs, with bitrate and codec
  changes during a stream.
- Smoothing over Wi-Fi pauses while they are happening.
- Native NVST reliability fixes: faster stall recovery, congestion back-off, and
  lost-packet handling that no longer holds the stream back.

**Desktop app**

- Custom pad controls (back paddles, extra buttons, trackpads and gyro) and imported
  Steam Input layouts, found by searching Steam or by link, with per-game layouts,
  calibration and per-control re-binding. The second-generation Steam Controller works
  over USB or Valve's wireless receiver through SDL 3.4.
- Audio and decoder recovery fixes carried over from the iOS work.

## Get OpenNOW

Look for packages starting with `OpenNOW-Qt-` in
[this fork's Releases](https://github.com/volturine/OpenNOW/releases).
To try an unreleased build, sign in to GitHub and download the unsigned test packages from a
successful [`qt-ci` run on `main`](https://github.com/volturine/OpenNOW/actions/workflows/qt-ci.yml?query=branch%3Amain).

**Linux and macOS packages are paused.** New releases contain only Windows packages; use an older
release or build from source on Linux and macOS.

| Platform | Qt package | How to run it |
| --- | --- | --- |
| Windows x64 / ARM64 | `-setup.exe`, portable `.zip` | Run setup.exe, or extract the entire ZIP and run `bin/OpenNOW.exe`. MSI installers are no longer published; if you installed OpenNOW from an `.msi`, run setup.exe once to replace it. |
| Linux x64 / ARM64 | `.AppImage`, recommended | Make the file executable, then launch it. |
| Linux x64 / ARM64 | `.flatpak` | Run `flatpak install --user ./OpenNOW-Qt-1.2.3-Linux-x64.flatpak` with the downloaded filename, then `flatpak run io.github.opencloudgaming.OpenNOW`. Install new bundles manually to update. |
| Linux x64 / ARM64 | `.deb` | Your distribution must provide Qt 6.8+ and SDL3. Use the AppImage on stock Ubuntu 24.04. |
| macOS Apple Silicon / Intel x64, macOS 13+ | `.dmg` | Choose the `arm64` package for Apple Silicon or `x64` for Intel. Open the DMG and drag OpenNOW into Applications. |

**Install your first fork build by hand.** Fork releases are signed with this fork's own
update key, so an installed upstream build cannot update to them, and they only check this
fork's releases for updates. After that first install, in-app updates work between fork
builds.

Windows packages are unsigned and may show an unknown-publisher warning. macOS releases are
Developer ID-signed and notarized. Test packages from `qt-ci` are not notarized, so if Gatekeeper
blocks one, use System Settings → Privacy & Security → Open Anyway when offered. Do not disable
Gatekeeper globally. Checksums alone detect corrupted downloads;
they do not verify who published a package.

The [release guide](docs/qt-release.md) covers how packages are built, signed, and published.

### iOS

Try this fork's iOS app through [TestFlight](https://testflight.apple.com/join/sJpHCPZ7).
The source is in [`ios/OpenNOWiOS`](ios/OpenNOWiOS); see its [README](ios/OpenNOWiOS/README.md)
to build it yourself.

### Upstream community

These belong to the upstream project, not this fork:
the [upstream repository](https://github.com/OpenCloudGaming/OpenNOW) and its
[documentation site](https://opennow.zortos.me), the upstream [Discord](https://discord.gg/8EJYaJcNfD),
the [Android app](https://play.google.com/store/apps/details?id=com.opencloudgaming.opennow),
[OpenNOW-Mac](https://github.com/OpenCloudGaming/OpenNOW-Mac), and
[OpenNOW-Switch](https://github.com/OpenCloudGaming/OpenNOW-Switch/releases/latest).

## Inside the client

These images come from the [OpenNOW Paper design](https://app.paper.design/file/01M11SPTRPMYQB9S9AX948A6WH/4-0).
The boards follow the current Qt layouts, but they aren't app screenshots. The games,
account details, and statistics are sample content, not proof of game availability or performance.

### Desktop library

![Paper design preview of the current desktop Library, showing the compact sidebar, collection controls, store filters, and larger game covers.](docs/assets/readme/desktop-library.webp)

### Controller-first console layout

![Paper design preview of console Home, showing a controller-focused game grid, navigation dock, and button prompts.](docs/assets/readme/console-home.webp)

You can:

- Browse the catalog, save favorites, and organize your library into collections.
- Set the resolution, frame rate, bitrate, and codec your account and device support.
- Open stream menus and statistics without leaving the video.
- Take screenshots and record the source stream to Matroska files. Find both in Media.
- Export a diagnostic report through Settings → About → Copy diagnostics when something breaks.

The [Qt app guide](opennow-qt/README.md) lists hardware requirements, experimental
features, and platform limitations.

## How it works

Qt draws the interface and handles windows, navigation, focus, and overlays.
The Rust core runs in a separate process. It manages accounts, settings, and catalog
requests, then prepares the session. Qt talks to it over a
[versioned JSON protocol](docs/core-protocol.md).

The native Rust streamer handles NVST transport, decoding, audio, gameplay input,
and recording. Qt loads it in the desktop process through a
[versioned C ABI](native/opennow-streamer/crates/opennow-streamer-ffi/README.md).
Video stays on the GPU, and Qt draws menus over it in the same window. The app doesn't
embed a browser or open a separate video window. The [streamer guide](native/opennow-streamer/README.md)
explains the graphics backends and how Qt uses them.

## Build from source

Build from `main`. Before building, install:

- Qt 6.8+ with Quick, Multimedia, and ShaderTools.
- CMake 3.24+ and a C++20 toolchain.
- SDL3, Cargo, and the media dependencies for your platform.

Linux also needs `pkg-config`, `libwayland-dev`, and `wayland-protocols`, even for
X11 builds. Check the [build guide](opennow-qt/README.md#build) for platform-specific details.

```sh
git clone https://github.com/volturine/OpenNOW.git
cd OpenNOW
cmake -S opennow-qt -B build/opennow-qt -DCMAKE_BUILD_TYPE=Debug
cmake --build build/opennow-qt
ctest --test-dir build/opennow-qt --output-on-failure
```

You don't need Node.js or npm to build or run the desktop app. The repository uses
JavaScript for tools such as the localization checker.

Testing login and gameplay requires a GeForce NOW account. Without one, you can
run the smoke tests, screenshot fixtures, and performance checks in the
[Qt app guide](opennow-qt/README.md) and [acceptance runbook](docs/qt-acceptance.md).

### Staying in sync with upstream

```sh
git remote add upstream https://github.com/OpenCloudGaming/OpenNOW.git
git fetch upstream
git merge upstream/main
```

Don't push upstream's tags to this repository: a release tag that points at an upstream
commit stops the release workflows.

## Documentation

| For players | For contributors |
| --- | --- |
| [Qt app guide](opennow-qt/README.md) | [Contributing guide](.github/CONTRIBUTING.md) |
| [iOS app](ios/OpenNOWiOS/README.md) | [Protocol, release, CI, and acceptance docs](docs/) |
| [Native streamer](native/opennow-streamer/README.md) | [Repository guidance](AGENTS.md) |

### Repository map

```text
opennow-qt/               Qt Quick desktop app, C++ integration, and Qt tests
native/opennow-core/      Rust accounts, settings, catalog, and session services
native/opennow-streamer/  Native NVST transport, media, input, and Qt FFI
ios/OpenNOWiOS/           Native iOS app
locales/                  Desktop English source strings and translations
docs/                     Architecture, protocols, acceptance, CI, and release guides
scripts/                  Repository-only localization tooling
.github/                  CI workflows and contributor guidance
```

## Contributing

For code changes, read the [contributing guide](.github/CONTRIBUTING.md) and
[repository guidance](AGENTS.md). Keep pull requests focused on one change.
For translations, edit only `locales/en.json`; the other locale files are maintained
translations and are not edited by hand.

Found a bug in a fork build? Open a [GitHub issue](https://github.com/volturine/OpenNOW/issues)
with your build, OS, GPU, and steps to reproduce it. For streaming bugs, include a
diagnostic export. Check attachments for personal information before posting them.

This fork's builds send no problem reports or usage analytics to upstream's server. The
desktop reports server is a build setting (`OPENNOW_REPORTS_API`) that is empty by default,
and the iOS app sends reports only to a repository named when the build is made.

## License

OpenNOW is released under the [MIT License](LICENSE), copyright Zortos. This fork keeps
that license and its notices; see also [third-party notices](THIRD_PARTY_NOTICES).
