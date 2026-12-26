# platform_windows

Port of `opennow-streamer-platform-windows`. The interface `platform` calls is in
[`platform/contract/windows.md`](../platform/contract/windows.md).

## Rules for calling Windows from Blood

- **Keep buffers alive.** Blood frees a buffer after its last use, and a raw address stored in a struct
  does not count as a use. Borrow the buffer again after Windows is done with the address, as
  `keep_alive` does in `proof/proof.blood`.
- **Threads need `shareable` services.** A thread body cannot open `std.Unsafe` or provide a C service.
  The exported function that starts the thread provides them, and the service must be `shareable`.
- **Threads need shared handles.** A `linear struct` cannot be borrowed by two threads, so
  `BoundedQueue` has `share` and `release`, and each thread owns one handle.
- **COM references are linear.** The compiler makes every path release them.

## Stopping a decoder

Nothing may wait for a decoder thread, because a driver that hangs would freeze Qt's render thread.
Blood's own threads must be joined, so `c/state.c` starts this one and `DecoderThread.release` only
closes its handle. The thread owns everything it uses. `on_windows_worker_start` gives its place back
when it ends, and four stuck threads at most can exist. A stuck thread also keeps its `frame_ready`
sink, so do not wait for that channel to close.

## Testing on a real PC

CI machines have no GPU with video interfaces and no audio device, so the decode, conversion,
presentation and playback tests skip there. `pc_check/` is a program that runs those checks on any
Windows 10 or 11 PC, without Blood, Clang or a login. The "Blood Windows" workflow uploads it as
`opennow-windows-check-x64` and `opennow-windows-check-arm64`. It saves `opennow-windows-check.txt` with
the GPUs, their drivers, the Windows version and one line per check. A last line that starts with
`STOPPED IN` names the check that crashed or hung.

`hardware_checks.blood` holds the checks. The tests run the same ones, so with Blood 0.0.23 and Clang
this does too, in `native/blood`:

```
blood test platform_windows --show-output
```

## Proof

`proof/` is a small DLL that a C program loads. It checks D3D11 through COM, Media Foundation loaded at
run time, a window procedure and a callback from a Blood thread. CI no longer
runs it; `.github/workflows/blood.yml` runs this package's tests on Windows.
