# Native RTSP negotiation

The native-owned NVST path prepares sockets, sends ANNOUNCE, starts the transport
workers, waits for authenticated transport readiness, and then sends PLAY. The
wait is bounded at 20 seconds on the native engine worker, not a Qt thread.
DTLS completion or authenticated media received from the negotiated peer can
establish readiness. ICE, a socket send, and an unauthenticated packet cannot.
PLAY must return 200; 455 is a failed startup. The existing reverse-direction
PLAY gate still prevents upstream application data before PLAY succeeds.
If the session terminates during the readiness wait, startup returns the failure
without sending PLAY.
On the DTLS bundle path, the shared video startup clock remains parked during
authentication and starts when PLAY succeeds. Both unified video and the
dedicated Mjolnir receiver share that clock.

These changes follow the macOS reverse-engineering report `handshake.md`,
H2 `0x11ea20` and H1 `0x1bcda0` for readiness, and H3 `0x121310` for PLAY.
The Windows S6 log also completes DTLS before PLAY.

ANNOUNCE suppresses a supported baseline attribute only when the emitted value
matches DESCRIBE. Main and `;;` feature sections use last-value precedence;
the `||` upstream-video offer is excluded. An offered unified-socket value of 0
does not erase a client value of 1 selected by bundle fallback. The official
serializer evidence is macOS `0x4599c0` and `0x3798c0`, and Windows
`0x1803f7970` and `0x1803f77b0` in the parity report `session-signaling.md`.
The transport's frame-pacing feedback mode follows the effective ANNOUNCE value,
including a client value that differs from the server baseline.

The `;;` feature section is separately signed (`o=NvStreamer`, `k=HMAC:`).
ANNOUNCE returns exactly one of its attributes,
`video[0].videoSplitEncodeStripsPerFrame`, with the server's signed value
(`forward_server_features` in
`native/opennow-streamer/crates/opennow-streamer-core/src/nvst_rtsp_negotiation.rs`).
The value replaces a client line of the same name or is inserted before `t=`,
and the transport logs `server-features returned=[...]`. Nothing is invented:
main-section and `||` values are never returned, nothing is sent when `;;` does
not carry the key, and a value that is not an unsigned integer is logged as
`ignored-server-offer`. The key is exempt from the equal-value suppression
above, because the returned value always equals the signed offer.

This is not an echo of the feature section; the official ANNOUNCE is a
difference against the server offer (#1166). The evidence is an A/B on a
v1.0.3-based Linux build at 3840×2160 @ 120: 18 sessions without the attribute
stayed at or below 97 fps (steady 94–96), and 12 with it reached 119–120 fps
(H.265 10-bit, AV1 8- and 10-bit). Returning only
`framePacing.pid.minTargetFrameTimeUs` (7936) instead stayed at 96 fps. The
signed value was 64 in every session that returned it; v1.0.0 and v1.0.1 sent
64 as a constant until #1025 removed it. Other feature attributes stay withheld
until their effect is measured.

Server FEC and packet-pacing parameters are retained when supported. Malformed
values, unsupported pacing versions or modes, invalid booleans, percentages
outside 0..100, and inconsistent FEC ranges fail negotiation. If the server
omits the repair percentage, the existing percentage is constrained to its
negotiated minimum and maximum. Transport logs publish the effective encoding
parameters, including initial bitrate, initial peak bitrate, and client ceiling.
No SDP, keys, fingerprints, or credentials are logged by this diagnostic.

Explicit server initial and initial-peak rates are accepted within the client's
ceiling. Absent rates retain the existing ceiling-based defaults. Windows S6
has distinct values of 12135 and 48543 kbps in its merged config, but that one
sample does not establish a general startup ratio. No ratio is inferred, and
no Windows merged config is copied into ANNOUNCE. The source evidence is the
Windows research report `sdp-attributes.md` and `logs-timeline.md`.

## AV1 QP scale

DESCRIBE offers the host's dynamic quality thresholds (DRC, DFC and GRC under
`vqos[0]`) on the H.264/H.265 QP scale (0..=51, for example
`drc.upperQpThreshold` 39). AV1 QP runs 0..=255, so the host sees every AV1
frame as badly over-quantized and keeps stepping quality down. With the
`saveBandwidth` policy (`dynamicStreamingMode` 1) at 3840×2160 @ 120, 8-bit AV1
received 70–99 fps instead of 120, and 10-bit AV1 sessions ended with
`0x800e8605` (`NVST_DISCONN_SERVER_VIDEO_PIPELINE_SCALE_FRAME_FAILED`, #1269)
7–20 s after PLAY; neither happened with the values below. Those runs sent
`chromaFormat:1`, which `docs/core-protocol.md` also ties to `0x800e8605`, but
that failure ends the session before the first frame; these ended mid-stream
and only with the policy on.

When ANNOUNCE carries `vqos[0].bitStreamFormat:2` (AV1) and DESCRIBE's
`drc.upperQpThreshold` is at most 49 or absent, `av1_qp_settings` in
`nvst_rtsp_negotiation.rs` sends these values and logs
`av1-qp-settings applied=[...]`. A higher offer is already on the AV1 scale and
is logged as `av1-qp-settings skipped`.

| Field | `drc` | `dfc` | `grc` |
|---|---|---|---|
| `minQpHeadroom` | 20 | 20 | 20 |
| `lowerQpThreshold` / `qpLowerLimit` | 100 | 100 | 100 |
| `upperQpThreshold` / `qpMaxUpperLimit` | 200 | 200 | 200 |
| `minAdaptiveQpThreshold` / `qpMinUpperLimit` | 200 if width × height ≥ 3440 × 1440, else 180 | same | same |
| `qpMaxResThresholdAdj` | offered value × 5, as a wrapping byte | same | same |
| `qpCodecThresholdAdj` | 0 | 0 | 0 |

The official client compares pixel counts, so 3200×1800 gets 200. It scales
its own merged `qpMaxResThresholdAdj`; OpenNOW scales only an offered value
(60 is sent as 44) and otherwise sends none. All 18 values are sent even when
one equals the DESCRIBE offer.

The values and the gate come from read-only static analysis of `libBifrost2.so`
in the official Linux client 2.0.89.141 (Flatpak `com.nvidia.geforcenow`),
BuildID `1e4ee18f55be056167757d72e407a7155362d84c`, SHA-256
`29754306f013488456ac688fd4e5cc58b798cd22778b054069d7bc74480511c7`. At ELF
virtual address `0x344921`, `applyDefaultVideoFormatSpecificSettings` tests
`vqos[0].bitStreamFormat` for 2 and the `drc.upperQpThreshold` byte for at most
`0x31`, then logs "Applying default AV1 QP settings" and writes the 18 bytes.
The 200/180 choice uses the resolution-level table built at `0x348b7f`. The
config-name setters store to the same offsets, for example
`vqos[0].drc.minQpHeadroom` (`0x36959e`) to vqos `+0x1f8`. The official macOS
client's AV1 config dump also shows `drc.upperQpThreshold` and
`dfc.qpMaxUpperLimit` 200. The same routine sets `video[0].minQp` 25 and, by
resolution level, encoder preset and split-encode settings; OpenNOW does not
send those.

## Additive internal handoff

`nvstVideo.recoveryPolicy` carries optional typed DESCRIBE values:

- `refPicInvalidation`, `enableRecoveryMode`, and
  `enableIntraRefreshInRecoveryMode` are booleans.
- `streamRecoveryType`, `framesWithInvalidRefThreshold`,
  `recoveryModeTriggerThresholdMs`, and `encoderLtrFeatureSetting` are unsigned
  32-bit integers.

Missing values remain absent semantically; no Windows or macOS defaults are
inserted. The transport exposes this policy without changing recovery behavior
in this negotiation change. Numeric recovery and LTR settings are preserved,
not interpreted as newly implemented capabilities. ANNOUNCE advertises existing
reference invalidation and intra-refresh support, but does not advertise a new
LTR mode or recovery-mode protocol. The evidence is the macOS configuration
field registrations and defaults, plus Windows `transport-feedback.md` config
values tagged L.

The handoff carries no microphone payload types. The `m=mic` section's rtpmap
describes the legacy RTSP media plane; the native bundle uses the fixed RTC
mapping (Opus 111, RED 63) that Bifrost hardcodes, so the transport sends the mic
as plain Opus on PT 111. `aqos.enableRedundancyForMic` and
`aqos.redundancyLevelForMic` are not applied to the uplink until a live seat
confirms it decodes OpenNOW's RED. Microphone negotiation
depends on the server's bundle offer, not whether local capture starts muted.
Negotiation does not enable capture. Windows `audio.md`, `sdp-attributes.md`,
and the mic-stream strings establish separate mic handling and RED depth 3;
the exact official mic m-line remains unknown.
Qt retains the mute control and its shortcut for a supported session that starts
muted. An acknowledged explicit unmute survives a reconnect of that same session;
a new session still uses its saved, default-off startup preference. The Windows
deferred-capture evidence is `0x14017f5f0`, recorded in parity row M6.

Endpoint fallback continues only for network failures, RTSP timeouts, or an
explicit temporary-service response. Authentication, malformed endpoints,
incompatible offers, and other semantic failures return the original error
without another endpoint attempt. This follows the macOS candidate loop in
`handshake.md` H4 `0x122780`; it does not change providers or TLS transport.

The public C ABI and versioned Qt/core JSON protocol are unchanged. This handoff
is an additive internal contract between the RTSP owner and native transport.
ANNOUNCE chroma and bit-depth encodings are unchanged pending live capture.
