# engine

Port of `opennow-streamer-core`.

| File | Replaces |
|---|---|
| `text.blood`, `json.blood` | Rust `str` and `serde_json::Map` rules the port keeps |
| `rtsp/sdp.blood`, `qos.blood`, `response.blood`, `endpoint.blood`, `announce.blood` | the parsing and building parts of `nvst_rtsp.rs`, and `nvst_rtsp_color.rs` |
| `rtsp/negotiation.blood` | `nvst_rtsp_negotiation.rs`, except `recovery_policy` |
| `events.blood` | `EventSender` from `lib.rs` |
| `telemetry.blood`, `queue_drops.blood`, `decode_progress.blood`, `startup.blood` | the Rust files of the same names |
| `time.blood` | `Instant` arithmetic |
| `parity/` | compares the RTSP code with the Rust client: `parity/rust_rtsp/run.sh` |

Not ported yet: the RTSPS client and session, signaling and the engine itself. The two tests in
`startup.rs` that drive `Engine` come with it.

## Interface changes

- RTSP negotiation steps take `mut notes: Notes` and add log lines to it instead of writing them. The
  caller writes them. The text of each line is the same as in Rust.
- `build_announce` takes an `AnnounceStream` with the values it needs instead of a `SessionContext`.
- `EventSender`, `EngineCancellation` and `StartupToken` are linear: `share` them where Rust clones, and
  `release` each one. `EventSender.new` takes a `Sink`, bounded or not, and `send` returns a `bool`.
- `DecodeProgressWatchdog.poll` takes a `DecodeProgressSample`, the five fields it reads from
  `DecodeTimingsReport`. `MouseInputTimings.record` takes the mode and the capture time, not the sample.
- `QueueDropReports.new` takes the time, and `media_telemetry` returns an `Object` the caller adds to.
