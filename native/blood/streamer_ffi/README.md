# streamer_ffi

Port of `opennow-streamer-ffi`: the shared library that Qt links. It has the functions, struct layouts, limits and
status codes of `opennow_streamer_ffi.h` in the Rust crate, which stays the only copy of the header.

| File | Holds |
| --- | --- |
| `abi.blood` | Versions, struct layouts, status codes |
| `exports.blood` | One exported function per function in the header |
| `guard.c` | Turns a trap into `OPENNOW_STREAMER_PANIC` |
| `calls.blood` | What each call does. An address is a `u64`, 0 for `NULL` |
| `streamer.blood` | The engine's thread, the threads that call Qt back, sending, closing |
| `program.blood` | The `opennow-streamer` program. `launcher/launcher.c` opens the library and starts it |
| `host/` | Programs that use the built library, and the scripts that run them |

## Traps

A trap in an exported Blood function makes it return 0, which is `OPENNOW_STREAMER_OK`. So no exported function does
its work itself: it asks `opennow_ffi_guard` (C), which calls back into `opennow_ffi_run` and looks at
`blood_last_trap_code`. After a trap the call returns 255 and the reason is in the native log as `internal panic in`.

The engine's thread runs through the same guard. After a trap there:

- every later `opennow_streamer_send` returns 255;
- the queues of the threads that call Qt back are closed, so `opennow_streamer_destroy` still returns;
- what the engine held is not released. A new streamer works.

A trap in a thread the engine started is raised again when the engine joins that thread.

`opennow_ffi_run` is exported because C has to reach it. It is not part of the interface.

The `opennow-streamer` program has a guard of its own, because no caller is there to ask: a trap on its main thread or
its commands' thread ends the process at once with code 101. A trap elsewhere does so when the program ends.

## The opennow-streamer program

It shares this library so that the engine is compiled and shipped once. `opennow_streamer_program` is not in the C
header. The number it takes must match the launcher's, so a library from another version refuses to start. Only
`program.blood` provides `platform.StreamWindowCalls`, and the compiler refuses any other way to the window or to
OpenH264. `launcher/check/run.sh` checks both, and the exit codes.

## Threads

- Any thread may call. A handle is an entry in Blood's checked table, so a call with a destroyed handle returns
  `OPENNOW_STREAMER_CLOSED`. In Rust that is undefined.
- The graphics functions must stay on the thread that gave the graphics context, as in Rust.
- Responses, events and cursors each have a thread that calls Qt. The bytes are valid during the callback only.
- `opennow_streamer_destroy` waits until every callback has returned. A callback must not call it.
- Each call takes its own hold on the streamer, so a call that runs while another thread destroys it is safe.

## Tests

- `blood test streamer_ffi` has the Rust crate's tests.
- Qt's own tests also run on this library, unchanged. `opennow-sonychain-tests` starts sessions against a real peer.
  Build the library with `build.py` for it, because it needs FFmpeg.
- `host/run.sh WORK [RUST_LIBRARY]` builds the library and runs a C program against it. With a Rust library, both must
  print the same. It then builds a copy with faults added, and checks what a shell sees.
- `host/seat.sh WORK RUST_LIBRARY BLOOD_LIBRARY PEER` starts whole sessions on both libraries and compares what the seat,
  its media peer and the shell saw. `PEER` is `nvst-peer-probe` from Qt's build. The seat is `host/seat.py`: RTSP over
  WebSocket over TLS, with refusals, cut connections and seats of other kinds. `host/video.py` sends it H.264 in sealed
  packets, with loss, shuffled packets and a gap. The recording must show the pictures that were sent. Needs FFmpeg's
  programs and Python's `cryptography`. Give names of scenarios after `PEER` to run only those.
  The `webrtc` scenarios use `host/webrtc_seat.py` in its place: signaling over WebSocket, and `host/webrtc_peer`, a
  program on Rust's str0m that `seat.sh` builds with cargo. No scenario loses WebRTC packets: with 1 to 4% lost, both
  libraries now and then miss a repair, at random, so two runs never compare.
  The `window` scenarios use `host/window.py`: the separate `opennow-streamer` programs beside the libraries, each on an X
  server of its own from `xvfb-run`. The window must open, move, hide and come back where the shell says, show the moving
  picture, lock and free the mouse on F8, and send a key to the seat. Without those programs, `seat.sh` leaves these out.
- `host/soak.sh WORK FAULTY_LIBRARY` runs 60 sessions and 200,000 frames in one process and fails if they leave handles,
  threads or memory behind. Blood has 65,535 places for handles in a process, and every frame takes one until it is let
  go. The library is the one with faults that `run.sh` builds: it makes a frame up when asked for one, because no CI
  machine has a decoder on all systems. So this does not test the decoders. With FFmpeg's program, the sessions also get
  video. `blood.yml` runs it on Linux, macOS and Windows x64. On the last two it changes which authorities are trusted.
- `host/captured_input.sh WORK BLOOD_LIBRARY RUST_LIBRARY` clicks and types into sessions on Windows with `SendInput` and
  checks what the seat receives, with the pointer free and captured. It is for CI machines: it changes which certificate
  authorities Windows trusts and turns off the firewall's questions. `blood.yml` runs it on x64 and ARM64, with the library of OpenNOW 1.0.8 as the Rust one.

Linux frames stand in for Rust's fake frames, and frames that are not ready or not supported are tested by status only.

## Cost

`host/run.sh` times the input calls with the queue full, which is their slowest case. Medians on one x86-64 machine with
the generic build (2026-12-25), Blood against Rust: mouse move 0.32 and 0.07 µs, key 0.30 and 0.17 µs, gamepad 0.27 and
0.21 µs. Most of the difference is taking and releasing the hold on the streamer. On CI machines, Blood alone: about
0.7 µs on ARM64 Linux and 1.6 µs on x64 Windows.
