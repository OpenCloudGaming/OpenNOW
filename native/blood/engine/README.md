# engine

Port of `opennow-streamer-core`.

| File | Replaces |
|---|---|
| `text.blood`, `json.blood` | Rust `str` and `serde_json::Map` rules the port keeps |
| `rtsp/sdp.blood`, `qos.blood`, `response.blood`, `endpoint.blood`, `announce.blood` | the parsing and building parts of `nvst_rtsp.rs`, and `nvst_rtsp_color.rs` |
| `rtsp/negotiation.blood` | `nvst_rtsp_negotiation.rs`, except `recovery_policy` |
| `parity/` | compares the RTSP code with the Rust client: `parity/rust_rtsp/run.sh` |

Not ported yet: the RTSPS client and session, signaling, telemetry, the decode watchdog and the
engine itself.

## Interface changes

- RTSP negotiation steps take `mut notes: Notes` and add log lines to it instead of writing them. The
  caller writes them. The text of each line is the same as in Rust.
- `build_announce` takes an `AnnounceStream` with the values it needs instead of a `SessionContext`.
