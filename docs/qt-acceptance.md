# OpenNOW Qt acceptance runbook

This runbook turns the remaining migration gates into reproducible evidence. A development-host
smoke test is not release acceptance. The legacy Electron source has been removed, but release
acceptance still requires every row to be executed on the named hardware, the artifacts to be
reviewed, and the staged rollout to complete.

## Windows update scheduling

Windows startup defaults `QT_D3D_NO_VBLANK_THREAD` to `1` before creating the Qt
application. An explicitly supplied value is preserved. This disables Qt's DXGI
vblank notification thread, not D3D11 presentation vsync or the threaded render loop.

On the tested RTX 3080 with Qt 6.11.2, the notification path stopped delivering window
update requests after the first frame. The window remained active and exposed, but
FrameAnimation stayed at frame zero and Game Mode entry could not finish. Disabling
that notification path restored normal animation on the unchanged executable while
retaining the threaded renderer and its vsync animation driver. Switching to the
basic render loop also avoided the failure, but is not the production workaround.

When checking this path, use a native Windows window. The offscreen platform can fail
the explicit adapter-selection precondition before any layout workload starts. Set
`QT_FORCE_STDERR_LOGGING=1` to capture Qt diagnostics from the GUI executable.

## Windows stream pacing and Cloud G-Sync

Rebuild Qt and the embedded streamer together with FFI ABI 18. The Windows main window
requests an opaque surface so Qt can use an HWND flip swapchain rather than requiring
alpha composition. Internal QML overlays remain on the same video surface.
Windows startup defaults `QT_QPA_UPDATE_IDLE_TIME` to `0` before Qt creates the
application, preserving explicit overrides. This removes Qt's extra update-request idle
timer delay while retaining coalesced requests. It does not start a polling render loop.
Startup also defaults `QT_D3D_MAX_FRAME_LATENCY` to `1`, preserving explicit overrides. Qt
creates its swapchains with a limit of two, and lowering that on a live swapchain does not
take back the second slot of its waitable object, so frames kept queuing one refresh longer.
Startup also defaults `QT_DISABLE_AUDIO_PREPARE` to `1`, preserving explicit overrides. The
first `SoundEffect` otherwise makes Qt keep a silent stream open at the smallest audio period
the device offers, and Windows holds the processor at boost speed until the application exits.

During a stream, an active, exposed, fullscreen window on an adapter that supports tearing
shows each frame when it arrives, without VSync, as the official Windows app does. Waiting for
the refresh held every frame back by up to one refresh. This can show a tear line. Windowed mode,
focus loss and unsupported output retain VSync and request a maximum queue latency of one
through the Qt swapchain's waitable interface. The nonwaitable path limits the DXGI device
queue to one. Stream stop restores the original swap flags and latency settings. Cloud G-Sync
selects the same arrival-driven presentation; its eligibility additionally requires the
core-resolved feature and a matching NVIDIA output that reports VRR capability and a driver
request or enabled state. Eligibility is not proof of VRR scanout.
This does not implement NVIDIA's separate hardware-timed composition presenter or a
local Reflex Sleep/marker loop. Other platforms retain their existing presentation policy.

Timing-v5 feedback uses exact source-timestamp correlation and coherent DXGI presentation
statistics. Qt `frameSwapped` remains queued-presentation diagnostics, not scanout proof.
The rendering estimate uses measured CPU preparation/rendering time, not GPU service time.
Reports require supported, explicit server estimator settings and sufficient valid samples;
unsupported or ambiguous timing suppresses feedback instead of sending nominal FPS values.
See the [FFI timing contract](../native/opennow-streamer/crates/opennow-streamer-ffi/README.md#measured-presentation-feedback-introduced-in-abi-16).

Run the focused checks before hardware acceptance:

```sh
ctest --test-dir build/opennow-qt --output-on-failure -R 'opennow-(senderpacing|streampresentation.*|nativepresentation|nativeframegeneration|nativestreamruntime|streamvideo)-tests'
cargo test --manifest-path native/opennow-streamer/Cargo.toml -p opennow-streamer-transport presentation
```

On a Windows NVIDIA/VRR display, compare the same game, stream FPS, codec and color format
with frame generation and upscaling off. Check windowed/fullscreen operation, focus loss,
F3/Ctrl+G overlays, resizing, HDR changes, display migration, reconnect and session restart.
Inspect PresentMon presentation mode, cadence, repeated/dropped frames and latency, plus
the driver/display VRR indicator. Confirm that capability logs do not substitute for actual
VRR engagement. Check unavailable statistics and server feedback-mode changes without
inventing timing samples. Linux/offscreen smoke tests do not validate this hardware path.

### Verify sender-timed frames separately from local VRR

Use a matching Qt executable and ABI-18 native library. Disable frame generation for the
comparison. Keep the game, resolution, codec, color format, bitrate and display mode unchanged.

For recognized normal NVST frame prefixes, inspect the `Sender frame pacing` diagnostic.
`metadata=correlated` means that a unique decoder timestamp matched the sender metadata.
It does not mean that the server accepted Cloud G-Sync. `sender_paced=1` requires a nonzero
per-frame `0x200` flag. A frame without that flag retains immediate, latest-frame presentation.
The first I-frame alone cannot establish the mode used by later frames.

For sender-paced frames, compare changing source cadence rather than expecting a constant
selected FPS. Qt derives deadlines from capture-counter deltas, with a separate extension-clock
fallback when the primary counter is zero. It retains at most one unrecorded frame and wakes
through a GUI timer without sleeping on the GUI or render thread. Clock-source changes,
backward timestamps, epoch changes and long stalls reset the timing anchor. The maximum
future wait is two observed source intervals, capped at two 30-FPS intervals. This does not
reproduce NVIDIA's full native frame queue or recover frames lost by the latest-wins mailbox.

Check `senderTimingFrames`, `senderPacedFrames`, `senderDeferredFrames` and
`senderFramePending` in the swap diagnostics. Repeat with F3 and Ctrl+G overlays open,
in windowed and fullscreen modes, and after minimizing, resizing, reconnecting and restarting.
The presenter and transport must stay alive across local overlays. Optional interpolation
does not run on a sender-paced frame, so it cannot replace that frame's timing with its own clock.
With FSR enabled and interpolation disabled, `fsrResourceGeneration` must remain unchanged
across sender-paced frames of the same size and format. It counts successful FSR resource
creations over the render callback's lifetime, including valid rebuilds after graphics changes.

The explicit NVIDIA `SetVRRState` request is not enabled. Its private ABI does not establish
baseline restoration or safe backbuffer replacement. The existing DXGI eligibility path remains
separate from this sender-timing path and does not prove VRR scanout.

## FSR 1 upscaling on Windows and Linux

Stream settings and onboarding offer Off or FSR 1 on Windows and Linux. macOS retains
MetalFX. FSR 1 runs AMD's EASU spatial upscaler and optional RCAS sharpening on the existing
GPU video textures. Clarity controls sharpening; zero disables RCAS, not EASU. This does not
change the requested stream resolution or frame rate. Noise Reduction remains MetalFX-only.

FSR 1 applies only when enlarging SDR video on D3D11 or Vulkan. HDR, native-size video,
downscaling, and unsupported resources retain normal scaling. It adds GPU work and can
emphasize compression artifacts, so compare it with Off on the same stream before enabling
it permanently.

After building, run the settings and presenter checks:

```sh
ctest --test-dir build/opennow-qt --output-on-failure -R 'fsrupscaler|qml-upscaling|qml-onboarding|opennow-streamvideo-tests'
cargo test --manifest-path native/opennow-core/Cargo.toml upscaling
```

On Windows D3D11 and Linux Vulkan hardware, enlarge an SDR stream and switch between Off
and FSR 1 at Clarity 0 and 15. Check windowed and fullscreen modes, display-scale changes,
F3 statistics, and Ctrl+G overlays. Repeat with frame generation enabled and after a session
restart. Confirm that video and audio continue, pointer mapping follows the viewport, and
HDR and native-size video remain unchanged. Synthetic tests do not establish live GPU cost
or image quality on these devices.

## Stream Stats V2 visual check

After building the Qt application, run:

```sh
ctest --test-dir build/opennow-qt --output-on-failure -R 'stream-stats|streamtoasts|queue-drops|frame-generation-stats|fullscreen.*stats'
bash scripts/capture-qt-stream-stats.sh build/opennow-qt/opennow-qt build/stats-v2-captures
```

The capture script renders compact, expanded, degraded, 1.5× scale, and controller/packet-loss
toast states using synthetic telemetry, without an account or a live session. Compare them with
OpenNOW Socket → Desktop Renew → Renew 08 and Renew 09a–c in Paper. These images verify layout,
not network quality or hardware decode. Unsupported FEC recovery and decoder queue values are
not populated from the design's example numbers. The bitrate bar divides measured Mbps by the
prepared session's allocation and clamps its fill to 0–100%.

## Steam Deck mouse latency measurements

Compare OpenNOW and the official client on the same display output, codec, resolution,
stream FPS and game settings. Record the requested FPS separately from measured stream
FPS and display refresh. A requested 90 FPS stream on a 60 Hz output does not establish
that either client receives 90 FPS or that a presentation queue is growing.

While the cursor feels delayed, capture F3 and export diagnostics before stopping the
session. Include Desktop or Game Mode, windowed or fullscreen, frame-generation state,
the mouse model and its actual report rate. `/sys/module/usbhid/parameters/mousepoll=0`
is a driver override value, not a measurement of the mouse's report rate.

The embedded NVST input path writes payload-free `INFO input-timing` JSON summaries
to `native-streamer.log` at most once per one-second telemetry interval while mouse
input is being submitted. The existing bounded asynchronous logger persists these
summaries for an export after stopping, subject to log rotation or diagnostic-queue
pressure. No pointer coordinates, button states or key values are logged.

`relative` and `absolute` are separate; an unsampled mode is null. `submitted` counts
transport-submission calls returning success in that interval. `windowSamples` is bounded
to the latest 256 measured submissions per mode. `captureToTransportSubmitMs` reports
nearest-rank p50, p95 and maximum over that window, using the original capture time
even after an input-readiness retry. Windows native capture timestamps originate in
the capture owner; Qt mouse timestamps originate when FFI enqueues the event, after
Qt delivery. These are not hardware-to-network or end-to-end latency measurements.

This stage includes native input-queue residence, polling and the transport submission call.
Transport success does not prove admission or delivery: motion may be discarded under
pressure, which the existing `nvst-input admission dropped_motion` logs report separately.
It excludes OS/compositor-to-Qt delivery, the transport worker's pending SCTP queue,
network delivery, host input processing and scanout. Decoder residence and Qt
submit-to-swap are separate stages and cannot fill those gaps. In particular,
submit-to-swap is not input-to-photon latency. Low capture-to-submission measurements
rule out only that measured stage, not the reported cursor delay.

Account-free checks:

```sh
cargo test --manifest-path native/opennow-streamer/Cargo.toml -p opennow-streamer-core mouse
QT_QPA_PLATFORM=offscreen build/opennow-qt/opennow-streamvideo-tests absoluteMouseReportsDoNotWaitForAFrame
```

The synthetic timing tests inject capture and queue times. The Qt test dispatches
mouse-report bursts through the real window into fake native operations without
processing a rendered frame, in windowed and fullscreen modes with capture enabled
and disabled for overlays. These checks do not reproduce SteamOS, physical mouse
reporting, VA-API decode latency or a GFN session.

## Check existing-session recovery

Run the orchestration and protocol regression tests:

```sh
ctest --test-dir build/opennow-qt --output-on-failure -R 'embedded-orchestration|qml-session-resume'
cargo test --manifest-path native/opennow-core/Cargo.toml cloudmatch::tests
```

After building the app, capture the different-game confirmation without signing in:

```sh
build/opennow-qt/opennow-qt --smoke-test --allow-multiple-instances \
  --desktop --route inserting --reduced-motion --smoke-width 960 --smoke-height 640 \
  --smoke-session-resume conflict --screenshot /absolute/path/session-conflict.png
```

Replace `conflict` with `unavailable` to check the session-limit retry screen, or with
`resuming` to check the reconnect message. Repeat in console mode by replacing
`--desktop` with `--console`. These fixtures use synthetic sessions and do not connect
to NVIDIA or prove live resume behavior.

Use `finished` or `not-found` to inject an authoritative terminal response after a
native error and an exhausted recovery episode. Both fixtures must clear the active
seat, return to game detail, and leave no claim pending. The recovery protocol tests
separately verify that authentication errors and transport EOF do not count as a
normal session end. Capture terminal cases at 960×640 and 1600×900 with the same
`--smoke-width`, `--smoke-height`, and `--screenshot` options.

With an authorized account, disconnect from a game without ending its cloud session,
restart OpenNOW, and select Play for the same game. Check that OpenNOW reconnects
without asking to create another session. Select a different game and verify that
Cancel preserves the running game, Return to game reconnects to it, and End game and
start new closes it only after you choose that action. Repeat with the session in a
different region and while the network is unavailable. A failed lookup must offer a
retry rather than create another session. Verify windowed and fullscreen presentation.

Run `ctest --test-dir build/opennow-qt --output-on-failure -R 'stream-recovery|language-settings|coreclient'`
for authentication changes during claim/preparation, stale recovery responses, rapid
settings edits, and settings event/response ordering. With a real account, repeat
reauthentication during a reconnect: recovery must either continue under the seat's
original account or wait for that account, without resuming a different account's seat.

With a PIN-protected saved account, restart the application and verify that the account
picker appears without activating that account. Enter its PIN to unlock it. During a
stream, restart only the core process and open **Saved accounts** from sign-in. Verify
that Accounts and PIN entry retain the same native video item, and that a successful
unlock returns to the stream. Repeat in windowed and fullscreen modes. An explicit
add-account flow must stay on sign-in rather than reopen the saved-account picker.

Run `cargo test --manifest-path native/opennow-streamer/Cargo.toml -p opennow-streamer-core decode_recovery_has_a_terminal_deadline_unless_output_resumes`
to inject permanently silent decoder feedback into the real engine loop. The failed
case must emit one terminal error and stopped status after its recovery grace; resumed
output must keep the session connected. This fixture does not validate a physical
driver hung inside a codec call.

## Alliance login and stream negotiation

Run the native negotiation and Qt orchestration checks before testing an affected provider:

```sh
cargo test --manifest-path native/opennow-streamer/Cargo.toml -p opennow-streamer-core nvst_rtsp
ctest --test-dir build/opennow-qt --output-on-failure -R 'embedded-orchestration|alliance|auth|stream-recovery'
```

Verify provider-list timeout recovery, a fresh login after an expired device challenge,
and adding another provider account while already signed in. A failed profile switch must
leave the original account active and show an error on the account page. Test both desktop
and console modes; synthetic account fixtures do not prove a provider accepts login.

Video SETUP walks control-URI and Transport forms until the first 200 and
stops there: live alliance rigs accept the first SETUP but poison the session
once further forms are tried (later rounds degrade to pure 400s and ANNOUNCE
is then rejected), while a single SETUP followed by ANNOUNCE succeeds. When
that first 200 carries no usable video endpoint, the same form is re-issued
on a bounded pace (3s pauses, at most 3 extra rounds inside the 20s request
budget) in case the rig's video streamer is still starting. Pure rejections
still fail fast without retries. If no round yields a peer but the seat
advertises a CloudMatch bundle peer, negotiation proceeds with it (logged as
`video-peer-fallback`) instead of failing a seat whose signaling is otherwise
healthy; without one, `missing-video-peer` remains the terminal negotiation
error, not a reason to repeatedly reclaim the same seat. Unsupported legacy
transport is also terminal. Transient network failures retain the existing
bounded session recovery.

For a partner that still cannot start, reproduce once and export diagnostics. Keep the
`video-setup` and `video-setup-transport` lines. They describe response status, field
presence, source/port shape, quoting and key spacing without logging raw addresses,
credentials or Transport values. Do not add unredacted headers or SDP to bug reports.
The field-shape diagnostics distinguish a parser incompatibility from missing server
metadata; a SETUP `200` alone does not prove that an endpoint was negotiated.

Confirm login, catalog load, launch through the first video frame, stop, and reconnect
with the affected provider before claiming its compatibility issue is fixed. Repeat
with an NVIDIA account to check the unchanged first SETUP request. Passing synthetic
fallback and parser tests is not a substitute for this live check.

## Test WebRTC compatibility

The experimental **WebRTC compatibility mode** switch is under desktop
**Settings → Network → Advanced → Transport**. It selects WebRTC before a new
session is allocated for either NVIDIA or alliance accounts. It does not convert
or end a running NVST game. NVST remains the default and the recommended option
for performance. The switch warns users to expect lower performance with WebRTC.

With the default codec of auto, this mode requests H.264, 8-bit 4:2:0 SDR,
at most 1920×1080, and at most 60 FPS, while an H.265 or HEVC codec setting
keeps the selected resolution, allows 10-bit 4:2:0, and allows up to 360 FPS.
It requires a direct UDP path. TURN gathering, microphone upload, clipboard text,
and native HID passthrough are not supported by this mode. The native decoder and
Qt video item remain the same as the NVST path.

After building, run the automated checks:

```sh
cargo test --manifest-path native/opennow-core/Cargo.toml
cargo test --manifest-path native/opennow-streamer/Cargo.toml --workspace
ctest --test-dir build/opennow-qt --output-on-failure -R 'embedded-orchestration|network-test|stream-recovery|streamvideo'
```

Repeat the live check with NVIDIA and alliance accounts:

1. End any existing game through the confirmation flow before changing protocols.
2. Read the performance warning, enable **WebRTC compatibility mode**, and launch a new game.
3. Confirm moving gameplay, audible sound, and working keyboard, mouse, and controller input.
4. Open F3 statistics and confirm that the transport is WebRTC. A connected socket or
   audible audio does not establish video health.
5. Open and close Ctrl+G, statistics, and the exit confirmation in windowed and fullscreen
   modes. Confirm that the same video surface continues and remote controls do not remain pressed.
6. Disconnect and reconnect the network. Confirm bounded recovery of the same seat, or an
   actionable terminal error that leaves the remote game available to resume.
7. Restart OpenNOW and resume the same seat. Confirm that its transport remains WebRTC.
8. End the game, disable compatibility, and launch another game. Confirm that NVST is restored.

Record the build commit, provider, region, negotiated profile, first-frame result,
input result, and recovery result. Do not publish authentication tokens, ICE passwords,
session IDs, or complete signaling messages. Local peer tests do not establish provider
interoperability, congestion feedback, or hardware presentation on a real provider seat.
The existing production live-acceptance verifier still requires NVST and must not be
used to claim that this experimental path passed release acceptance.

## Required live matrix

| Platform | Architecture | Window system | Required package |
| --- | --- | --- | --- |
| Windows 11 | x64 | Win32/DWM | The single executable |
| macOS | Apple Silicon | AppKit/Metal | Developer ID signed and notarized DMG/ZIP |
| Linux | x64 | X11 | AppImage and DEB |
| Linux | x64 | Wayland | AppImage and DEB |
| Linux | ARM64 | Native desktop session | AppImage and DEB |

Use an authorized test account with no production secrets in reports. Sign in interactively; do
not put NVIDIA credentials, refresh tokens, signing keys, or notarization passwords in command
arguments, logs, issue trackers, or acceptance artifacts.

The streamer is loaded by the Qt executable as an in-process Rust library. Platform decoders publish
native GPU frames through a bounded FFI mailbox; `StreamVideoItem` records conversion and
synchronization into the active QRhi command buffer and samples the imported texture in the Qt scene
graph. There is no child streamer process, child HWND or paired native video window. Acceptance must
still prove each platform's native texture import and synchronization on real hardware; the design
alone is not performance or zero-copy evidence.

## Custom library collections

Run `ctest --test-dir build/opennow-qt -R qml-collections --output-on-failure`
for the isolated 960- and 1440-pixel collection workflows in dark and light themes. These exercise the real
Qt library, collection editor, and state owner with a mock core transport, including
create/rename/delete, multiple membership, search/store/hidden filters, rejected
names, failed saves, and disconnect recovery. Persistence and validation are covered
by `cargo test --manifest-path native/opennow-core/Cargo.toml settings::tests`.

For visual evidence, run the built app with `--smoke-test --allow-multiple-instances
--desktop --route library --smoke-collections --reduced-motion --screenshot
/absolute/path/collections.png`. The collections in this screenshot are test-created;
new installations start with no collections. For a manual restart check, create a
collection using **New collection** or the sidebar **+**, add/remove games through
**Add to collection** in a game's context menu, restart, then rename and delete the
folder. Membership and names must survive restart, and deleting a folder must not
remove games from the library.

## Queue-drop reporting

Run `ctest --test-dir build/opennow-qt -R qml-queue-drops --output-on-failure`
for the 960- and 1440-pixel stats and session-report workloads. They exercise typed
video/audio/callback counters, sample-to-duration conversion, invalid inputs,
same-session reconnects, shutdown deltas, new-session reset, retained exports,
and the existing drop-metric visibility preference using a mock core transport.

For screenshots, run the built app with `--smoke-test --allow-multiple-instances
--desktop --route settings-streaming --smoke-queue-drops --reduced-motion
--screenshot /absolute/path/drops.png`. Add `--smoke-queue-report` to capture the
completed-session report instead. These values are synthetic test inputs, not a
live gameplay measurement. Audio packet/block drops remain separate because
their discarded duration is unknown; the legacy mixed-unit total is not shown.

## Performance evidence

Run the release package on the agreed baseline iGPU with its native display backend. Close frame
capture tools, screen recorders, and unrelated GPU workloads. Run both physical-pixel workloads:

```sh
opennow-qt --allow-multiple-instances \
  --performance-report /absolute/path/opennow-1080p.json \
  --performance-width 1920 --performance-height 1080 \
  --performance-cycles 3 --performance-label <machine-id> \
  --performance-require-hardware

opennow-qt --allow-multiple-instances \
  --performance-report /absolute/path/opennow-4k.json \
  --performance-width 3840 --performance-height 2160 \
  --performance-cycles 3 --performance-label <machine-id> \
  --performance-require-hardware
```

The JSON report records OS, CPU architecture, Qt platform, graphics API, screen, device-pixel
ratio, refresh rate, exact physical dimensions, every transition, focus validity, first-frame
latency, frame intervals, missed-frame ratio, budgets, and the final pass/fail result. The gate
requires `pass: true` for both reports. The hardware flag rejects offscreen/minimal platforms,
software/null renderers, missing screens, and workloads that do not receive the requested physical
dimensions. It also rejects the test-only refresh-rate override, so release evidence always uses
the display-reported rate. This measures the Qt shell workload; it does not prove stream-window
native decoder throughput or GPU texture-import behavior.

## Authorized stream evidence

For every matrix row, launch a real account-owned title and keep the session active for at least
ten minutes. Exercise the following without restarting the app:

1. Complete device login, account switching, subscription and region refresh.
2. Create a session, pass queue/ads if present, reach native NVST first-frame playback, and confirm
   the live evidence reports `stream.transport: "nvst"`.
3. Open and close every guide and stats page while video is live. Confirm QML composes above the
   scene-graph video item without suspending playback, stale frame tokens or input leakage.
4. Exercise keyboard, relative mouse, and every connected controller. Validate neutral controller
   state after overlay entry, reconnect, pause, and resume.
5. Test window resize, fullscreen, display migration, the display's highest supported refresh
   rate, and VRR/HDR only where the machine advertises them.
6. Load a profile that previously selected WebRTC or another legacy transport and confirm settings,
   session creation, streamer status and exported evidence all resolve it to NVST.
7. Capture a screenshot, start and stop a source-stream Matroska recording, play the resulting
   media, verify the generated thumbnail, and reveal both files through the Media screen.
8. Rebind and exercise the configured stream shortcuts. Confirm stats and fullscreen reach Qt
   exactly once, pointer lock remains native, screenshot, recording and stop reach the shell exactly
   once, and anti-AFK produces an F13 pulse after four minutes without leaking the key into the game.
9. Enable the anti-AFK indicator/reminder and session clock, then confirm the post-session report
   reflects NVST transport, elapsed time, backend, first-frame latency, recovery/error counters and
   diagnostics navigation.
10. Exercise favorites, entitlement-filtered aspect ratio/resolution/FPS choices, keyboard layout,
    game language, console-friendly launch and in-game-settings persistence on a title that advertises
    the corresponding NVIDIA feature.
11. Force one recoverable network interruption and one graphics-device or native-runtime failure.
   Confirm bounded reconnect/reinitialization behavior, no stuck input, and a usable error if
   recovery is exhausted.
12. For VPN compatibility, start fresh sessions with Cloudflare WARP off and on, keeping the
    same game and stream settings. Record the OS, WARP version, and tunnel mode (WireGuard or
    MASQUE). Confirm first-frame playback, audio, and input with WARP still enabled. The native
    `nvst-udp` log reports the video peer's `interface_mtu`, `vpn_detected`, and `packet_size`;
    a detected VPN's 1,280-byte IPv4 interface should select 1,216, while a 1,500-byte interface
    retains 1,280. Non-VPN and unrecognized routes always retain the original 1,280-byte packet
    size, even with a smaller MTU. Verify a split-tunnel route that bypasses the VPN also retains it.
    These are NVST payload sizes, not complete IP packet sizes: sizing reserves IP, UDP, RTP/FEC,
    and the largest supported SRTP authentication tag, then rounds down to 16 bytes. Detection
    uses Linux TUN/TAP metadata and known VPN interface names, macOS tunnel interface names,
    and known VPN driver descriptions on Windows. It is conservative, not an exhaustive VPN
    inventory; if route discovery or VPN identification fails, packet sizing stays unchanged.
    This queries the local outgoing interface,
    not the full Internet path, and does not bypass a VPN or a firewall blocking UDP. Keep paired
    diagnostic exports if video still fails; changing WARP during a live session is a separate
    route-change/recovery test, not evidence that fresh-session negotiation passed.
13. Export both the redacted diagnostic report and **live evidence** from the Diagnostics screen
   after the run. The live export is direct machine-readable JSON and must report
   `observedPass: true`; it includes hashed screenshot/recording/thumbnail metadata and bounded
   NVST transport, first-frame, input ownership, guide, recovery and error checks without
   exposing a local path, account, token, session identifier or endpoint.

For microphone acceptance, select **Open microphone** in **Audio settings** before starting a session.
Capture defaults to disabled and uses the system default input. Uplink requires both runtime build
support and the server's negotiated native-bundle microphone support. Confirm that the remote game
receives voice while game audio and video continue. Exercise live mute and unmute, input-device loss,
session end and restart, and denied OS permission on each supported target. A local `ready` state does
not prove that the remote game receives audio. Follow the
[native microphone checks](../native/opennow-streamer/README.md#microphone-upstream) for the capture
and negotiation limits. Local microphone audio is not added to source recordings.

Retain the two performance JSON files, redacted diagnostic export, screenshot, recording, package
hash, and a short capture showing guide/controller ownership. Hash artifacts before upload and
store them under the release candidate and matrix-row identifier. A checklist without these
artifacts is not proof of the gate.

Copy [`qt-acceptance-attestations.example.json`](qt-acceptance-attestations.example.json) for the
matrix row. Use exactly one of `windows-x64`, `macos-apple-silicon`,
`linux-x64-x11`, `linux-x64-wayland` or `linux-arm64-native`. Leave a check `false` until it was
actually exercised. `hdr` and `vrr` accept `passed` or an evidence-backed `not-supported`.
`microphoneUpstream`, if present in an older attestation template, is compatibility metadata and is
not a required NVST gate. Declare every required release artifact,
its byte size and SHA-256, and set the signing/update booleans only after the platform commands below
have succeeded.

Run the verifier shipped beside the Qt executable (repeat `--package` for every required artifact):

```sh
opennow-acceptance-verify \
  --live /absolute/path/opennow-live-acceptance.json \
  --performance-1080p /absolute/path/opennow-1080p.json \
  --performance-4k /absolute/path/opennow-4k.json \
  --attestations /absolute/path/opennow-attestations.json \
  --package /absolute/path/OpenNOW.AppImage \
  --package /absolute/path/opennow.deb \
  --output /absolute/path/opennow-verification.json
```

Exit status 0 is the only pass. Status 1 writes a fail-closed report listing unmet gates; status 2
means the inputs could not be safely read. The verifier rejects symlinks, malformed/oversized JSON,
headless/software performance reports, fewer than three workload cycles, mismatched versions,
machine labels, architectures or window systems, missing platform package types, false manual
attestations, package hash/size mismatches, and unverified signing/update metadata. Its output keeps
only input basenames, sizes and hashes rather than local paths.

## Local Store paging checks

Run `ctest --test-dir build/opennow-qt --output-on-failure -R "qml-store-(paging|navigation)"`.
The fixture covers demand-only continuation, global facets, local ranking passthrough,
six-result command-palette queries, cancellation, offscreen shelf requests, partial-row
poster sizing, and keyboard/manual scrolling at both motion settings.

With a signed-in account and a complete saved Store catalog, run the optional live check:

```powershell
./opennow-qt/tests/verify_store_local.ps1 -CorePath ./build/opennow-qt/opennow-core.exe
```

It opens a separate core process, checks bounded local pages and all saved categories,
verifies metadata-only shelf responses and ranked searches, then closes its own process.
No cache invalidation is requested. Also inspect the native Store: the loaded count must
stay at 40 while idle; Load more adds one page; route re-entry retains it; category selection
and See all remain in Store; Ctrl+K finds games outside the loaded page. Scroll through a
short final row and confirm its posters remain the same size as those in a full row.

## Desktop settings layout and screenshots

For SDR UI layout evidence on HDR-capable displays, add `--smoke-sdr-capture` to
an invocation that already includes `--smoke-test` and `--screenshot <path>`.
This keeps the native graphics backend but skips HDR output negotiation for that
explicit fixture. Qt 6.8 and 6.12 `grabWindow()` interpret floating-point HDR
swapchain readback as 8-bit pixels, so direct HDR PNG captures can look corrupted
even when the displayed window is correct. This flag does not exercise HDR;
run HDR acceptance separately without it. It has no effect outside screenshot
smoke workloads.

Run `ctest --test-dir build/opennow-qt -R qml-settings-layout --output-on-failure`
to check all nine settings pages at desktop width, compact width, and 1.25 interface
scale. The checks open Advanced and reject overlapping or overflowing row content.

Capture the actual Qt pages with account-free smoke data:

```sh
bash scripts/capture-qt-settings.sh build/opennow-qt/opennow-qt /absolute/path/settings-captures
```

The script captures every page, compact and scaled views, expanded conditional
settings, statistics customization, and shortcuts. Full-page images resize the
window to the page content, capped at 3840 pixels high; a separate bottom capture
covers the expanded Stream page. Each image has a matching runtime log. On Linux,
the script uses Xvfb when `DISPLAY` is unset. These fixtures never start the core
or persist account preferences.

## Desktop settings motion

`qml-idle-mode` verifies that expiry of the mouse grace period cannot change the
selected shell, general input-mode changes cannot trigger console mode, an explicit
desktop choice wins over automatic controller switching, and fresh controller actions
still honor the automatic-switch preference. `opennow-controllerinput-tests` checks
that hotplug, stick drift and held navigation repeats do not emit fresh activity.

Run `ctest --test-dir build/opennow-qt -R qml-settings-motion --output-on-failure`
for windowed/fullscreen and normal/reduced-motion coverage. These cases verify that
Account activity-sharing and crash-report controls are visible with Advanced closed
(without changing either preference), inline pickers and Advanced sections have
intermediate frames, rapid reversals settle at the correct height, and section/page
changes finish fully opaque without fading the shell. Shortcuts must expand inline.
Reduced motion must settle immediately. In the native app, also check resolution,
theme, region and language pickers, Escape-to-close/focus return, and quick switching
between settings sections and desktop pages.

## Native session resume and frame lifetime

- Pointer-lock HUD regression: in desktop and console shells, compact/expanded
  statistics must be pointer-transparent while the stream's relative mouse mode is
  enabled. F3/configured stats and copy shortcuts must still work. Unlocking restores
  panel taps/scrolling. `qml-stream-recovery` covers both panel enablement states;
  `opennow-streamvideo-tests` verifies native Windows raw-input confinement remains
  one pixel in windowed/fullscreen modes and is released when overlays disable input.

- Run `qml-stream-recovery`: claim acknowledgement and transient status `6` must
  not prepare a streamer; a fresh ready poll must. Recovery must discover and claim
  the exact previous session, ignore other games, and respect the retry budget.
- Run `opennow-nativestreamruntime-tests`: presentation is invalidated immediately
  on stop, failure, shutdown and a new start; only the matching successful start
  response can enable it again.
- Run `opennow-streamvideo-tests` on the native Windows platform (not just offscreen):
  clearing imported video must reveal the background while preserving overlay pixels,
  and new frames must import normally in windowed/fullscreen views.
- With a real account, resume an existing seat and verify RESUME acceptance followed
  by ready polling before native setup. Interrupt and restore the stream connection:
  the same cloud game must reconnect with fresh context, without creating a new seat.
  End the session during recovery and verify no late response restarts it. Stop one
  game and start another; no frame from the previous game may flash during startup.

## Signing and package verification

- Windows: verify Authenticode on every executable and installer with `signtool verify /pa /all`;
  install, upgrade, uninstall, and launch the portable build on both architectures.
- macOS: verify the hardened-runtime signature with `codesign --verify --deep --strict`, Gatekeeper
  with `spctl --assess`, and notarization attachment with `stapler validate`; test the native
  package on each architecture rather than treating Rosetta as Apple-Silicon proof.
- Linux: launch each AppImage on its native architecture, install/uninstall the DEB, verify desktop
  and `opennow://` associations, and confirm the package uses its bundled core and streamer.
- Verify the published SHA-256 hashes and production Ed25519 update manifest before exposing a
  release to any update channel. Keep the signing key outside CI build workers.

### macOS AWDL helper

Run the packaging contract checks on any host:

```sh
	python3 -m unittest discover -s opennow-qt/packaging -p test_macos_awdl.py
	python3 -m unittest discover -s opennow-qt/tests -p 'test_macos_*.py'
	cargo test --manifest-path native/opennow-streamer/Cargo.toml -p opennow-awdl-helper
```

The static checks inspect generated ARM64 and Intel CMake rules, Debug and Release
profile selection, the LaunchDaemon plist, and both signing paths. They do not run
launchd, privilege prompts, or network-interface changes. Use a real Mac for these checks:

1. Copy the packaged app from both the DMG and ZIP to a new location. Verify the
   outer app with `codesign --verify --deep --strict`. Verify the executable at
   `Contents/Helpers/opennow-awdl-helper` with `codesign --verify --strict`, and
   check its architecture with `lipo <helper> -verify_arch arm64`. Use `x86_64` for
   an Intel development build. Check `otool -L <helper>` for dependencies outside
   `/usr/lib` and `/System/Library`; there must be none. Lint
   `Contents/Resources/opennow-awdl.plist` with `plutil -lint`.
2. Check the helper's signing identifier is
   `io.github.opencloudgaming.OpenNOW.awdl-helper`. For an ad-hoc test build, confirm
   `Signature=adhoc` and no TeamIdentifier. For a Developer ID release, verify the
   helper's TeamIdentifier matches the app, no app entitlements are attached, and
   the app and DMG pass Gatekeeper and stapler checks.
3. With no helper installed, complete onboarding and start a session with suppression
   off. Decline an install prompt. Neither case may block onboarding or streaming,
   change `awdl0`, or save administrator credentials. Change the snapshot after the
   client captures its SHA-256, and confirm installation rejects the changed bytes.
   Symlinked or writable system destinations must fail without altering the service.
4. Install from a trusted user-owned app with administrator approval, using the
   [installation contract](macos-awdl-helper.md#installation-contract).
   Inspect `root:wheel` ownership and modes
   `0755` for the installed executable and `0644` for the installed plist.
   `launchctl print system/io.github.opencloudgaming.OpenNOW.awdl` must show the
   service. Installing while idle must not change `awdl0`.
5. Record whether `awdl0` is initially up. Enable suppression and start a real session.
   Confirm the interface goes down only after streaming becomes active. Re-enable
   `awdl0` as administrator while streaming and confirm the helper suppresses it again.
   Toggle local overlays, focus, fullscreen, and pointer lock. They must not release
   the lease, restart media, or restore the interface.
6. End the session, turn the preference off, and terminate OpenNOW unexpectedly in
   separate runs. Confirm the interface returns to up only when the helper found it
   up before acquisition. Repeat with the interface initially down and confirm it
   remains down. Check that the journal clears after successful restoration.
7. Acquire two authorized leases. End one and confirm suppression remains until
   the other ends. Switch console users and confirm the old user's leases cannot
   keep suppression active. Try the socket as another user and as root; both must
   be rejected. Malformed requests must not change another interface or run a command.
8. Kill the helper while a lease is active, then reboot in a separate run. Confirm
   launchd restarts it and processes the durable journal before accepting new leases.
   Simulate a restoration failure and confirm the journal remains, retries occur,
   and uninstall retains the executable and plist. Resolve the failure and confirm
   restoration completes before uninstall removes the service.
9. Replace the application with an updated bundle. Confirm the existing daemon is
   not silently replaced. End streaming, reinstall with approval, and repeat the
   lease cycle. Uninstall, then confirm the daemon and socket are gone and no pending
   journal was discarded. Check that no subsequent session changes `awdl0`.

Record actual results, macOS version, architecture, package signing mode, and initial
interface state. Linux tests or Darwin cross-compilation do not establish these results.

## Staged rollout after Electron removal

Roll out the Qt build in explicit cohorts. Monitor crash-free launches, core/streamer restart rate,
session-start success, first-frame failures, decoder fallback/error rates, queue drops, update
rollback, and opt-in feedback. Define the observation window and rollback threshold before the
first cohort.

The Electron main/preload/renderer, dependencies, builder jobs and root entry points have been
removed. Every matrix row, signed artifact, update-manifest check, performance report and rollout
criterion must still pass before declaring the migration release-ready. Run the full
Qt/Rust/package suite against the Qt-only source tree; source deletion is not acceptance evidence.
