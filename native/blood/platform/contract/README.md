# What `platform` calls in the three OS packages

`platform` depends on `platform_linux`, `platform_windows` and `platform_macos`, as in Rust. Each of
them stays a leaf: it exports its own types and never imports `platform`. Every other public item keeps
its Rust name, arguments and error cases. The files here list the items `platform` calls, with the
exact Blood signatures it calls them with. If yours has to differ, change it here in the same push.

- [linux.md](linux.md)
- [windows.md](windows.md)
- [macos.md](macos.md)

## How Rust shapes map to Blood

| Rust | Blood |
|---|---|
| `Result<T, E>` | `T fails { E }` |
| `E: Display` | `E.message(e) -> str`, with the same text |
| `usize` counts, raw pointers and handles | `u64` |
| `Arc<[u8]>` payloads | owned `Vec<u8>`; the caller moves it in |
| `Arc<AtomicBool>` | `Shared<std.sync.Atomic<bool>>`, passed by `move` |
| `Instant`, `Duration` | `std.time.Instant`, `std.time.Duration` |
| `Drop` that frees an OS or GPU resource | a `linear struct` with `X.release(move x)` |
| `Clone` on a handle | `X.share(x) -> X`, released once per share |
| `Arc<dyn Fn()>` frame callback | `std.sync.Sink<()>`; see below |

- Derive `Copy, Eq` on every plain enum and struct below, and `Eq` on the ones that hold text or a `Vec`.
  Rust derives `PartialEq` on them and `platform` compares them.
- A call that takes a handle by `move` owns it even when it fails.
- Functions exist on every target and type-check everywhere. `platform` calls them only behind
  `std.os.target()`, so the linker never sees another OS's symbols. A function that is reached on the
  wrong OS must fail, never pretend to work.
- Each package exports `pub bundle Host = { .. }` with every service its functions need:
  `shareable extern service`s, `std.sys.Threads.Live`, `std.sys.Clock.Live` and so on. Functions that
  need the OS say `needs { platform_linux.Host }`. `platform.Host` contains all three, and the C ABI
  provides it once. Thread entries can use only `shareable` services, so read environment variables
  before you start a thread.
- Use `std.sys.Thread` for workers. For a C callback's `void *`, use a `std.hot` shared box.

## Frame notifications

Rust calls back into `platform` from decoder threads. Blood cannot store a closure that captures, so
the Windows and macOS packages now signal the way Linux already did: they put the frame in their own
latest-frame mailbox, then `try_send(())` on a capacity-1 `Sink<()>` and ignore a full channel. One
publisher thread in `platform` wakes and hands the frame to Qt. Release the sink when the decoder stops,
because that is how the publisher thread learns to exit.
