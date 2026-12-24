# Set up signed Qt releases

This fork has its own update key, recorded in
`opennow-qt/packaging/update-public-key.base64` (`GsxSQqGrpFcvP+AMUdRKoTK3EMRHl8K4SwHrDxVlvUs=`),
and signs macOS releases with the Developer ID of Apple team `VAGCTK9TAN`. Reuse both for
future releases. The key-generation procedure below is for initial provisioning, not
replacement of deployed trust. Releases are published by pushing a `vX.Y.Z` tag; see
[Qt releases](qt-release.md).

Use this guide for [volturine/OpenNOW](https://github.com/volturine/OpenNOW), the Qt desktop app.
It does not configure the separate `OpenNOW-Mac` Swift app or the iOS app. Configure the release credentials before pushing the first release tag.

## Choose the signing identities

1. Keep one Ed25519 update-signing key for all supported platforms. OpenNOW pins its
   public key in each build and rejects packages without a valid sibling manifest.
2. For macOS, use an Apple Developer Program membership and a Developer ID Application
   certificate. This fork uses team `VAGCTK9TAN`; use the same team for later releases,
   because the update helper refuses a macOS update signed by a different team. Do not change the Qt bundle
   identifier, `io.github.opencloudgaming.OpenNOW`.
3. For Windows, keep the default `windows_signing_mode=unsigned`; this fork's Windows packages
   are unsigned. Ed25519 update manifests are still required. For optional Authenticode,
   choose a publicly trusted signing provider before buying a certificate and select
   `windows_signing_mode=authenticode`. The current workflow accepts a PFX with its private key.
   Newly issued public code-signing certificates normally require non-exportable keys
   in a hardware token, HSM, or cloud signing service. Those services need a provider
   integration in the workflow; do not try to export a protected private key into a PFX.
4. For Linux, use the Ed25519 manifests for OpenNOW's built-in updater. No paid platform
   certificate is required. This does not create an APT repository or sign its metadata.

If you later add Windows Authenticode signing, consider [Azure Artifact Signing][windows-signing] if your
publisher is eligible. Microsoft's current eligibility includes organizations in the
US, Canada, the EU, and the UK, and individuals in the US and Canada. Otherwise, choose
a CA with a CI-compatible hardware-backed signing service. Confirm eligibility and
integration requirements with the provider before purchase. Neither option guarantees
that a new release immediately avoids SmartScreen reputation warnings.

## Create the protected GitHub environments

1. In this repository, open **Settings → Environments**.
2. Create `qt-production-release` for the platform certificates and notarization key.
3. Create `qt-update-signing` for the update-signing seed only.
4. Restrict both environments to `v*` tags (deployment branches and tags → selected tags).
   This fork configures no required reviewers, so a pushed tag publishes without an approval
   step. For extra hardening, you can enable **Required reviewers** on both environments; each
   release then waits for approval before it can read their secrets. "Prevent self-review" blocks
   every deployment when you are the only reviewer; turn it on only once a second reviewer
   exists. Disable administrator bypass where the repository plan permits it.
5. Retain the separate signing jobs as described in
   [Activate update signing](update-signing-setup.md#configure-the-protected-signer).
   They must never execute downloaded packages, share build caches, or run pull-request builds.
   No manually registered signing runner is required.

Refer to [the secret table](qt-release.md#environments-and-secrets)
for the exact secret names. Store private values in environment secrets, not workflow
inputs, repository files, build logs, or chat. Base64 encoding does not encrypt a key.
The Apple secrets used by `OpenNOW-Mac` have different names and are not automatically
available to this repository.

## Generate the update key once

Use OpenSSL 3 on a trusted machine outside CI. Do not run this inside the checkout.
Keep an encrypted offline backup before adding the seed to GitHub.

```sh
set -euo pipefail
umask 077
mkdir "$HOME/opennow-update-key"
cd "$HOME/opennow-update-key"
openssl genpkey -algorithm ED25519 -out private.pem
openssl pkey -in private.pem -outform DER -out private.der
openssl pkey -in private.pem -pubout -outform DER -out public.der
test "$(wc -c < private.der)" -eq 48
test "$(wc -c < public.der)" -eq 44
tail -c 32 private.der | openssl base64 -A > private-seed.base64
tail -c 32 public.der | openssl base64 -A > public-key.base64
```

Add the contents of `private-seed.base64` as `OPENNOW_UPDATE_ED25519_PRIVATE_KEY` in
`qt-update-signing`. Use the contents of `public-key.base64` as the build's
update public key (`opennow-qt/packaging/update-public-key.base64`). The public key is safe to share. The private seed is not.
Do not generate a new key for each release. Follow the rotation rules in
[the update-signing contract](update-signing.md#release-key-boundary).

## Configure Apple signing and notarization

1. On your Mac, open **Keychain Access → Certificate Assistant → Request a Certificate
   From a Certificate Authority** and save a certificate signing request.
2. As your Apple team's Account Holder, open **Apple Developer → Certificates,
   Identifiers & Profiles → Certificates**. Create a **Developer ID Application**
   certificate using that request, download it, and install it on the same Mac.
3. In **Keychain Access → My Certificates**, export the certificate and its private key
   as a password-protected `.p12`. A `.cer` without the private key cannot sign builds.
4. Add its base64 encoding, on one line, as `OPENNOW_MACOS_DEVELOPER_ID_P12_BASE64` and the
   export password as `OPENNOW_MACOS_DEVELOPER_ID_P12_PASSWORD` in `qt-production-release`.
   The password must not be empty.
5. Run `security find-identity -v -p codesigning` on that Mac. Add the exact
   `Developer ID Application: <name> (VAGCTK9TAN)` identity as `OPENNOW_MACOS_SIGN_IDENTITY`.
6. In **App Store Connect → Users and Access → Integrations → App Store Connect API →
   Team Keys**, create a key authorized for notarization. Download its `.p8` private key
   and retain an encrypted backup. Apple allows only one download of the private key.
7. Add the base64-encoded `.p8` as `OPENNOW_APPLE_API_KEY_BASE64`. Add its Key ID as
   `OPENNOW_APPLE_API_KEY_ID` and Issuer ID as `OPENNOW_APPLE_API_ISSUER_ID`.

On macOS, these commands create base64 files without printing their contents:

```sh
umask 077
openssl base64 -A -in DeveloperID.p12 -out DeveloperID.p12.base64
openssl base64 -A -in AuthKey.p8 -out AuthKey.p8.base64
```

Use a Developer ID Application certificate, not an Apple Development or Mac App Store
distribution certificate. The current DMG packaging does not need a Developer ID Installer
certificate. See Apple's [certificate instructions][apple-certificates] and
[notarization workflow][apple-notarization].

## Configure Windows signing

No Windows signing secrets are needed for the default `windows_signing_mode=unsigned`.
The ZIP payload still passes deployment-integrity and standalone update-helper checks.
The isolated signer still creates and verifies every Ed25519 update manifest. Windows may show
SmartScreen or unknown-publisher warnings because this mode supplies no Authenticode publisher
identity. It does not change Apple signing or notarization requirements.

If you already have an appropriate exportable signing identity supported by the current
workflow, add its base64 PFX as `OPENNOW_WINDOWS_SIGNING_PFX_BASE64` and its password as
`OPENNOW_WINDOWS_SIGNING_PFX_PASSWORD` in `qt-production-release`, then change
`windows_signing_mode` to `authenticode` in `qt-release.yml`. Missing credentials or failed signing stop the release;
the workflow never silently downgrades that request to unsigned.

If your provider uses a hardware token, HSM, or cloud signing account, stop before enabling
the production workflow in `authenticode` mode. Integrate that provider's supported signing command and authentication
first. Preserve the existing binary allowlist, timestamping, signature verification, and
extracted ZIP checks. A self-signed certificate can test the mechanics but does not
provide a publicly trusted Windows publisher identity.

## Publish the first signed release

1. Push `main` to the fork.
2. Run `git tag vX.Y.Z && git push fork vX.Y.Z` on a `main` commit. The tag is the release
   version; it must be newer than every release the fork has published (the run checks). `opennow-qt/CMakeLists.txt` does
   not need a bump.
3. The run needs no approval unless you enabled required reviewers. The signer checks that the
   private seed matches the embedded public key. Windows stays unsigned unless you configure the
   optional Authenticode path.
4. The workflow publishes the release itself. Verify it, and test updating between two signed
   versions on each supported platform before declaring automatic updates ready. Do not replace
   an existing version's packages. See [Qt releases](qt-release.md) for what runs and what to do
   if a run fails.

Push only the tag you mean to release, never `git push --tags`: upstream's tags are on `main`
too, so one newer than the fork's latest release would be published.

The updater reads GitHub Releases from `volturine/OpenNOW`. Linux DEB installation can require administrator approval.
OpenNOW checks automatically when enabled, can download automatically when opted in, and
requires confirmation before applying an update and restarting. It does not silently quit
an active stream to install an update.

Upstream OpenNOW builds pin upstream's key and read upstream's releases, so they never update
to this fork. Users of upstream builds, or of any build without this fork's key, must manually
install the first fork release once. On macOS, moving between differently signed builds
(upstream's Developer ID, this fork's Developer ID, or an ad-hoc test build) always needs a manual
install, because the update helper requires the same signing identity. Later
releases can use the built-in updater. Never bypass signature verification to bootstrap trust.

[windows-signing]: https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options
[apple-certificates]: https://developer.apple.com/help/account/certificates/create-developer-id-certificates
[apple-notarization]: https://developer.apple.com/documentation/security/customizing-the-notarization-workflow
