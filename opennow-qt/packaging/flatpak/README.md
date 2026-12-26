# Build and install the Flatpak

Build the Qt/native application as a local Flatpak bundle on Linux x86_64 or ARM64.
Use a native machine for the target architecture. Flatpak names ARM64 `aarch64`.
This does not publish OpenNOW to Flathub or change the existing signed release packages.

## Install the build tools

Install `flatpak`, `flatpak-builder`, Python 3.11 or newer, and stable Rust with Cargo.
On Ubuntu, install the Flatpak tools with:

```sh
sudo apt-get install flatpak flatpak-builder
```

Add Flathub and install the runtime, SDK, and compiler extensions:

```sh
flatpak remote-add --user --if-not-exists flathub https://flathub.org/repo/flathub.flatpakrepo
flatpak install --user -y flathub \
	org.kde.Platform//6.11 org.kde.Sdk//6.11 \
	org.freedesktop.Sdk.Extension.rust-stable//25.08 \
	org.freedesktop.Sdk.Extension.llvm20//25.08
```

## Build the bundle

Run these commands from the repository root:

```sh
python3 opennow-qt/packaging/flatpak/prepare_sources.py
flatpak-builder --user --force-clean --jobs=4 \
	--state-dir=build/flatpak/state --repo=build/flatpak/repo \
	build/flatpak/app opennow-qt/packaging/flatpak/io.github.opencloudgaming.OpenNOW.json
flatpak build-bundle build/flatpak/repo "build/flatpak/OpenNOW-$(uname -m).flatpak" \
	io.github.opencloudgaming.OpenNOW master \
	--runtime-repo=https://flathub.org/repo/flathub.flatpakrepo
```

Rerun `prepare_sources.py` after either Rust lockfile changes. It uses `cargo vendor --locked`
for both workspaces, including Git dependencies and their submodules. Downloads happen before
compilation. The Flatpak build has no network access and uses the generated sources under
`build/flatpak/cargo`. Do not commit that directory.

The build uses the Blood backend in `native/blood` and compiles no Rust. The manifest names everything Blood needs, so `flatpak-builder` downloads it before entering the build
sandbox: the Blood compiler for each architecture, its packages, OpenSSL, SDL2 and OpenH264.
Each has a checksum, or a commit in the case of the packages, whose content the compiler checks
against `native/blood/package.lock`. `test_flatpak.py` fails when one of these versions differs from
the one the other builds use. The vendored Rust crates serve the Rust
backend. To package that one instead, add `-DOPENNOW_BLOOD_BACKEND=OFF` to the `config-opts` of the
`opennow` module.

The package also downloads a checksum-pinned FFmpeg source archive. Both architectures use the
FFmpeg 9.0.3 release tarball. On ARM64 the build applies the V4L2 request hwaccel patches from `native/opennow-streamer/vendor/ffmpeg-sys-next/patches`,
the same ones the native ARM64 packages use. `OPENNOW_FFMPEG_ARCHIVE`
tells `native/blood/ffmpeg.sh`, or the Rust build, to extract that archive into its private build
directory instead of fetching Git sources. Decoder features and GPU presentation stay
the same as the native package.

To build in CI, select **Actions → Qt Flatpak build → Run workflow** and choose `x86_64`
or `aarch64`. The workflow builds, installs, and checks the bundle on a native runner,
then uploads `opennow-qt-<version>-linux-<arch>-flatpak-unsigned` (`x64` or `arm64`). It does not
create a GitHub release or require release-signing credentials.

## Share the bundle

Send `OpenNOW-x86_64.flatpak` to users with an x86_64 Linux system and Flatpak installed.
For ARM64 Linux, send `OpenNOW-aarch64.flatpak` and use that filename in the commands below.
They can install and launch it with:

```sh
flatpak install --user -y ./OpenNOW-x86_64.flatpak
flatpak run io.github.opencloudgaming.OpenNOW
```

The bundle includes OpenNOW, SDL3, and the native core and streamer with bundled FFmpeg, SDL2,
Opus and OpenH264.
Flatpak downloads the shared KDE runtime, including Qt, from Flathub when needed.
The bundle is not a fully offline installer. Recipients need internet access for the first
installation and working host graphics drivers. They do not need the SDK or build tools.

## Install and check the bundle

```sh
flatpak install --user -y build/flatpak/OpenNOW-x86_64.flatpak
python3 opennow-qt/packaging/verify_flatpak.py
flatpak run io.github.opencloudgaming.OpenNOW
```

On a build machine, `opennow-qt/packaging/verify_flatpak_keyring.py` also checks that the installed
core saves a made-up sign-in in a real keyring, reads it back and removes it. Run it in a session bus
of its own, as described at the top of the file, and never on your own desktop session.

The verification command checks the installed streamer's VAAPI and FFmpeg capabilities,
external update handling, the acceptance verifier, and Qt startup without a display. For playback validation, log in
with a real GFN account and test a session on the target GPU. Check audio, controller hotplug,
captures, browser authentication, and both Wayland and X11. The host needs working Flatpak
desktop portals and a Secret Service keyring.

The sandbox grants network access for GFN, display sockets for Qt, and device access for
GPU decoding and SDL controllers. `--device=all` keeps controller support on Flatpak versions
that lack the newer `input` permission. It is broader than GPU-only access. PipeWire uses
the host's `pipewire-0` socket, and PulseAudio compatibility uses its standard Flatpak socket.
Only the `OpenNOW` subdirectory of your Pictures directory is writable for captures. The
manifest grants neither your entire home directory nor unrestricted D-Bus access.

## Update or remove the package

The in-app self-updater is disabled in Flatpak. If you install from a Flatpak repository,
update through your software manager or run:

```sh
flatpak update io.github.opencloudgaming.OpenNOW
```

A standalone local bundle has no update feed. Rebuild it from the desired source revision
and install the new bundle with `flatpak install --user -y build/flatpak/OpenNOW-x86_64.flatpak`.

To remove the app while retaining its settings:

```sh
flatpak uninstall io.github.opencloudgaming.OpenNOW
```

Flatpak keeps application data under `~/.var/app/io.github.opencloudgaming.OpenNOW/`.
The package does not import settings from a native OpenNOW installation. Use `--delete-data`
with `flatpak uninstall` only if you also want to remove the sandbox's saved data.
