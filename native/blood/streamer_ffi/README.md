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
| `host/` | A C program that uses the built library, and the script that runs it |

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

Linux frames stand in for Rust's fake frames, and frames that are not ready or not supported are tested by status only.

## Cost

On one x86-64 machine with the generic build (2026-12-25), a mouse move while capture is off takes about 0.3 µs, and
0.01 µs in Rust. Most of it is taking and releasing the hold on the streamer. With a full input queue, which needs a
session that has stopped reading, a mouse move takes about 2.4 µs, and 0.05 µs in Rust: `platform`'s queue looks for the
oldest move to drop.
