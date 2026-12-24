# Qt releases

A release is a `vX.Y.Z` tag on `main` in [volturine/OpenNOW](https://github.com/volturine/OpenNOW).
Pushing the tag runs `.github/workflows/qt-release.yml`, which builds, signs, and publishes the
GitHub release. There are no nightlies and no separate promotion step.

Credentials are set up once; see [Set up signed Qt releases](qt-release-signing-setup.md).

## Cut a release

1. Merge the pull request and wait for the `qt-ci` run on `main`, which saves what it compiles. A
   release takes about 10 minutes after that. Tagging earlier works too, but then the release compiles more.
2. Tag the merge commit on `main` and push the tag:

   ```sh
   git tag v1.1.0 && git push fork v1.1.0
   ```

   `fork` is the remote for volturine/OpenNOW. The tag is the version: every package is built as
   `1.1.0`. It must be newer than every release the fork has published; the run stops otherwise.
   Do not bump `opennow-qt/CMakeLists.txt`; its version only names local and manual test builds.
3. The run publishes the release when every job passes. No approval is needed unless you turn on
   required reviewers (see [Environments and secrets](#environments-and-secrets)).
4. Check the published release and install it on each platform you can reach. The hardware
   rows in [`qt-acceptance.md`](qt-acceptance.md) are not run by CI.

Push only the tag you mean to release, never `git push --tags`. Upstream's tags are on `main` too
(upstream is merged in), so pushing one newer than the fork's latest release would publish it.

## What runs

1. **Preflight** requires a `vX.Y.Z` tag without leading zeros on a commit that is on `main`,
   newer than every published release, and takes the version from the tag. Release runs queue
   one at a time, so two tags pushed together cannot publish out of order.
   The commit must be the merge of a pull request whose `qt-ci` run passed, with exactly the
   files that run tested. Nothing after this repeats the tests; they run
   [on pull requests](ci.md#merging-into-main).
2. **Build and sign** through `qt-release-candidate.yml`, a reusable workflow with no manual
   trigger. It builds Windows x64, macOS ARM64, and Linux x64, with `-DOPENNOW_BUILD_VERSION` set to the
   tag's version. It starts the finished AppImage and macOS app once to prove that they are complete, Developer
   ID-signs and notarizes macOS, leaves Windows unsigned (`windows_signing_mode: unsigned`), and
   Ed25519-signs the update manifests in the isolated `qt-update-signing` job.
3. **Publish** verifies every signature (`promote_candidate.py assemble`), checks the tag still
   points at the source commit and is still the newest version (`verify_release_tag.py`), creates a draft release against the
   existing tag (`gh release create --verify-tag`), checks the tag again, and publishes the
   release as the latest one.

macOS is built in [a virtual Mac on the fork owner's Mac](mac-runner.md), everything else on GitHub-hosted runners; see
[`ci.md`](ci.md).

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

A failed run publishes nothing. Fix the problem in a pull request, merge it, and push a new patch tag
(for example `v1.0.8`). Do not move or reuse the old tag. The failed run can leave a draft
release; delete the draft, and the tag if you want it gone, before moving on.

## Package set

A release has exactly three files. All are required. There are no Windows ARM64, Intel Mac, Linux
ARM64, DEB, or Flatpak packages; installed apps of those kinds are not offered these releases.
macOS is built on [the fork owner's Mac](mac-runner.md), so a release waits while that Mac is off.

- `OpenNOW-Qt-<version>-Windows-x64.exe` is the whole app in one unsigned file. See
  [the single Windows executable](#the-single-windows-executable).
- `OpenNOW-Qt-<version>-Linux-x64.AppImage`. Make the file executable before starting it.
- `OpenNOW-Qt-<version>-Darwin-arm64.dmg` is for Apple Silicon Macs with macOS 13+, Developer
  ID-signed and notarized.

The signed update manifests are in a hidden comment of the release notes, where the app reads them.
Do not remove that comment when you edit the notes: without it no installed app can update to the
release. GitHub adds its own source code links to every release, which cannot be turned off.

### The single Windows executable

The file is a small launcher (`native/opennow-core/src/update_apply/launcher.rs`) followed by the
application ZIP. The first start unpacks the ZIP into `%LOCALAPPDATA%\OpenNOW App\app`; later
starts reuse it and unpack again only when the content changed or a file is missing. The folder
stays the same, so pinned icons and `opennow://` links survive updates. Settings remain in
`%APPDATA%\OpenNOW`. An in-app update replaces the `.exe` where the user keeps it.
If that file was moved or deleted, the app says so instead of offering the update.

Windows shows a SmartScreen warning the first time because the file is not code-signed. To remove
OpenNOW, delete the `.exe` and `%LOCALAPPDATA%\OpenNOW App`.

Versions up to 1.1.4 used another package set and separate manifest files, so they cannot update to
these releases. Download the new file once by hand. On Windows, uninstall the old
OpenNOW first: the new file does not touch it, and its Start menu entry keeps opening the old version.

## What CI verifies

- The inventory step fails unless every platform, architecture, and manifest is present
  with the right version, no duplicates, and no empty or unexpected files. It records the source
  commit and the SHA-256 of every file, plus `windowsSigningMode`.
- Windows packages must contain every binary in
  [`windows-release-binaries.txt`](../opennow-qt/packaging/windows-release-binaries.txt),
  including the update helper, which may import only system DLLs. The application ZIP must match
  the deployment copies byte for byte, and the finished `.exe` must start in an empty profile.
- Linux AppImages are smoke-tested with host Qt paths removed. The DEBs of manual package builds are installed in a clean
  Ubuntu 24.04 container on each native architecture, with offscreen and X11 smoke tests and
  reinstall/removal. Run `bash opennow-qt/packaging/verify_bundled_deb.sh <package.deb>` to repeat
  that locally with Docker.
- macOS checks mount the actual DMG, copy the app out, and smoke it with development Qt, SDL3, and
  build directories hidden.
- Linux builds enable `linux-vaapi` (H.264 only) and `linux-ffmpeg-bundled`. Hardware decode still
  needs a usable GPU and host VAAPI driver.

## Updates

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
