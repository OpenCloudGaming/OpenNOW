# transport

The NVST session transport: a port of `opennow-streamer-transport`. Video receive, loss feedback,
control messages, input, cursor, the audio jitter buffer and the microphone queue are ported. The audio
receiver and the socket loops that drive all of these are not yet.

Everything that decrypts `needs { base.crypto.Native }`; everything that logs
`needs { protocol.log.LogSink }`. Provide both once at the root.

## How it differs from the Rust interface

| Rust | Blood | Why |
|---|---|---|
| `Instant`, `Duration` | `u64` nanoseconds; instants are `std.perf.now_ns()` | Blood has no such types |
| `NvstVideoReceiver::new(config)` | `NvstVideoReceiver.new(config, feedback, now)`; get `feedback` from `config.new_feedback(presentation)` | the shared state is a handle the compiler makes you release |
| `Arc<NvstFeedbackState>`, a lock or atomic per field | `SharedNvstFeedback.with(body)`, one lock | decryption and FEC repair stay outside it |
| `process_datagram(..) -> Vec<Event>` | appends to an `events` list you pass in | no list per packet |
| `pause()`, `resume()`, `recover()`, `stop(cause)` | also take `now` | no hidden clock |
| `server_cursor_messages`, `for_each_sony_output`, `for_each_generic_hid_message` copy or lend payloads | `server_cursor_messages`, `sony_outputs`, `generic_hid_messages` return `start..end` into the bytes you passed | nothing is copied and no callback is needed |
| a dropped reply sender tells the caller the worker is gone | `InputReply` is linear and is always answered | no reply can be forgotten |
| `eprintln!` in the assembler and FEC queue | collected in `notes`, written by the receiver | those types stay free of services |

A derived `Show` prints `NvstFrameType.I`, not `I`. Enums that reach a log line or an error message
have their own `Show`.

## Compare with Rust

```sh
cd transport/parity && cargo build --release && cd ../..
BLOOD_CPU=generic blood build transport.parity.main -o /tmp/transport-parity
transport/parity/compare.py transport/parity/target/release/transport-parity /tmp/transport-parity
```

The Rust program is the shipped crate, compiled from a copy that `build.rs` makes. It writes the traces
too, so Rust seals every packet Blood decrypts. The comparison covers the video receiver, its feedback
and handoff, the input encoder and delivery queue, controller and cursor messages, the audio jitter
buffer and the microphone queue. It does not cover the data channels or the command queue. `bench.py` in the same folder times both. The
Rust `allocations` command needs `--features count-allocations`.
