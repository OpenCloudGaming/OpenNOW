# transport

The session transport: a port of `opennow-streamer-transport`. The files here run NVST sessions; `peer/`
runs the WebRTC compatibility session (`src/webrtc/` in Rust). `bin/nvst_peer_probe.rs` stays in Rust: it is
the server the Qt tests play against, not a part of the backend. `BoundedFrameQueue` is left out because
nothing in Rust uses it.

`spawn_nvst_udp_receiver_with_socket` and `spawn_nvst_mjolnir_receiver` in `session.blood` start the two
receive threads. They take everything handed to them, also when they fail. A root that starts one
provides `webrtc.Native`, `transport.Native`, the rest of the bundle `Receiving`, `std.sys.Threads` and
`std.sys.Env`.

## How it differs from the Rust interface

| Rust | Blood | Why |
|---|---|---|
| `Instant`, `Duration` | `u64` nanoseconds; instants are `std.perf.now_ns()` | Blood has no such types |
| `NvstVideoReceiver::new(config)` | `NvstVideoReceiver.new(config, feedback, now)`; get `feedback` from `config.new_feedback(presentation)` | the shared state is a handle the compiler makes you release |
| `Arc<NvstFeedbackState>`, a lock or atomic per field | `SharedNvstFeedback.with(body)`, one lock | decryption and FEC repair stay outside it |
| `process_datagram(..) -> Vec<Event>` | appends to an `events` list you pass in | no list per packet |
| `pause()`, `resume()`, `recover()`, `stop(cause)` | also take `now` | no hidden clock |
| `server_cursor_messages`, `for_each_sony_output`, `for_each_generic_hid_message` copy or lend payloads | `server_cursor_messages`, `sony_outputs`, `generic_hid_messages` return `start..end` into the bytes you passed | nothing is copied and no callback is needed |
| `spawn_nvst_udp_receiver_with_socket(config, media, events, ..)` | those travel with the feedback handle in `NvstReceiverSetup.new(..)` | one linear value to release when a start fails |
| `MediaConsumer` | `std.sync.Sink<EncodedMediaFrame>` | Blood has no plain type aliases |
| `OPENNOW_NVST_VIDEO_UDP_FD` | left out | a legacy parent process used it to hand over its socket; ours runs inside the app |
| a dropped reply sender tells the caller the worker is gone | `InputReply` is linear and is always answered | no reply can be forgotten |
| the bundle thread looks for work every millisecond, later when the system rounds that up | a command, a microphone frame or a new request about lost video wakes it; otherwise it waits up to 10 ms for the next thing due | input leaves sooner with as few wakes as in Rust |
| `eprintln!` in the assembler and FEC queue | collected in `notes`, written by the receiver | those types stay free of services |

`peer/` is the namespace `transport.peer`, because `transport.webrtc` would hide the package `webrtc`:

| Rust, in `webrtc` | Blood, in `transport.peer` | Why |
|---|---|---|
| `NegotiatedTransport` with public fields | also `into_parts()` | the session inside is linear |
| dropping `TransportSession` | `stop()`, enforced by the compiler | Blood has no destructor for a thread |
| `TransportControl: Clone` | `share()` and `release()` | same |
| `IceCandidate` derives serde | a plain struct | only `engine` reads it from JSON |
| `flush_input(Duration)` | nanoseconds | as above |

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
buffer and the microphone queue. `bench.py` in the same folder times both. The Rust `allocations` command
needs `--features count-allocations`.

`live.py` compares whole sessions, over real sockets:

```sh
cd transport/parity && ./live.py target/release/transport-parity /tmp/transport-parity --seeds 1 2 3
```

The Rust program plays the server for each client in turn, and the script compares what the server
received, what the client reported and its log lines. The start of `live.py` says which differences timing
is allowed to make.

`peer.py` takes the same arguments and compares the WebRTC session: 1,500 offers a seed, most of them
damaged, and eighteen kinds of whole session.

`upload.py` plays five minutes of mouse and keys on links that lose uploads, in simulated time, and prints how
much input arrived and how late:

```sh
transport/parity/upload.py rust=transport/parity/target/release/transport-parity blood=/tmp/transport-parity
```

Here Blood is meant to do better than Rust, whose `sctp-proto` 0.10.3 holds input up for seconds after an
outage (`webrtc/README.md` says why). A test in `upload.blood` plays a short version and fails when input is
dropped or held up.

`.github/workflows/blood.yml` runs the tests and one seed of each comparison on Linux, Windows and
macOS. Route and VPN detection are not compared.

On Windows the Rust client loses an audio packet now and then and Blood does not. A receive that times out
there can lose the datagram that arrives at that moment; Rust waits that way, and Blood polls first.
