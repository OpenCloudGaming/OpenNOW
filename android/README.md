# OpenNOW Native Android

This folder is a standalone Android Studio project for the native Kotlin / Jetpack Compose OpenNOW target.

Open it from Android Studio with **File > Open > `OpenNOW/android`**. Android Studio will install/use the required Gradle, Android SDK, CMake, and NDK components from the project configuration.

## Build Targets

- `:app:assembleDebug` builds a debug APK.
- `:app:assembleRelease` builds the direct-distribution release APK with APK update support.
- `:app:bundleRelease` builds the Google Play Android App Bundle. This task removes `REQUEST_INSTALL_PACKAGES` and disables APK self-updates so Play installs use Google Play's update mechanism.

Release and debug builds include `arm64-v8a`, `armeabi-v7a`, and `x86_64`. The `armeabi-v7a` slice supports 32-bit ARM phones and 32-bit Android TV firmware. OpenNOW recommends 720p/30 FPS/12 Mbps for 32-bit processes and memory-constrained TVs, and warns when a custom profile exceeds that recommendation without overriding the user's selection.

## Cloud services in APK builds

Direct APKs offer GeForce NOW, Boosteroid and Xbox Cloud Gaming in the same Store, Library
and Settings screens. Sign in to GeForce NOW first, then use **Settings → Accounts → Add account**
to connect Boosteroid or Xbox Cloud Gaming. Each service
keeps separate credentials, catalog and streaming sessions.

Select **Xbox** and enter the displayed code on Microsoft's device sign-in page. OpenNOW
stores a refresh token encrypted with Android Keystore. The Store uses the signed-in Xbox
cloud catalog. Library includes recent games, entitled titles and local selections. Adding or removing games
changes only this device's Library. A physical controller or OpenNOW touch gamepad can be used
during play. Back opens the stream menu. Xbox eligibility and availability are determined by
Microsoft. This unofficial client is unaffiliated with Microsoft.

The Xbox transport adapts [open-xCloud](https://github.com/DarkevilPT/open-xCloud).
See [license notices](app/src/sideload/assets/licenses/open-xCloud-NOTICE.txt).

Google Play bundles omit both additional provider implementations.
For custom bundle tasks, pass `-Pdistribution=play-store`.

## Ads and appearance customization

The handset and tablet Store and Library request a compact Native Advanced ad when the tab is
visible. Space UI has a top Library ad and inline ads in the Library and expanded Discover grid.
Inline slots fall after complete rows at least 30 games apart and stay collapsed until filled.
Catalog requests are limited to two concurrent loads and ads scroll with the content.
Top cards share the **Store** ad unit, and inline catalog cards use a separate native ad unit.
Set both units' media type to **Image** in AdMob. Release builds request OpenNOW's live units after
Google's consent SDK allows it. Debug builds default to Google's sample units.
Use `./gradlew :app:assembleDebug -PadMobLive=true` when a debug APK needs the live units.
Configure the app's consent messages in AdMob's **Privacy & messaging** before shipping.
Catalog ads prefetch and can appear while users scroll. The Store and Library can show ads while a
queue is minimized, unless NVIDIA requires a sponsor ad. Catalog ads pause during rig setup,
connection, and gameplay.

The diagnostic export includes `parser.adDelivery` counters since process start. Check `setup` for
consent or initialization failures and each placement for load and impression callbacks. `NoFill`
means the SDK reported no inventory. `Deferred` means the app skipped dispatch after building the
loader. `Request` counts app-initiated attempts only, so automatic banner refreshes can produce
additional callbacks. A loaded ad may go unseen if the user leaves or never reaches its row.

On phones and tablets, one completed opt-in **Colours** rewarded ad unlocks colours and
backgrounds for that installation in Settings and first-run setup. The unlock and the startup
notice dismissal survive restarts, updates, and settings resets. Android TV keeps its appearance
controls available because the ads SDK does not support it.
In AdMob, enable only video for **Colours** and turn off ad pods to limit a rewarded impression
to one video.

## Release Notes and First-Install Defaults

- Edit `changelogs.json` in this folder for each version code. See `docs/changelogs.md` for the note format.
- Edit `app/src/main/java/com/opencloudgaming/opennow/FirstInstallDefaults.kt` for settings on a new installation. Its shared values and separate APK/Play profiles include comments with available options. Saved settings are not replaced on update.
- Video output defaults in that file select direct MediaCodec SurfaceView for APK builds and WebRTC MediaCodec/EGL textures for Play Store builds. Settings → Stream → Video → Video output allows an explicit override, preserved across presets and updates. Missing choices in older settings follow the build default; HDR and texture-only features retain their compatibility paths.

## APK Update Manifest

APK and debug builds check `https://api.printedwaste.com/releases/opennow/latest` and can download the returned APK. App Bundle builds installed from Google Play detect `com.android.vending` as the install source and do not check, download, or install APK updates. The manifest should look like this:

```json
{
  "versionCode": 7,
  "versionName": "0.5.2",
  "apkUrl": "https://api.printedwaste.com/release-files/opennow/app-release.apk",
  "artifactUrl": "https://api.printedwaste.com/release-files/opennow/app-release.apk",
  "sha256": "optional lowercase apk checksum",
  "releaseNotes": "Short notes shown in Settings\nSecond line"
}
```

`apkUrl`, `artifactUrl`, or `url` may point at the APK. `releaseNotes` may use real newlines or literal `\n` separators. The app compares `versionCode` against its installed build and asks Android's package installer to confirm the downloaded APK.

## Localization

Android translations live in `app/src/main/res/values-*/strings.xml`. The default English resources also include the Android sections of `../locales/en.json`, generated during the build; localized overrides for those keys belong in the Android XML files. Crowdin manages the separate desktop translations in `../locales/*.json`.

For translators, use **`translations/strings.xml`**, the complete English Android source (including the generated keys missing from `app/src/main/res/values/strings.xml`). Refresh it with `python3 scripts/export_translation_source.py` whenever either English source changes; `python3 scripts/export_translation_source.py --check` detects a stale export. This file is outside `app/src/main/res` to avoid duplicate resources at build time. Put translated strings in the appropriate `values-*/strings.xml`, not in this English export; absent translations fall back to English until reviewed.

Run `python3 scripts/check_translations.py` from this folder to check every supported language for missing strings and plurals, duplicate keys, empty values, and mismatched format arguments. Also run `npm --prefix ../opennow-stable run locales:check` and `./gradlew :app:processDebugResources` after translation changes.

## Runtime Notes

Settings > Advanced > Experiments includes **Slide + Direct click (experimental)**.
It defaults off. With Finger mouse and Direct click enabled, slides
move the cursor relatively and two completed taps within 320 ms in the same area send one click at
the second tap's screen position. Single taps, holds, and tap-then-slide gestures do not click.
Two-finger scrolling is preserved; keyboard & mouse overlay buttons retain ownership of clicks.
Native touch and physical mouse input keep their existing behavior.

- UI is native Compose.
- GFN auth, catalog, subscription, CloudMatch session creation/polling/claim/stop, signaling, and input packet behavior are implemented in Kotlin from the Electron project contracts.
- Streaming uses Android WebRTC plus hardware MediaCodec probing. The bundled `opennow_native` JNI library exposes native runtime diagnostics and keeps the NDK/CMake path wired for media-sensitive code.
- Queue ad metadata is preserved in `SessionInfo`; ad playback can use the included Media3 dependency when the server returns an ad media URL.

## Experimental NVST

Settings > Advanced > Experimental streaming > NVST transport selects the native transport
ported from dev commit `3002e5c67`. NVST defaults off for all distributions. On the first 1.6.4
launch, a persisted migration also switches off the previous automatic APK opt-in. Users can
enable the experiment again afterward; that choice survives subsequent launches and upgrades.
The choice applies when attaching a stream; changing settings does not replace a running transport.
Resolution choices, server allocation metadata, and reconnects cannot enable NVST. With NVST off,
the 1376x640 phone profile requests WebRTC on both CREATE and RESUME. If an existing session only
supports native transport, OpenNOW reports the mismatch and retains the cloud session instead of
attaching with NVST.

The NVST runtime performs RTSP-over-WebSocket negotiation, authenticated SRTP UDP video with
FEC/NACK recovery, Opus audio, and native SCTP keyboard/mouse/gamepad input. Android keeps its
hardware decoder and renderer. Input and encoded-media queues are bounded. Reconnects retain the
cloud session; only the existing explicit End Session action owns cloud-session termination.

Microphone upstream uses plain 48 kHz Opus with 10 ms mono frames on the encrypted bundle.
Capture follows microphone permission, foreground-service, mute, and attachment lifecycle.
Muting releases the recorder and revokes pending microphone packets. Native game touch uses reliable
control messages, and received rumble uses the existing vibration switch and controller/device routing.
On-screen gamepad and touch mouse continue to use ordinary gamepad/mouse packets. A previously allocated WebRTC session might not provide an NVST endpoint;
the app reports this and retains that session rather than terminating or replacing it.

Building now requires Python 3, CMake, Cargo/Rust (via rustup recommended), and Android Rust targets:

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
./gradlew :app:assembleDebug
```

Gradle builds the pinned Rust sources for all four packaged ABIs using its NDK, including statically linked Opus, with 16 KB ELF
page alignment. No precompiled NVST binaries are downloaded. The initial build downloads crates;
later builds reuse Cargo and Gradle outputs. `CARGO` can select an alternative Cargo executable.

Protocol validation: `cargo test --manifest-path nvst/Cargo.toml --workspace`.
Live GFN playback, touch/controller hardware, HDR output, and network-loss recovery still need
physical-device verification. Source provenance and Android-specific differences: `nvst/UPSTREAM.md`.
