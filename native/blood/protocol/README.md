# protocol

Port of `opennow-streamer-protocol`: commands, the session document, capability reports, the paste
slot and the streamer's file log. Names match the Rust crate. What differs:

- **JSON** is `std.json.Value`, not `serde_json::Value`. Read untrusted text with
  `protocol.parse_value`, `Command.parse` or `SessionContext.parse`, which sort members, keep the last
  duplicate and refuse numbers outside `f64`, as serde_json does.
- **`SessionContext.from_value`, `to_value`** replace serde's derives. Unknown members are in
  `extra: Members`.
- **`ReplayBufferConfig.duration_secs`** replaces `duration: Duration`.
- **`UnicodeText` and `TextInputSlot`** are linear: `share` them where Rust clones, and `release` every
  handle. A slot stays `Busy` until the paste's last handle is released. Read the text through
  `with_text`.
- **`log.Stage`** is linear: call `Stage.end` where Rust drops it.
- **Logging needs `protocol.log.LogSink`.** `main`, a test or an `@export` provides it; everything
  between asks for it with `needs`. Its state is in `c/log_sink.c` because Blood has no process
  globals and does not let a package keep a shared handle in C.

Inputs the two read differently, none of which the Qt shell sends: broken UTF-8, or half a surrogate
pair written as an escape, inside a command member the streamer skips (Rust accepts the command),
`-0` in an integer member of a command (Blood reads 0, Rust refuses the command), `deviceScaleFactor`
past `f32` (Rust reads infinity), and integers past `u64` (the last digit can differ).

## Parity

```sh
cargo build --release --manifest-path protocol/parity/Cargo.toml
BLOOD_CPU=generic blood build protocol.parity.main -o /tmp/protocol-parity
python3 protocol/parity/compare.py protocol/parity/target/release/protocol-parity /tmp/protocol-parity
```
