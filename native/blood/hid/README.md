# hid

Port of `native/opennow-streamer/crates/opennow-streamer-hid`. Names, limits and results match the
Rust crate. These differences matter to callers:

- **One namespace.** `opennow_streamer_hid::generic::GenericSession` is `hid.GenericSession`, and so
  on for every module.
- **`HidRuntime` and `GenericRuntime` are handles.** They stand in for `Arc<HidRuntime>` and are
  linear: `share()` makes one for another thread, and every handle needs a `release`.
- **Errors use `fails`.** `Result<T, GenericError>` is `T fails { GenericError }`. `Display` is
  `message()`.
- **`GenericSession` needs `std.sys.Stdio`** where Rust wrote to stderr with `eprintln!`.
- **Single-field variants are positional:** `HidOutbound.Attach(low_id)`, `HidOutbound.Removal(low_id)`
  and `GenericOutbound.Detach(device_id)`.
- **`Default` is `new`:** `HidSession.new(SonyCapability {})`, `GenericSession.new(0)`.

`runtime.blood` holds the lock order: a `HidRuntime` call may take the generic queue's lock while it
holds its own, never the reverse.

## Parity

`parity/` drives the Rust crate and this package with the same random scripts and compares every
answer and every stderr line. A run fails if its scripts miss a queue error or an inventory refusal.

```sh
(cd hid/parity && cargo build --release)
BLOOD_CPU=generic blood build hid.parity.main -o /tmp/hid-blood
python3 hid/parity/compare.py hid/parity/target/release/hid-parity /tmp/hid-blood --seed 1
```
