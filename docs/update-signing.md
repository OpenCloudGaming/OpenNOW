# Qt update signing contract

Qt updates fail closed unless the application core was compiled with a pinned
Ed25519 public key. GitHub ownership, HTTPS and an asset checksum alone are not
treated as an update signature.

Stable and nightly publication require the protected signing environment. See
[Update signing setup](update-signing-setup.md) for signer protections and the one-time
manual upgrade from a build without a pinned key, including v1.0.0.

## Release key boundary

- Keep the 32-byte Ed25519 private seed only in the protected `qt-update-signing` environment secret
  `OPENNOW_UPDATE_ED25519_PRIVATE_KEY`, encoded as base64. Only the isolated
  Blacksmith update-signing job may receive it; platform build workers must not.
- Configure the matching 32-byte public key as base64 through CMake's
  `OPENNOW_UPDATE_ED25519_PUBLIC_KEY` cache variable. It is compiled into the
  Rust core and is safe to publish.
- The production public key is recorded in `opennow-qt/packaging/update-public-key.base64`:
  `HoyKVmfuH+KDioPCJJNxOB2e/bXJoOALSjo1QeMsDlk=`. It verifies the published v1.0.1
  manifests and was embedded by candidate run `34765163641`. Publication preflight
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

`qt-ci.yml` generates nightly manifests only after the shared checks, platform checks,
and complete build succeed. The signing job uses `qt-update-signing` on a separate
`blacksmith-2vcpu-ubuntu-2404` job with no workspace cache. Its reviewed Python signing script and
the runner's OpenSSL tools read packages as data. The signer never compiles source,
extracts packages, or executes candidate binaries, including `opennow-update-manifest`.
The checkout is pinned to the workflow's immutable `github.sha`, with Git credentials
disabled. Environment approval covers that revision, including its signing scripts.

The public `qt-ci` input `public_key` defaults to the pinned production key and must
match it when `publish_nightly` is enabled. `qt-build` passes that same value through
its optional `update_public_key` input to both CMake configurations. Artifact-only
builds may omit the key and retain the core's unconfigured, fail-closed update policy.

`opennow-qt/packaging/sign_nightly_release.py` checks the unsigned inventory's source
commit, version, complete package names, sizes, and checksums before signing. It derives
the public key from the private seed and requires an exact match with the build's key.
Every generated signature is verified against its package before the final directory
becomes available. A separate publisher job verifies the complete signed inventory
again, without receiving the seed, before creating a draft release. Only a complete
upload is made public.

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

Both AppImages also have versioned `.AppImage.zsync` sidecars. `setup.exe` is a
Windows install artifact for each architecture. All fourteen assets have
exact sibling manifests. `RELEASE-INFO.json` retains the immutable
package inventory and changes `updates` from `manual-download` to `signed-manifest`.
`platformSigning` remains `unsigned`: update signatures do not provide Authenticode
or macOS notarization. Final `SHA256SUMS` covers all fourteen assets, all fourteen manifests,
and the rewritten release metadata. Neither macOS validation ZIP is published nightly.

The production `qt-release-candidate.yml` contract uses fourteen Linux, Windows,
and macOS packages plus two AppImage sidecars. It adds both
`OpenNOW-Qt-<version>-Darwin-arm64.zip` and `OpenNOW-Qt-<version>-Darwin-x64.zip`
to the nightly package set. It uses optional Windows platform signing and
required macOS platform signing, isolated update signing,
and a candidate artifact. See [Set up signed Qt releases](qt-release-signing-setup.md)
for production credentials and first-release instructions.
`qt-stable-release.yml` promotes only a successful candidate run with the exact reviewed
main SHA and project version. It verifies the run's repository/workflow provenance,
candidate inventory and production-key signatures before flattening and publishing
the unchanged packages and manifests. Promotion verifies the Intel macOS ZIP and its
manifest, then excludes both from publication. The Apple Silicon ZIP remains public.
Most promoted stable releases include fifteen assets, fifteen manifests, metadata,
and checksums. **v1.0.7** excludes both Flatpak bundles and their manifests because the upstream
runtime has not been verified with the required Qt fixes. Its native artifacts and signatures are
still required. The macOS Developer ID identity and
notarization from the candidate are preserved; stable releases must not replace
these with ad-hoc packages because the update helper rejects a changed signing identity.
Nightly release notes use GitHub-generated changelogs. Installation guidance and known
limitations are documented in [`qt-nightly-release.md`](qt-nightly-release.md).

The inventory counts include AppImage sidecars as assets:

| Inventory | Assets | Manifests | Other files | Total files |
| --- | --- | --- | --- | --- |
| Signed nightly | 14 | 14 | 2 | 30 |
| Signed candidate | 16 | 16 | 7 | 39 |
| Promoted stable | 15 | 15 | 2 | 32 |
| Signed candidate (v1.0.7) | 14 | 14 | 7 | 35 |
| Promoted stable (v1.0.7) | 13 | 13 | 2 | 28 |

Nightly and stable each include `RELEASE-INFO.json` and `SHA256SUMS` as their other
files. The nested candidate retains six platform `SHA256SUMS` files, one per Linux,
Windows, and macOS architecture, plus `RELEASE-CANDIDATE-INVENTORY.txt`. Flatpak
artifacts do not add checksum files. The candidate inventory covers all other files
(38 normally, 34 for v1.0.7). The nightly checksum file covers 29 files; the promoted stable
checksum covers 31 normally and 27 for v1.0.7.

These counts follow `nightly_release.py`, the candidate workflow's inventory step,
and `promote_candidate.py`. Recheck the package list and generated inventories with
fixture-only signing keys:

```sh
PYTHONPATH=opennow-qt/tests python3 -m unittest \
  test_nightly_release test_signed_nightly_release test_candidate_promotion
```

Nightly macOS packaging enables `OPENNOW_MACOS_ADHOC_SIGN`. Qt deployment signs nested
code with `macdeployqt -codesign=-`, then the final install script seals the complete
bundle with the target's stable `io.github.opencloudgaming.OpenNOW` identifier. This
explicit final seal avoids inheriting a linker's temporary Mach-O identifier. Packaging
fails if `codesign --verify --deep --strict` fails after deployment. Both relocated
DMG and validation-ZIP bundles must also pass strict verification and report the same
bundle identifier, `Signature=adhoc`, and `TeamIdentifier=not set` before any smoke test.
Ad-hoc sealing provides no publisher identity or notarization; release warnings remain
in place. This option is off by default and does not change production candidate signing.

The updater pins the repository, release-download URL, platform/architecture, asset
name, manifest signature, declared size, and SHA-256 digest before atomically staging
anything executable. It re-hashes the staged file immediately before install.
AppImage replacement keeps a `.previous` rollback copy and restores it if the updated
image cannot restart; native installers remain responsible for their platform rollback.
Switching stable/nightly channels on macOS can require a manual installation: macOS
signing identities intentionally differ. Do not relax those checks to turn cross-channel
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
