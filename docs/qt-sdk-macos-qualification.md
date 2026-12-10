# Native macOS qualification for the patched Qt 6.11.3 SDK

This is a non-release lane. It does not select the production SDK, use
Developer ID credentials, notarize, or publish a release. Run the separate
**Patched Qt SDK qualification (macOS)**
[workflow](qt-sdk-qualification.md#run-the-native-qualification-lanes) on the
intended source ref. It uses `blacksmith-6vcpu-macos-15` for Apple Silicon
and `macos-15-intel` for Intel; neither row may cross-compile or use Rosetta.

The workflow checks Xcode 16.4 (`16F6`), SDK 15.5, Python 3.12.10, CMake
3.31.10, Ninja 1.13.0 and Rust 1.99.0. It records the native compiler, SDK,
runner OS, source commit and tree, and host `pkg-config` version. It explicitly
targets **macOS 13.0** for Qt, FFmpeg, SDL and OpenNOW. It builds the
[checksum-verified staged Qt source](qt-sdk-qualification.md) with SDL3
3.2.30 and shared FFmpeg 7.1.6, both from checksum-verified upstream
archives. FFmpeg is for Qt Multimedia only; the macOS streamer uses
VideoToolbox/Metal. This qualification uses no standalone x86 assembly, so
it does not represent a tuned Intel FFmpeg build.

To reproduce on a disposable native macOS host with those same tools and
`pkg-config` on `PATH`, use an unused work directory outside any checkout:

```sh
export OPENNOW_MACOS_ARCH=arm64 OPENNOW_RUST_TARGET=aarch64-apple-darwin
# On Intel: OPENNOW_MACOS_ARCH=x86_64 OPENNOW_RUST_TARGET=x86_64-apple-darwin
bash .github/scripts/qualify-macos-qt-sdk.sh "$TMPDIR/opennow-qt-sdk-qualification"
```

The workflow caches only the installed, relocated Qt and SDL prefixes
(including Qt Multimedia's deployed FFmpeg dylibs), plus their provenance,
inside a fresh private runner-temp directory. The exact key covers the
native host and target architecture, macOS deployment target and runner OS
build, selected Xcode/compiler and Apple SDK, build tools and flags, and
the checksum-pinned SDK build/staging recipes and patch. OpenNOW code and
qualification audits are not key inputs. GitHub's ordinary cache ref
scoping applies: a same-repository PR can reuse its own prior qualification
cache on another labeled run; cache entries written for a PR merge ref are
not shared with other PRs. Manual dispatch builds from source. There is no
prefix restore, system SDK fallback,
or production/other-platform consumer. The local command above always
builds from source.

On a miss the job checks the FFmpeg inputs selected by Qt and moves
both installed prefixes away from their original source/build/install
paths. On both a miss and a hit the relocated SDK must pass Mach-O audits,
a Qt version and prefix check, and an independent CMake configure/build/run
probe against the private Qt and SDL packages. A hit additionally checks
the saved build inputs, producing commit/tree and full prefix inventory
before running SDK tools or loading its CMake files. The receipt checks
integrity within GitHub's trusted cache scope; it is not a signature.
Missing or invalid provenance on an exact hit fails qualification rather
than falling back to another installation. The cache is saved after those SDK gates and
before OpenNOW builds, so a later app or ZIP/DMG failure does not force
another SDK build. Sources, build trees, probe, application, packages,
and test outputs are never cached.

Inspect the `evidence` artifact from each job, even if it fails. It includes
the SDK input fingerprint, builder provenance, prefix sizes and fresh audit
logs. Every run builds OpenNOW with the relocated Qt and private SDL
prefix, and runs locked native Rust tests and the Qt offscreen/test-media
checks. After installing OpenNOW, it removes stale SDK-relative run paths that escape
the bundle from Qt QML plugins moved into `Contents/PlugIns`, then reseals
the changed diagnostic bundle. It extracts the ZIP and mounts, verifies and copies
out the read-only DMG. With the SDK and development prefixes not
available at their original paths, it checks both relocated applications:

- Every Mach-O must have exactly the native slice, compatible macOS
  deployment metadata, and no external non-system linkage. The audit
  checks symlinks, Mach-O load commands and loader run paths, including
  Qt/QML plugins and both the bundled SDL and Qt Multimedia FFmpeg dylibs.
- The app must verify with ad-hoc seals, boot the Cocoa home route with
  FFmpeg **7.1.6** reporting initialization, pass the bundled verifier’s
  `--help`, and complete the core and VideoToolbox-capable streamer
  protocol handshakes. Ad-hoc seals are needed for relocated Apple
  Silicon code, not proof of Gatekeeper acceptance. These packages are
  **unsigned for distribution**, not signed release candidates.

Both ZIP and DMG are retained alongside their SHA-256 checksums only on
success. They are diagnostic packages, not the production DMG layout.
Archive the evidence and match package hashes to the runs before any
follow-up testing.

Hosted macOS 15 results and Mach-O metadata do **not** establish Ventura
runtime compatibility. On actual Intel and Apple Silicon **macOS 13.0**,
test the exact hashed packages, cold Cocoa startup, helper handshakes,
and real Captures thumbnail regeneration from a verified local recording
with Qt Multimedia forced to FFmpeg. Then test an authenticated stream:
VideoToolbox decode/Metal presentation, audio, input/controller, overlays,
windowed/fullscreen transitions, reconnect and teardown. Record device
model, exact OS version/build, architecture, hashes and results. Testing
a later 13.x patch proves only that patch. Developer ID, notarization,
Gatekeeper and signed live acceptance remain separate gates.
