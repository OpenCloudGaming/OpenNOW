# Qt production release candidates

For certificate-free Windows/Linux nightlies, use the manual `qt-ci` publishing option described
in [`qt-nightly-release.md`](qt-nightly-release.md). This update-signed candidate workflow is separate
and defaults to unsigned Windows platform packages. Apple signing and notarization remain required.

The `qt-release-candidate` workflow builds one immutable Qt/Rust source commit for Windows,
Linux, and macOS, each on x64 and ARM64. The workflow does not publish a GitHub release;
it produces protected candidate artifacts that must still pass the live matrix and staged rollout.

For credential provisioning and the first release, follow
[Set up signed Qt releases](qt-release-signing-setup.md).

## Protected environment

Create a GitHub environment named `qt-production-release`, require reviewer approval, and define
the platform-signing secrets below. Create a second environment named `qt-update-signing` containing
only `OPENNOW_UPDATE_ED25519_PRIVATE_KEY`. The separate inventory-signing job runs on
`blacksmith-2vcpu-ubuntu-2404`, without a workspace cache or any platform build steps.

| Secret | Purpose |
| --- | --- |
| `OPENNOW_UPDATE_ED25519_PRIVATE_KEY` | Base64 32-byte offline update-signing seed (`qt-update-signing` only) |
| `OPENNOW_WINDOWS_SIGNING_PFX_BASE64` | Base64 Authenticode certificate and private key; required only for `authenticode` mode |
| `OPENNOW_WINDOWS_SIGNING_PFX_PASSWORD` | PFX password; required only for `authenticode` mode |
| `OPENNOW_MACOS_DEVELOPER_ID_P12_BASE64` | Base64 Developer ID Application certificate |
| `OPENNOW_MACOS_DEVELOPER_ID_P12_PASSWORD` | P12 password |
| `OPENNOW_MACOS_SIGN_IDENTITY` | Exact Developer ID Application identity |
| `OPENNOW_APPLE_API_KEY_BASE64` | Base64 App Store Connect notarization `.p8` key |
| `OPENNOW_APPLE_API_KEY_ID` | Notarization API key ID |
| `OPENNOW_APPLE_API_ISSUER_ID` | Notarization issuer ID |

Select `windows_signing_mode=unsigned` to build without a Windows certificate or paid signing
service. Select `authenticode` explicitly to use exportable PFX credentials. Missing credentials
or a signing failure in that mode fail the candidate; the workflow never falls back to unsigned.
New publicly trusted
certificates normally use non-exportable hardware-backed keys. If your provider uses a
token, HSM, or cloud signing service, integrate its signing client before dispatching.
The PFX inputs are not a way to export a hardware-protected private key.

The matching Ed25519 public key is a workflow input, not a secret. It defaults to the existing
production key in `opennow-qt/packaging/update-public-key.base64`; preflight rejects a different
key to preserve compatibility with deployed clients. The workflow embeds that exact
value into every core. Ordinary Linux, Windows and macOS build workers never receive the update
private seed. After their platform artifacts are uploaded, the isolated signer downloads
them without executing any candidate program, derives the Ed25519 public key from the protected
seed, compares it byte-for-byte with the embedded public-key input, signs the canonical payload with
OpenSSL and verifies every signature before producing a manifest.

The signing job checks Python, OpenSSL 3, `jq`, and GNU checksum tools before accessing
the seed. It has a 30-minute deadline, receives only the job-scoped GitHub token and
the update-signing seed, and does not require a manually registered runner.

## Candidate guarantees

- A numeric version such as `1.0.0` is embedded consistently in Qt, Rust, package metadata,
  diagnostics, telemetry and updater selection.
- Windows x64/ARM64 packages use the explicit `windows_signing_mode` choice, defaulting to
  `unsigned`. Both modes require the binaries listed in
  `opennow-qt/packaging/windows-release-binaries.txt` and `windows-blood-binaries.txt`, including the
  capability probe, standalone update helper, embedded streamer DLL, and the SDL2, Opus and OpenH264
  DLLs of the Blood streamer. The package must also hold the Visual C++ runtime, which a clean Windows
  does not have. The extracted ZIP payload must match the deployment
  copies byte-for-byte, and the helper must depend only on system DLLs. In `authenticode` mode,
  first-party binaries and setup.exe are signed and timestamped, and the extracted payload also
  pass signature verification. Every nonzero `signtool` exit fails the workflow. In `unsigned` mode,
  Windows has no verified publisher identity and may show SmartScreen or unknown-publisher warnings.
- macOS ARM64 and Intel x64 candidates use Developer ID signing, notarization, and stapled tickets.
  Each architecture has a separate DMG and ZIP containing the signed, stapled application.
  Promotion validates the Intel ZIP and its manifest but keeps them candidate-only, because
  older Windows updaters can mistake `Darwin-x64.zip` for a Windows package. Intel Macs update
  from the published DMG and its manifest.
  Both build on the Apple silicon `macos-15` runner, because Blood has no compiler for Intel Macs. The application retains only the hardened-runtime exceptions
  needed for QML JIT compilation and microphone input. Library validation stays enabled.
- Linux x64/ARM64 DEB and checksum-pinned AppImage builds use native runners. Both the probe and
  embedded streamer enable `linux-vaapi` and `linux-ffmpeg-bundled`. Native VAAPI supports H.264
  only; HEVC/AV1 remain available through other backends, including bundled FFmpeg software decode.
  Builds require libva/libva-drm development headers and libclang for generated bindings. Release
  DEBs reuse the deployed AppImage runtime, including Qt and SDL3, under `/opt/opennow` and depend
  on the host libva and libva-drm. AppImages load the host libva when the loader cache has it and
  fall back to their bundled copy otherwise; usable GPU hardware and a host VAAPI driver are still
  required for hardware decode.
  Clean Ubuntu 24.04 container checks install the DEB without distribution Qt/SDL3, verify
  offscreen/X11 startup and capabilities, and exercise reinstall/removal without a GPU.
- Every installable artifact receives a sibling Ed25519 update manifest, including unsigned Windows
  packages. This signature authenticates updater downloads; it does not establish a Windows publisher.
- AppImages embed stable-channel update information and include versioned `.zsync` sidecars
  for external delta-update tools. Both sidecars receive manifests and release checksums.
- The inventory job fails unless it finds both Windows ZIP/setup.exe pairs, both Linux AppImage/DEB pairs,
  both AppImage sidecars, both macOS ARM64 and Intel x64 DMG/ZIP pairs, and exactly one manifest per asset.
  Both Linux Flatpak bundles are required except for **v1.0.7**, which skips Flatpak and rejects bundles or
  manifests for them. The upstream runtime has not been verified with the required Qt fixes.
  Windows `.msi` installers are no longer produced. It records the immutable commit and
  SHA-256 of every candidate file, plus `windowsSigningMode=unsigned` or
  `windowsSigningMode=authenticode`. Windows artifact bundles use the same mode as their suffix;
  package filenames stay unchanged for updater compatibility.

Run the workflow manually with an exact reviewed 40-character source commit, version, and public
key, and choose the Windows signing mode. The workflow rejects mutable branch names and confirms
checkout identity before any build.
Download the complete
candidate artifact, retain it under the release-candidate identifier, and execute
[`qt-acceptance.md`](qt-acceptance.md). Only a verifier pass for every required hardware row plus the
defined staged-rollout observation window authorizes promotion. The Electron source and legacy
release workflows have already been removed; this does not waive candidate acceptance.
