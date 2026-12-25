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

## Testing on a real PC

CI machines have no GPU with video interfaces and no audio device, so the decode, conversion,
presentation and playback tests skip there. On a Windows PC with a GPU, install Blood 0.0.23 and Clang,
then run this in `native/blood`:

```
blood test platform_windows --show-output
```

A line that starts with `SKIP` names what the machine lacks. "the capability probe explains what is
missing" prints every format the machine can decode and convert, for D3D11 and for D3D11 on D3D12.

## Proof

`proof/` is a small DLL that a C program loads. It checks D3D11 through COM, Media Foundation loaded at
run time, a window procedure and a callback from a Blood thread. `.github/workflows/blood-windows.yml`
runs it, and this package's tests, on Windows.
