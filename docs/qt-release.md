# Qt releases

A release is a `vX.Y.Z` tag on `main` in [volturine/OpenNOW](https://github.com/volturine/OpenNOW).
Pushing the tag runs `.github/workflows/qt-release.yml`, which builds, signs, and publishes the
GitHub release. There are no nightlies and no separate promotion step.

Credentials are set up once; see [Set up signed Qt releases](qt-release-signing-setup.md).

## Cut a release

1. Push `main` to the fork.
2. Tag a commit on `main` and push the tag:

   ```sh
   git tag v1.1.0 && git push fork v1.1.0
   ```

   `fork` is the remote for volturine/OpenNOW. The tag is the version: every package is built as
   `1.1.0`. It must be newer than every release the fork has published; the run stops otherwise.
   Do not bump `opennow-qt/CMakeLists.txt`; its version only names local and manual test builds.
3. The run publishes the release when every job passes, or when only macOS jobs were cancelled
   (see [Releases without macOS](#releases-without-macos)). No approval is needed unless you turn on
   required reviewers (see [Environments and secrets](#environments-and-secrets)).
4. Check the published release and install it on each platform you can reach. The hardware
   rows in [`qt-acceptance.md`](qt-acceptance.md) are not run by CI.

Push only the tag you mean to release, never `git push --tags`. Upstream's tags are on `main` too
(upstream is merged in), so pushing one newer than the fork's latest release would publish it.

## What runs

1. **Preflight** requires a `vX.Y.Z` tag without leading zeros on a commit that is on `main`,
   newer than every published release, and takes the version from the tag. Release runs queue
   one at a time, so two tags pushed together cannot publish out of order.
2. **Checks:** the shared checks (`qt-checks.yml`) and the Windows unit-test job, plus the Linux
   and macOS jobs when they are resumed (see [Windows-only releases](#windows-only-releases)).
3. **Build and sign**, in parallel with the checks, through `qt-release-candidate.yml`. It is a
   reusable workflow with no manual trigger. It builds every released platform on x64 and ARM64 with
   `-DOPENNOW_BUILD_VERSION` set to the tag's version, Developer ID-signs and notarizes macOS,
   leaves Windows unsigned (`windows_signing_mode: unsigned`), and Ed25519-signs the update
   manifests in the isolated `qt-update-signing` job.
4. **Publish** verifies every signature (`promote_candidate.py assemble`), checks the tag still
   points at the source commit and is still the newest version (`verify_release_tag.py`), creates a draft release against the
   existing tag (`gh release create --verify-tag`), checks the tag again, and publishes the
   release as the latest one.

CI runs on GitHub-hosted runners; see [`ci.md`](ci.md).

## Environments and secrets

Both environments allow deployments only from `v*` tags, so nothing on `main` or a branch can
read their secrets. Neither has required reviewers, so a pushed tag publishes without an approval
step. To add one, enable **Required reviewers** on both environments in the repository's
environment settings; each run then waits for a reviewer before it can read their secrets.

`qt-production-release` holds the platform-signing secrets:

| Secret | Purpose |
| --- | --- |
| `OPENNOW_MACOS_DEVELOPER_ID_P12_BASE64` | Base64 Developer ID Application certificate |
| `OPENNOW_MACOS_DEVELOPER_ID_P12_PASSWORD` | P12 password |
| `OPENNOW_MACOS_SIGN_IDENTITY` | Exact Developer ID Application identity; for this fork, the team `VAGCTK9TAN` identity |
| `OPENNOW_APPLE_API_KEY_BASE64` | Base64 App Store Connect notarization `.p8` key |
| `OPENNOW_APPLE_API_KEY_ID` | Notarization API key ID |
| `OPENNOW_APPLE_API_ISSUER_ID` | Notarization issuer ID; use a Team key, since `--issuer` is always passed |
| `OPENNOW_WINDOWS_SIGNING_PFX_BASE64`, `OPENNOW_WINDOWS_SIGNING_PFX_PASSWORD` | Authenticode only; not needed while Windows stays unsigned |

`qt-update-signing` holds only `OPENNOW_UPDATE_ED25519_PRIVATE_KEY`, the base64 32-byte update
seed. See [update signing setup](update-signing-setup.md).

The matching public key is in `opennow-qt/packaging/update-public-key.base64`
(`GsxSQqGrpFcvP+AMUdRKoTK3EMRHl8K4SwHrDxVlvUs=`). Preflight rejects a different key to keep
deployed fork clients working. The workflow embeds it in every core. Platform build workers never
receive the seed; the signing job derives the public key from it, compares it with the embedded
key, signs with OpenSSL, and verifies every signature. It runs on `ubuntu-24.04`
without a workspace cache, treats packages as data, and never executes them. Missing or
mismatched credentials fail the run; nothing falls back to unsigned updates.

## If a run fails

A failed run publishes nothing. Fix the problem on `main`, push it, and push a new patch tag
(for example `v1.0.8`). Do not move or reuse the old tag. The failed run can leave a draft
release; delete the draft, and the tag if you want it gone, before moving on.

## Windows-only releases

Linux and macOS are paused: releases contain only the Windows packages unless the repository
variable `OPENNOW_ALL_PLATFORMS` is `true` (commands in [`ci.md`](ci.md#triggers)). Installed Linux
and Mac apps are not offered a release that has no package for them. When the variable is set, every
Linux package is required again, and macOS follows the rules below.

## Releases without macOS

GitHub often has no free macOS ARM64 machine and cancels the job after about 15 minutes without
starting it. The release then goes out without that macOS architecture, and its notes say so.
Installed Mac apps are not offered a release that has no package for them. If only the macOS checks
got no machine, both macOS architectures are left out, so untested packages are never published. A
macOS job that starts and then fails or times out still stops the release. To ship macOS later, push a new patch tag; do not rerun a
published release's run.

## Package set

A complete release has fourteen packages, two AppImage `.zsync` sidecars, a sibling
`<asset>.manifest.json` for each, `RELEASE-INFO.json`, and `SHA256SUMS`. The Intel macOS ZIP is
built and verified, but left out of the release because older Windows updaters can mistake
`Darwin-x64.zip` for a Windows package; Intel Macs update from the DMG. File counts are in
[`update-signing.md`](update-signing.md#manifest-format).

- `OpenNOW-Qt-<version>-Windows-x64.zip` and `...-Windows-arm64.zip` are unsigned portable
  builds. Extract the whole archive and run `bin/OpenNOW.exe`. Windows may show SmartScreen or
  unknown-publisher warnings.
- `...-Windows-x64-setup.exe` and `...-Windows-arm64-setup.exe` install the same layout into
  `%LOCALAPPDATA%\OpenNOW`. MSI installers are no longer published. Run setup.exe once to replace
  an MSI installation; settings in `%APPDATA%\OpenNOW` are kept.
- `...-Linux-x64.AppImage` and `...-Linux-arm64.AppImage` are the recommended Linux downloads.
  Make the file executable before starting it.
- `...-Linux-x64.deb` and `...-Linux-arm64.deb` bundle Qt, QML plugins, SDL3, and the media
  runtime under `/opt/opennow`. Install with `sudo apt install ./OpenNOW-Qt-<version>-Linux-x64.deb`
  so APT adds the remaining dependencies, including `pkexec` for graphical update authorization.
- `...-Linux-x64.flatpak` and `...-Linux-arm64.flatpak` are Flatpak bundles.
- `...-Darwin-arm64.dmg` (Apple Silicon) and `...-Darwin-x64.dmg` (Intel) are separate native
  packages for macOS 13+, both Developer ID-signed and notarized. The Apple Silicon ZIP is also
  published.

Checksums only detect corruption; they do not say who published a package.

## What CI verifies

- Apart from paused platforms and a whole macOS architecture GitHub had no machine for, the inventory step fails
  unless every platform, architecture, sidecar, and manifest is present
  with the right version, no duplicates, and no empty or unexpected files. It records the source
  commit and the SHA-256 of every file, plus `windowsSigningMode`.
- Windows packages must contain every binary in
  [`windows-release-binaries.txt`](../opennow-qt/packaging/windows-release-binaries.txt),
  including the update helper, which may import only system DLLs. The extracted ZIP must match
  the deployment copies byte for byte. Windows ARM64 is cross-built and not runtime-tested.
- Linux AppImages are smoke-tested with host Qt paths removed. DEBs are installed in a clean
  Ubuntu 24.04 container on each native architecture, with offscreen and X11 smoke tests and
  reinstall/removal. Run `bash opennow-qt/packaging/verify_bundled_deb.sh <package.deb>` to repeat
  that locally with Docker.
- macOS checks mount the actual DMG, copy the app out, and smoke it with development Qt, SDL3, and
  build directories hidden.
- Linux builds enable `linux-vaapi` (H.264 only) and `linux-ffmpeg-bundled`. Hardware decode still
  needs a usable GPU and host VAAPI driver.

## Updates

### AppImage delta updates

Both Linux architectures embed `gh-releases-zsync` update information that uses GitHub's `latest`
selector. Packaging verifies the sidecar's filename, URL, length, and SHA-1 against the finished
AppImage. Keep the `.zsync` and AppImage together on the release.

AppImageUpdate and compatible tools can use the sidecars for delta downloads. OpenNOW's built-in
updater still downloads the whole AppImage and verifies its Ed25519 manifest. External tools do
not check those manifests; their integrity checks are a separate trust boundary.

### Built-in updates

Each build embeds the fork's Ed25519 public key. Manifests authenticate each exact package before
the download completes and again before installation. Installing needs confirmation and no active
streaming session. Automatic downloading is a separate opt-in and never authorizes shutdown.

An upstream OpenNOW build, or an earlier build without this fork's key, needs one manual install
of a fork release; it cannot learn a trust key from release metadata. Later updates are
signature-verified. See [update signing](update-signing.md).

Ed25519 manifests authenticate updater payloads. They do not remove SmartScreen warnings, and
they are separate from Developer ID signing and notarization. Because the macOS update helper
requires the same signing identity, releases keep the Developer ID signature.

Known issue: Alliance Partners are not working correctly in this build.
