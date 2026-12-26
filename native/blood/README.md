# OpenNOW backend in Blood

A port of `native/opennow-core` and `native/opennow-streamer` to [Blood](https://github.com/anomalyco/blood),
pinned to 0.0.23. OpenNOW ships it on Linux, Windows and macOS. FreeBSD, which Blood cannot build for, uses the
Rust one, and so does any build with `-DOPENNOW_BLOOD_BACKEND=OFF`.

## Setup

```sh
curl -fsSLO https://raw.githubusercontent.com/anomalyco/blood/v0.0.23/tools/install/install.sh
sh install.sh --version 0.0.23
export PATH="$HOME/.blood/bin:$PATH"
```

You also need Clang 16 or newer and OpenSSL 3. On Linux the system's `libssl-dev` is enough to work with.
`base/openssl/build.sh` builds the static copy that ships, for any system, into `base/vendor`, which is
linked when it is there. CI does that through `.github/actions/setup-blood`. C sources cannot rely on
OpenSSL's headers: Blood ignores `CPATH`, and `include_dirs` reach only the package that names them.

## Work on a package

Run these from `native/blood`:

```sh
blood check                 # every package
blood test base             # one package
blood lint base
BLOOD_CPU=generic blood build core_app.main -o out/opennow-core
```

Always build what ships with `BLOOD_CPU=generic`: Blood's default needs AVX2, and Rust's does not.

Run `blood lint` without a name before you push; only warnings make it fail. `blood-lint.json` turns off two
rules for the whole workspace, because Blood cannot do it for single functions: `unwired_export` (some
functions are public in Rust too and unused there, others serve tests) and `sleep_in_test` (tests of real
threads and sockets).

## Packages

| Package | Replaces |
|---|---|
| `base` | OpenSSL 3 bindings, the HTTP client and the WebSocket client that other packages share |
| `core_app` | the `opennow-core` program, its settings, credentials, network code, updater and helper programs |
| `core_gfn` | CloudMatch, GFN sessions, catalog and store services |
| `core_services` | push, Discord, diagnostics and community services |
| `webrtc` | the parts of str0m the streamer uses |
| `protocol`, `hid`, `transport` | the streamer crates of the same name |
| `platform`, `platform_linux`, `platform_windows`, `platform_macos` | the streamer platform crates |
| `engine`, `streamer_ffi`, `streamer` | `opennow-streamer-core`, `-ffi` and the standalone program |
| `launcher` | the C program that starts the standalone program's code in the streamer library |
| `awdl_helper` | `opennow-awdl-helper` |

`parity/core.py RUST BLOOD` compares two whole `opennow-core` programs through the JSON protocol, with no
network. Build both with the same version. `parity/benchmark.py` compares startup, memory and size, and
`parity/compile_times.py` times the compilers; each starts with how to run it. Each package
compares its own code in its `parity` folder.

A package's namespace is its folder name. Its `package.blood` belongs to that package's owner: add
the `deps`, `ffi`, `entry` and `batches` it needs there. The three core packages may depend on each
other, as the Rust modules they replace do. `workspace.blood` belongs to the foundation owner.

TLS and cryptography come from OpenSSL 3 through `base`. Do not use `std.crypto`, `pkg/tls`,
`pkg/http/tls` or `pkg/jwt`; Blood's docs mark them as unaudited.
