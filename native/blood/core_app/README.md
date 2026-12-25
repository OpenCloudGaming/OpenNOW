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
