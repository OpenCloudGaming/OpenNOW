# Qt update signing contract

Qt updates fail closed unless the application core was compiled with a pinned
Ed25519 public key. GitHub ownership, HTTPS and an asset checksum alone are not
treated as an update signature.

Release publication requires the protected signing environment. See
[Update signing setup](update-signing-setup.md) for signer protections and the one-time
manual upgrade from a build without this fork's key.

## Release key boundary

- Keep the 32-byte Ed25519 private seed only in the protected `qt-update-signing` environment secret
  `OPENNOW_UPDATE_ED25519_PRIVATE_KEY`, encoded as base64. Only the isolated
  update-signing job may receive it; platform build workers must not.
- Configure the matching 32-byte public key as base64 through CMake's
  `OPENNOW_UPDATE_ED25519_PUBLIC_KEY` cache variable. It is compiled into the
  Rust core and is safe to publish.
- The production public key is recorded in `opennow-qt/packaging/update-public-key.base64`:
  `GsxSQqGrpFcvP+AMUdRKoTK3EMRHl8K4SwHrDxVlvUs=`. It is this fork's own key. Upstream
  OpenCloudGaming/OpenNOW builds pin a different key, so they cannot verify this fork's
  manifests: every fork user installs their first fork build manually. Publication preflight
  rejects another key; the signer independently verifies that its seed matches.
- A release build without that public key may discover releases, but reports
  `signaturePolicy: unconfigured-fail-closed` and cannot download an update.
- Rotating the key requires a normally signed application release containing
  the next public key. Do not fetch replacement trust keys from release assets.

## Manifest format

Each installable asset must have a sibling named
`<exact-asset-name>.manifest.json`:

```json
{
  "schemaVersion": 1,
  "version": "0.6.0",
  "asset": "OpenNOW-Qt-linux-x64.AppImage",
  "size": 12345678,
  "sha256": "64 lowercase hexadecimal characters",
  "signature": "base64 Ed25519 signature"
}
```

The signature covers this exact UTF-8 payload, including the final newline:

```text
OpenNOW update manifest v1
version=<version without leading v>
asset=<exact asset file name>
size=<decimal byte count>
sha256=<lowercase digest>
```

`qt-release.yml` generates manifests only after the complete package build succeeds, in
parallel with the shared and platform checks; nothing is published unless those checks pass
too. The signing job uses `qt-update-signing` on a separate
`ubuntu-24.04` job with no workspace cache. Its reviewed Python signing script and
the runner's OpenSSL tools read packages as data. The signer never compiles source,
extracts packages, or executes candidate binaries, including `opennow-update-manifest`.
The checkout is pinned to the workflow's immutable `github.sha`, with Git credentials
disabled. If you enable environment approval, it covers that revision, including its signing
scripts.

The release uses the pinned production key, and preflight rejects any other. `qt-build` passes
it through its optional `update_public_key` input to both CMake configurations. A manual `qt-ci`
run may omit the key (`public_key=`) and retain the core's unconfigured, fail-closed update
policy; it never signs or publishes.

`opennow-qt/packaging/update_signing.py` provides the update-key `preflight`, which derives
the public key from the private seed and requires an exact match with the build's key, and the
manifest verification and digest helpers used by `promote_candidate.py`. The signing job
verifies every generated signature against its package before the final directory becomes
available. The publisher job verifies the complete signed inventory again, without receiving the
seed, before creating a draft release. Only a complete upload is made public.

A manual `qt-ci` run builds unsigned test packages and uploads them as workflow artifacts (14-day
retention). They carry versions such as `1.0.7-nightly.12.1` and are never published as a release.
For version `<version>`, the public nightly inventory contains exactly these packages:

- `OpenNOW-Qt-<version>-Windows-x64.zip`
- `OpenNOW-Qt-<version>-Windows-x64-setup.exe`
- `OpenNOW-Qt-<version>-Windows-arm64.zip`
- `OpenNOW-Qt-<version>-Windows-arm64-setup.exe`
- `OpenNOW-Qt-<version>-Linux-x64.AppImage`
- `OpenNOW-Qt-<version>-Linux-x64.deb`
- `OpenNOW-Qt-<version>-Linux-arm64.AppImage`
- `OpenNOW-Qt-<version>-Linux-arm64.deb`
- `OpenNOW-Qt-<version>-Linux-x64.flatpak`
- `OpenNOW-Qt-<version>-Linux-arm64.flatpak`
- `OpenNOW-Qt-<version>-Darwin-arm64.dmg`
- `OpenNOW-Qt-<version>-Darwin-x64.dmg`

Both AppImages also have versioned `.AppImage.zsync` sidecars. These test packages have no
update manifests, and `RELEASE-INFO.json` records `updates` as `manual-download`.
`platformSigning` is `unsigned`, and neither macOS validation ZIP is included.

The release uses `qt-release.yml` and `qt-release-candidate.yml` and signs fourteen Linux,
Windows, and macOS packages plus two AppImage sidecars. It adds both
`OpenNOW-Qt-<version>-Darwin-arm64.zip` and `OpenNOW-Qt-<version>-Darwin-x64.zip`
to that set. It uses optional Windows platform signing and
required macOS platform signing, isolated update signing, and a signed candidate inventory.
See [Set up signed Qt releases](qt-release-signing-setup.md) for production credentials.
The publish job assembles the release only from that run's inventory, with the exact tagged
source SHA and the version from the tag. It verifies the production-key signatures before flattening
and publishing the unchanged packages and manifests, verifies the Intel macOS ZIP and its
manifest, then excludes both from publication. The Apple Silicon ZIP remains public.
The resulting 32-file release includes fifteen assets, fifteen manifests, metadata
and checksums. The macOS Developer ID identity and notarization are preserved; releases must
not replace these with ad-hoc packages because the update helper rejects a changed signing
identity. Release notes use GitHub-generated changelogs. Installation guidance is in
[`qt-release.md`](qt-release.md).

The inventory counts include AppImage sidecars as assets:

| Inventory | Assets | Manifests | Other files | Total files |
| --- | --- | --- | --- | --- |
| Signed candidate | 16 | 16 | 7 | 39 |
| Promoted stable | 15 | 15 | 2 | 32 |

The promoted release includes `RELEASE-INFO.json` and `SHA256SUMS` as its other files. The nested candidate retains six platform `SHA256SUMS` files, one per Linux,
Windows, and macOS architecture, plus `RELEASE-CANDIDATE-INVENTORY.txt`. Flatpak
artifacts do not add checksum files. The candidate inventory covers all 38 other
files; the final release checksum file covers 31 files.

These counts follow the candidate workflow's inventory step and `promote_candidate.py`. Recheck the package list and generated inventories with
fixture-only signing keys:

```sh
PYTHONPATH=opennow-qt/tests python3 -m unittest \
  test_nightly_release test_update_signing test_candidate_promotion test_release
```

Manual test-package macOS builds enable `OPENNOW_MACOS_ADHOC_SIGN`. Qt deployment signs nested
code with `macdeployqt -codesign=-`, then the final install script seals the complete
bundle with the target's stable `io.github.opencloudgaming.OpenNOW` identifier. This
explicit final seal avoids inheriting a linker's temporary Mach-O identifier. Packaging
fails if `codesign --verify --deep --strict` fails after deployment. Both relocated
DMG and validation-ZIP bundles must also pass strict verification and report the same
bundle identifier, `Signature=adhoc`, and `TeamIdentifier=not set` before any smoke test.
Ad-hoc sealing provides no publisher identity or notarization; release warnings remain
in place. This option is off by default and does not change release signing.

The updater pins the repository, release-download URL, platform/architecture, asset
name, manifest signature, declared size, and SHA-256 digest before atomically staging
anything executable. It re-hashes the staged file immediately before install.
AppImage replacement keeps a `.previous` rollback copy and restores it if the updated
image cannot restart; native installers remain responsible for their platform rollback.
Switching between ad-hoc test builds and Developer ID releases on macOS needs a manual
installation: macOS signing identities intentionally differ. Do not relax those checks to turn that
migration into a silent update.

## Windows installation identity

OpenNOW no longer publishes Windows MSI packages. Earlier MSI releases registered these
UpgradeCodes, shared by x64 and ARM64:

- Stable: `6E81F7AE-B19D-4E87-A94A-2B2F01EBF762`
- Nightly: `9661F4F8-656C-4B64-9035-01B04F4822B1`
- Supporter: `B3AF8A40-5F44-445A-AD99-CECE00593601`

The core treats an installation as MSI-registered only when a related product's registered
root matches the running installation. It never updates such an installation in place and
asks the user to replace it once with setup.exe. setup.exe
(`opennow-qt/packaging/windows/setup.iss`) checks the same codes and offers to uninstall the
registered product before it installs into `%LOCALAPPDATA%\OpenNOW`. Portable ZIPs and
setup.exe do not create an MSI product registration. A product registered elsewhere does not
make a portable copy an MSI installation.

The Windows update helper builds separately in `update-helper-rust-target` with
`RUSTFLAGS=-C target-feature=+crt-static` and an explicit Rust target. That invocation
clears inherited encoded Rust flags without changing core or streamer builds. The
helper is deployed as the usual sibling `opennow-update-helper.exe`. Final Windows
ZIP validation rejects helper imports outside an explicit Windows system-DLL
list, so Qt libraries and a separately installed Visual C++ runtime cannot mask a
dependency that would break the helper when it runs outside the installation.
