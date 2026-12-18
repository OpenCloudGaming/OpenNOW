# TestFlight builds

This fork ships its TestFlight builds with [`BuildScripts/testflight.sh`](BuildScripts/testflight.sh). It archives the app in Release under your own Apple team and bundle ID, uploads it to App Store Connect, and leaves the committed team and bundle IDs untouched. The comment at the top of the script lists its inputs (`IOS_TEAM_ID`, `IOS_BUNDLE_ID`, optional App Store Connect API key, and the optional `IOS_REPORTS_REPO` / `IOS_REPORTS_TOKEN` that decide where the build sends problem and session reports; without both, the build sends none).

## On every push to main

[`.github/workflows/ios-testflight.yml`](../../.github/workflows/ios-testflight.yml) runs the same script on Blacksmith's macOS 27 runner (Xcode 27) whenever a push to `main` changes `ios/`, and can be started by hand from `main`. One upload runs at a time. Its secrets live in the `ios-testflight` environment, which only deploys from `main`: the App Store Connect API key (`OPENNOW_APPLE_API_KEY_BASE64`, `_ID`, `_ISSUER_ID`), an Apple Development certificate made for CI (`OPENNOW_IOS_DEVELOPMENT_P12_BASE64`, `_PASSWORD`; it expires 2027-12-18) and `OPENNOW_IOS_REPORTS_TOKEN`. The upload re-signs the archive with Apple's cloud-managed distribution certificate, so no distribution certificate is stored.

## Xcode Cloud

Xcode Cloud can do the same on every push. Upstream [OpenCloudGaming/OpenNOW](https://github.com/OpenCloudGaming/OpenNOW) runs its own Xcode Cloud product on its `kief5555/ios` branch; that product and its App Store Connect app belong to upstream. To use Xcode Cloud with this fork, connect `volturine/OpenNOW` (or your own fork) to an App Store Connect app under your team. Apple manages signing and uploads, so GitHub signing secrets and an App Store Connect API key are unnecessary.

Workflow configuration:

| Setting | Value |
| --- | --- |
| Name | iOS TestFlight |
| Repository | `volturine/OpenNOW` (or your fork) |
| Project | `ios/OpenNOWiOS/OpenNOWiOS.xcodeproj` |
| Start condition | Branch Changes → Custom Branches → `main` |
| Files and folders | Start a Build If Any File Changes |
| Auto-cancel builds | Off, so another push does not cancel a queued/running build |
| Environment | Latest Release Xcode 27 and compatible macOS |
| Required action | Archive → iOS → scheme `OpenNOWiOS` → App Store Connect |
| Optional post-action | TestFlight Internal Testing → your internal tester group |

The Archive action signs and uploads the app to App Store Connect for TestFlight processing. The post-action distributes successful builds to a selected tester group. External groups may require Beta App Review; a public App Store release still requires submission for review.

Xcode Cloud automatically increments its build number for each new build. Set the first one above any build already uploaded to that app under **Product Settings → Build Number → Next Build Number**. The app and widget both use `$(CURRENT_PROJECT_VERSION)`. Marketing version remains the checked-in `MARKETING_VERSION`; no version-only commits or extra push loops are needed.

`ci_scripts/ci_post_clone.sh` verifies and extracts the checksum-pinned native library ZIP committed under `Frameworks/` before Xcode builds. This step is offline and does not depend on another repository or GitHub release downloads. Keep it executable and beside `OpenNOWiOS.xcodeproj`. Without this step, a clean cloud checkout is missing the ignored OpenSSL and usrsctp XCFrameworks.

Check that the first cloud run lists the expected branch and pushed commit, completes its archive/upload, and appears in TestFlight after Apple processing. A successful unsigned local archive verifies compilation and matched versions, but does not prove Apple signing or upload acceptance.

If App Store Connect says an updated Apple Developer Program agreement is required, the Account Holder must review and accept it. If the web editor reports no shared schemes, configure the workflow from Xcode with this project open using **Integrate → Create/Manage Workflows** and select its shared `OpenNOWiOS` scheme.

References: [Apple workflow setup](https://developer.apple.com/documentation/xcode/configuring-your-first-xcode-cloud-workflow), [distribution workflows](https://developer.apple.com/documentation/xcode/creating-a-workflow-that-builds-your-app-for-distribution), [custom build scripts](https://developer.apple.com/documentation/xcode/writing-custom-build-scripts).
