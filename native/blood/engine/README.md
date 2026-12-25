# engine

Port of `opennow-streamer-core`.

| File | Replaces |
|---|---|
| `text.blood`, `json.blood` | Rust `str` and `serde_json::Map` rules the port keeps |
| `rtsp/sdp.blood`, `qos.blood`, `response.blood`, `endpoint.blood`, `announce.blood` | the parsing and building parts of `nvst_rtsp.rs`, and `nvst_rtsp_color.rs` |
| `rtsp/negotiation.blood` | `nvst_rtsp_negotiation.rs` |
| `rtsp/budget.blood`, `client.blood`, `setup.blood`, `session.blood`, `active.blood` | the connection, video SETUP, negotiation and keepalive in `nvst_rtsp.rs` |
| `ws_error.blood` | the text of tungstenite's errors |
| `stream_config.blood` | `media_stream_config` from `lib.rs` |
| `events.blood` | `EventSender` from `lib.rs` |
| `telemetry.blood`, `queue_drops.blood`, `decode_progress.blood`, `startup.blood` | the Rust files of the same names |
| `rtsp/diagnostics.blood` | `nvst_rtsp_transport_diagnostics.rs` |
| `webrtc/protocol.blood` | the messages and sign-in URL in `webrtc/signaling.rs` |
| `webrtc/signaling.blood` | the connection in `webrtc/signaling.rs` |
| `webrtc/input.blood` | `InputState` from `webrtc/input.rs` |
| `webrtc/answer.blood`, `webrtc/progress.blood` | `webrtc/sdp.rs`, and `Progress` from `webrtc/mod.rs` |
| `uri.blood` | the `http` crate's URI rules |
| `time.blood` | `Instant` arithmetic |
| `parity/` | runs the ported code and the Rust source on the same generated inputs: `parity/rust/run.sh` |

Not ported yet: the WebRTC session worker, the microphone, and the
engine itself. The two tests in `startup.rs` that drive `Engine` come with it.

## Interface changes

- RTSP negotiation steps take `mut notes: Notes` and add log lines to it instead of writing them. The
  caller writes them. The text of each line is the same as in Rust.
- `build_announce` takes an `AnnounceStream` with the values it needs instead of a `SessionContext`.
- `EventSender`, `EngineCancellation` and `StartupToken` are linear: `share` them where Rust clones, and
  `release` each one. `EventSender.new` takes a `Sink`, bounded or not, and `send` returns a `bool`.
- `DecodeProgressWatchdog.poll` takes a `DecodeProgressSample`, the five fields it reads from
  `DecodeTimingsReport`. `MouseInputTimings.record` takes the mode and the capture time, not the sample.
- `QueueDropReports.new` takes the time, and `media_telemetry` returns an `Object` the caller adds to.
- `nvst_answer` takes an `AnswerStream` with the five values it reads from `MediaStreamConfig`.
- `Progress.observe_timings` and `presented` replace `observe_feedback`.
- `RemoteCandidate` stands in for the transport crate's `IceCandidate`.
- `prepare_owned_nvst` takes the reserved ports with their ICE and DTLS identity as a `LocalBundle`, the TLS
  settings, and `route`, which gives our address towards the media peer and the video packet size.
- `RtspClient`, `NvstControlPing`, `PreparedNvstRtspSession` and `ActiveNvstRtspSession` are linear. Where Rust
  drops them, call `release`, or `shutdown` for the active session.
- `Signaling.connect` takes the TLS settings, and `cancelled` as a function. Release the `Signaling` when done.
