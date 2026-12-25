# core_gfn.streamer

Replaces `native/opennow-core/src/streamer.rs`.

| File | What it holds |
| --- | --- |
| `context`, `surface` | `prepare_embedded`, and the session, settings and surface a streamer starts from |
| `resolve`, `mode`, `codec`, `probe` | the profile, resolution and codec this device can decode, and why not |
| `backend`, `gpu`, `hdr` | the backend choice, GPU labels and HDR display checks other modules share |
| `service` | `StreamerService`: the `streamer.*` methods |
| `worker`, `child` | the session thread, and the child process with its JSON lines |
| `snapshot`, `events` | the status and acceptance reports, and what the child's messages change in them |

## The child process

`start` launches one thread (`std.sys.Thread`) per session. That thread owns the child
(`std.sys.IoChild`) and does all of its I/O. The service keeps a command queue, the thread handle and
the report, which is behind a mutex.

- **The child is always killed and reaped.** The child handle is linear, so the compiler refuses a
  path that forgets it. A child that was told to shut down gets two seconds, then it is killed.
- **No reader blocks shutdown.** There are no reader threads. Every read has a limit of 20 ms, so a
  process that keeps the pipes open after the child is gone holds nothing up.
- **Messages are bounded at 1 MiB,** checked while the line is still arriving.

The caller of `start` needs `std.sys.Threads`, which `std.sys.Host` does not include: `main` has to
declare it.

## Where it differs from Rust

- **`StreamerService` is linear.** Whoever calls `new()` calls `release()` once. That does what
  Rust's `Drop` does: stop the child, join the worker. Methods take it by reference and may be
  called from any thread.
- **Functions that never read the service take no receiver:** `StreamerService.detect(settings)`,
  `validate_codec(settings)`, `prepare_embedded(params, settings)`, `embedded_session_settings`,
  `resolve_embedded_session`, `color_quality_choices` and `codec_choices`. Rust gives the first
  three an unused `&self`.
- **Methods on a service value:** `start(params, settings)`, `status()`, `acceptance_snapshot()`,
  `stop(reason)`, `set_input_paused(paused)`, `control(action)`, `update_surface(params)` and
  `recording(params, enabled)`. All return `core_app.json.Value`; `status`, `acceptance_snapshot`
  and `stop` cannot fail. A trap in the worker ends the process, so there is no `streamer_stop_failed`.
- **A child that leaves its input unread for 10 seconds** while the pipe is full fails the session
  with `streamer_io_failed`. Rust waits forever, and `stop` waits with it.
- **After a line over 1 MiB, or one that is not UTF-8,** the rest of the child's output is read and
  thrown away. Rust closes the pipe, which the child sees as a write error.
- **A log line that is not UTF-8** is printed with replacement characters. Rust stops forwarding the
  child's log there.
- **Environment variables that are not UTF-8** are not passed to the child.
- **Exit texts** do not say `(core dumped)`: `std.sys.Exit` does not report it.
- **A `videoBackends` entry that is not an object** counts as an unavailable backend. Rust panics on
  it when the settings name a backend or ask for software decoding.

## Not finished

`probe_failure` in `probe.blood` needs `core_services.diagnostics.native_runtime_evidence`. Until it
exists, the message for an unavailable backend says its reason is not ported yet, and one test is
skipped.
