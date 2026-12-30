# Texture delivery performance

The WebRTC texture path keeps one decoder texture in flight. A slow texture
callback or renderer can therefore cause decoded outputs to be discarded even
when MediaCodec input and output counts match. Keep that bounded behavior: an
unbounded queue would trade stutter for increasing input-to-display latency.

## Current adjustments

`buildSrc/.../WebRtcTextureDelivery.java` instruments the pinned
`io.github.webrtc-sdk:android:150.7871.10` dependency in debug and release builds:

- `AndroidVideoDecoder` uses cached entry points for `SurfaceTextureHelper` size
  and rotation updates. These forward the first request and subsequent changes,
  but skip identical requests. Upstream calls
  `setDefaultBufferSize` and posts a handler message for every size request, plus
  another message for rotation. The decoder calls both for every delivered
  output, even at a fixed size and rotation. Original setters used by camera and
  other callers remain unchanged.
- The cache tracks requested values, not values already applied by the worker.
  This prevents redundant posts when the worker is delayed. Each helper owns its
  cache, so a new decoder/helper receives its initial configuration. Serialized
  setters preserve request order and cache only after upstream accepts a call.
- The `decoder-texture-thread` helper and EGL display workers use Android's
  `THREAD_PRIORITY_DISPLAY` (-4). Other SurfaceTextureHelper users, including
  camera capture, retain their default thread priority. Audio scheduling is
  unchanged.
- On the tuned 60 FPS WebRTC texture path for `c2.mtk.avc.decoder`, a burst
  can otherwise submit the oldest decoded picture and discard fresher ones
  while the texture is busy. After the first submission, if another input
  is outstanding, the decoder checks for an already decoded successor with
  a zero timeout before entering the texture metadata lock. It skips the
  current picture only for a valid picture with a later timestamp. The next
  WebRTC iteration consumes that output and its own frame metadata. A format
  change stays in sequence. After three consecutive skips the next picture
  goes through normal delivery even under continuous load.
- When the previous texture callback is just barely late, WebRTC normally
  discards the next decoded picture immediately. A tuned decoder can now give
  that callback one chance to free the slot. Only on this collision, the
  decoder releases the metadata lock with a timed wait. The callback signals
  when it clears the metadata. The requested timeout is 2 ms at 60 FPS and
  1 ms at 90/120 FPS. Scheduling can delay the actual wakeup. The normal
  delivery path never waits. A missed handoff, interruption, or spurious
  wakeup returns to WebRTC's original slot check without retrying. A stalled
  renderer can trigger only one wait until a new texture is submitted.
  Untuned decoders, rates above 120 FPS, prefetched outputs, special buffers
  and decoders with more than one pending input bypass the wait.

There is at most one prefetched output index and no pixel copy. This keeps
WebRTC's single pending texture, EGL locking, GPU synchronization, codec choice,
resolution, FPS, and output-path selection intact. The transform fails the build if
the expected setters or HandlerThread constructors change; review it when
upgrading WebRTC, and remove it if upstream supplies equivalent behavior.

Source reference: the WebRTC SDK's
[Android source](https://github.com/webrtc-sdk/webrtc/tree/m144_release/sdk/android),
particularly `SurfaceTextureHelper`, `EglThread`, and `AndroidVideoDecoder`.

## Verification and device comparison

### Local decoder probe

`StreamCadenceInstrumentedTest` runs without a cloud account. It skips normal
instrumentation runs unless the caller selects a path. Build from `android/`,
target a test device explicitly, and use a debug build signed with the same key
as the installed app. Instrumentation restarts the app, so end any live stream
before starting the probe.

```sh
./gradlew :app:assembleDebug :app:assembleDebugAndroidTest
adb -s "$DEVICE" install -r app/build/outputs/apk/debug/app-debug.apk
adb -s "$DEVICE" install -r app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
app=com.opencloudgaming.opennow
ffmpeg -loglevel error -f lavfi -i testsrc2=size=1376x640:rate=60 -frames:v 60 \
  -c:v libx264 -tune zerolatency -preset ultrafast -g 60 -bf 0 -b:v 12M -an cadence.mp4
adb -s "$DEVICE" shell -T "run-as $app sh -c 'cat > cache/cadence.mp4'" < cadence.mp4
for path in direct texture; do
  for burst in false true; do
    adb -s "$DEVICE" shell am instrument -w -r \
      -e class "$app.StreamCadenceInstrumentedTest" -e cadence "$path" -e burst "$burst" \
      "$app.test/androidx.test.runner.AndroidJUnitRunner"
  done
done
adb -s "$DEVICE" shell "run-as $app rm -f cache/cadence.mp4"
```

Use exactly one second of constant-rate AVC or HEVC with a single closed GOP
and no B frames. Keep the file under 32 MiB. For HEVC, change the encoder to
`libx265`. Keep the source rate, frame count and GOP length equal. Add
`-e standardLowLatency true` only for a decoder that advertises support.

Each pass loops for eight seconds. Burst mode holds one input out of every ten
until the following slot, so the input itself contains long gaps. Compare like
inputs. `callbacks` includes startup, while `measured`, p95 delay and gaps
exclude the first second. Delay starts at input submission. A long gap exceeds
1.5 nominal frame intervals. Inspect rejected inputs and callback counts even
when the runner reports success.

For a repeatable recovery check, replace burst mode with `-e stallMs 200`.
At three seconds the probe holds complete frames for 200 ms, then submits
the backlog in order. `finalFourSeconds` counts callbacks from inputs sent
during the last four seconds. This models a gap in frame delivery. Sustained
RTT, congestion control, missing video packets and retransmissions require
a separate live test.

By default the probe exercises the requested decoder directly, bypassing
device-specific selection and fallback. The raw direct probe uses the media
clock. Add `-e playback true` to route through OpenNOW's WebRTC decoder factory,
including Android TV tuning, presentation policy and texture fallback. Skip
`-e standardLowLatency true` in that mode. Check `directActive` in the output
to see whether a direct request actually stayed on the surface path.

Use `-e cadence default` to exercise the installed build's fresh-install
output selection for the clip on the target device. This automatically uses
the playback factory. On Android TV, compare it with `-e cadence texture
-e playback true` using the same input. Both distributions prefer direct
output for eligible TV streams. Existing explicit texture choices are kept.
For an installed app, choose **Settings → Stream → Video → Video output →
Direct (MediaCodec)** and start or resume the stream. Use eight-bit SDR
and disable sharpening for this comparison. The app falls back to textures
when the direct decoder cannot handle the requested format.

Both modes bypass account limits, network delivery and negotiated color
conversion. Decoder callbacks do not establish display cadence. For a real
WebRTC session, sample the video SurfaceView layer with
`dumpsys SurfaceFlinger --latency` frequently enough to overlap its rolling
history. Deduplicate actual presentation timestamps and exclude zero and
pending entries. Compare the distribution of presentation gaps along with the
time from buffer readiness to presentation. Neither measures input latency.

### Build checks and live playback

BuildSrc tests execute transformed classes to check duplicate suppression,
queued transitions, initialization after reconnect, invalid arguments, failure
retries, and worker priorities. An Android APK build also applies the transform
to the actual pinned dependency rather than only the test fixtures.

For a device comparison, keep the game scene, codec, resolution, FPS, bitrate,
network, and video output unchanged. Compare the previous build with the tuned
build for several minutes, including touch/controller input and resolution
changes. Examine received/decoded FPS and deltas of `outputBuffers`,
`textureSubmissions`, and `discardedOutputBuffers`. The subset
`supersededTextures` counts outputs skipped for a fresher picture. On collision,
`textureWaits` counts attempted handoffs and `rescuedTextures` counts the subset
submitted after the wait. Compare differences in submissions and delay across
builds since a recovered picture can still compete with the next one. Texture submissions are not
proof of physical display presentation. Repeat with Direct (MediaCodec) as a
separate control if texture drops persist.

Automated tests verify the optimization and lifecycle behavior, not a phone's
FPS improvement. Driver stalls, GPU load, incoming-frame gaps, and server game
FPS can still limit smoothness; the reported itel A665L needs a comparison run.
