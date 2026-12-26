# AWDL helper

The Blood port of `opennow-awdl-helper`. `docs/macos-awdl-helper.md` describes what it does and how it
is installed; the paths, modes, socket protocol and journal are the same as the Rust helper's.

```sh
blood build awdl_helper.main -o opennow-awdl-helper
python3 awdl_helper/ci/compare.py awdl0 RUST_HELPER BLOOD_HELPER   # on a Mac with passwordless sudo
```

## Differences from the Rust crate

- `Interface` and `RecoveryStore` are services, so `Leases.recover` takes no arguments and callers
  `provide` the real or fake ones.
- `request` takes the request byte itself, not a one-byte array.
- `serve` works on a `Server`, whose `turn` is one pass of the loop. Tests drive it over a real socket.
- The socket gets mode 0666 before it appears at its path, not just after.
- SIGTERM and SIGINT wake the poll through a descriptor instead of a flag set in a signal handler.
- System errors are logged as `os error N`, without the system's sentence.
