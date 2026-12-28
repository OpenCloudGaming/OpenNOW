# core_app

The `opennow-core` program: its JSON protocol, settings, credentials, accounts, network code,
updater and helper programs. Each namespace `core_app.<name>` replaces `native/opennow-core/src/<name>.rs`.

## Where it differs from Rust

- **`core_app.json`** stands in for `serde_json::Value`. `v.index("a")` is Rust's `v["a"]`: it
  returns a `json.Ref`, which has the same `as_*` and `is_*` methods and reads as null when the
  member is absent. `v.get("a")` returns `Option<view Value>` when absence matters. A `Value` in
  place is edited with `set`, `remove`, `update` and `push`, since Blood does not return `mut`
  references.
- **`core_app.requests`** has no thread-local. The running request is the `requests.Current`
  service: code asks for it with `needs { core_app.requests.Current }`, the worker provides
  `Current.Of(token)`, and cache or download workers provide `Current.Detached`. Rust's
  `requests::scope(token, work)` is `provide { Current.Of(token) } { work }`.
- **`Permit`** gives its place back through `Requests.finish(permit)` instead of `Drop`.
- A struct that holds a `Mutex` or `Shared` is linear without saying so. Do not add the `linear`
  keyword: a declared linear struct cannot be borrowed by a `fork`.
- **Threads and the environment.** Threads cannot use the live environment of `std.sys.Host`. `rpc.Core`
  keeps a copy, and every request runs under `std.sys.Env.Fixed`.
- **Threads and layers with state.** A `std.sys.Thread` may not use a layer with state when one of its
  operations can start a thread, which every HTTP request can. `blood check` accepts such code and
  `blood build` refuses it with `worker_violation`. Pass a function instead, as `push.run(token_for, ..)` does.
- **SIGPIPE.** Blood does not ignore it, so every program calls `std.sys.Process.ignore_sigpipe()` first.
- **Order.** Where Rust goes by the order in which the file system lists saved sessions, Blood goes by
  file name. It shows only in the order of the removed accounts, and in which of two damaged files an
  error names.
- **System errors** on Windows have Windows' wording only for the kinds in `failure.blood`; the rest read
  as on Linux, number included.
- **KWallet** cannot use about one in 100 of the key exchanges that Rust makes with it, and then a sign-in is not
  saved or not read. Blood picks its numbers so that this does not happen.
- **Host names** that break IDNA's right-to-left or joiner rules fail at the lookup instead of being refused.

## The program

`bin/opennow_core.blood` is the entry point and `rpc/` the protocol: `program` starts and ends the process,
`serve` runs each request on its own thread, `dispatch` maps methods to services, and `output` keeps the
order of messages. A `settings.changed` event goes before its response, every other event after it.

## Comparing with Rust

- `parity/core.py` in `native/blood` compares whole core programs.
- `parity/core/`: `cli_tests.sh` runs Rust's program tests on the Blood program. `vault_fuzz.py`,
  `keyring_compare.py`, `settings_fuzz.py` and `json_fuzz.py` compare generated cases; build the Rust side
  with `build_rust.sh` and the Blood side from `core_app.parity.core.main`. `closed_pipe.py` checks SIGPIPE.
  `with_keyring.sh` and `with_kwallet.sh` run a command with a real GNOME keyring or KWallet of its own;
  `keyring_compare.py` needs the first and `kwallet_compare.py` the second.
- `parity/network/` and `parity/update/` do the same for the network code and for updates.
- GNOME's keyring daemon crashes now and then under these comparisons, with either build. `vault_fuzz.py`
  says so and stops; run it again with fewer cases.

## Version and update key

Rust reads `OPENNOW_BUILD_VERSION` and `OPENNOW_UPDATE_ED25519_PUBLIC_KEY` while it compiles. Blood has
no way to read the environment at compile time, so both live in one source file,
`core_app/build_identity.blood`. The one in Git holds a development build's values: version `1.0.0` and
no key, which makes the program refuse every update.

A release build must:

1. Copy `native/blood` into the build directory, so that the checkout stays clean.
2. Overwrite `core_app/build_identity.blood` in the copy with the two constants. `core_app/tools/stamp.py
   COPY --version VERSION --public-key KEY` does this and refuses a value that is not a version or a
   32-byte base64 key.
3. Build **every** program from that one copy: `opennow-core` and `opennow-update-helper` must carry the
   same key, as they do in Rust.

`core_app.version.APPLICATION_VERSION` is the stamped version. `PACKAGE_VERSION` is Rust's
`CARGO_PKG_VERSION`, which only the updater's user agent uses; raise it with the version in
`native/opennow-core/Cargo.toml`.
