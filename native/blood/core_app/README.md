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
