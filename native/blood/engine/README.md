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
| `context.blood` | `parse_context` and `validate_context` from `lib.rs` |
| `commands.blood` | `Engine` and its commands from `lib.rs` |
| `start.blood` | socket reservation and session start from `lib.rs` |
| `media_consumer.blood` | `consume_encoded_media` from `lib.rs` |
| `microphone.blood` | `microphone.rs` |
| `recording.blood` | the recording and clip commands and their threads from `lib.rs` |
| `events.blood` | `EventSender` from `lib.rs` |
| `telemetry.blood`, `queue_drops.blood`, `decode_progress.blood`, `startup.blood` | the Rust files of the same names |
| `rtsp/diagnostics.blood` | `nvst_rtsp_transport_diagnostics.rs` |
| `webrtc/protocol.blood` | the messages and sign-in URL in `webrtc/signaling.rs` |
| `webrtc/signaling.blood` | the connection in `webrtc/signaling.rs` |
| `webrtc/input.blood` | `InputState` from `webrtc/input.rs` |
| `webrtc/worker.blood`, `webrtc/telemetry.blood` | `OwnedSession`, `Worker` and `Telemetry` from `webrtc/mod.rs`, and `send_and_flush` from `webrtc/input.rs` |
| `start_webrtc.blood` | `start_webrtc` from `webrtc/mod.rs` |
| `webrtc/answer.blood`, `webrtc/progress.blood` | `webrtc/sdp.rs`, and `Progress` from `webrtc/mod.rs` |
| `session/session.blood`, `receive.blood`, `feedback.blood`, `captured.blood`, `input_packets.blood` | the NVST event loop in `lib.rs`: transport events, decoder reports and telemetry, captured input and its packets |
| `session/scope.blood`, `lifecycle.blood`, `link.blood` | `Lifecycle`, the terminal events and `NvstSessionResources` from `lib.rs` |
| `session/live.blood` | `ActiveNvstResources` from `lib.rs`, and the loop's thread |
| `session/debug.blood` | the `{:?}` text of transport values that reach a message |
| `uri.blood` | the `http` crate's URI rules |
| `time.blood` | `Instant` arithmetic |
| `parity/` | runs the ported code and the Rust source on the same generated inputs. `parity/rust/run.sh` covers parsing and message building with extracted Rust code. `parity/rust/run_loop.sh` covers the session loop's handlers, input packets, context checks and the engine's commands with the whole Rust crate |

`Engine` commands and its start need `std.sys.Env` next to `engine.Host`. A thread cannot hold it, so run the engine
where a root provides it.

## Behaviour that differs from Rust

- When the event loop ends a session itself, Rust stops the decoder before it tells the shell. Here the network stops
  first, then the shell is told, then the decoder stops: Blood lets only a program's root provide a service that uses
  the decoder. While the shell's queue is full the decoder keeps running, but gets no new frames.
- The microphone reports `ready` just before its upload thread starts. If the system refuses that thread, an `error`
  state follows. Rust sends the `error` alone.
- `nvst-send` prefers an IPv4 address of a host name, because the sockets are IPv4. Rust takes the first address.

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
- `RemoteCandidate` stands in for the transport crate's `IceCandidate` in signaling messages. The session's thread copies one into the other.
- `prepare_owned_nvst` takes the reserved ports with their ICE and DTLS identity as a `LocalBundle`, the TLS
  settings, and `route`, which gives our address towards the media peer and the video packet size.
- `RtspClient`, `NvstControlPing`, `PreparedNvstRtspSession` and `ActiveNvstRtspSession` are linear. Where Rust
  drops them, call `release`, or `shutdown` for the active session.
- `Signaling.connect` takes the TLS settings, `cancelled` as a function, and `loopback`. Rust's tests may sign in over a
  plain connection to this machine through `cfg!(test)`; here `Engine.loopback_signaling` allows it, and only tests set it. Release the `Signaling` when done.
- The event loop reaches the transport, decoder and recorder through the service `session.SessionLink`, which
  replaces the trait `NvstSessionResources` and the loop's `MediaRuntime`. The thread that calls
  `SessionScope.run` provides a layer of it. `SessionScope` holds the event sender, lifecycle and generation.
- `InputTuning.from_env` reads the mouse variables before the loop starts, because a thread cannot.
- A paste leaves the input queue once, so the loop holds it until the transport takes it.
- `Recorder` holds the recording and clip threads apart from `Engine`. Its functions take the session's
  `MediaControl`, and `engine.Host` lists the layers a root provides for it.
- `Engine` is linear: `release` it where Rust drops it. Without a media runtime its greeting lists no video
  backends, where Rust lists the machine's.
