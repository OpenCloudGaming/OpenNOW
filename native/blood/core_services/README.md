# core_services

What the core offers beside GeForce NOW itself: push, Discord, diagnostics, usage events, reports, artwork,
recordings, community data and console profiles. Each namespace `core_services.<name>` replaces
`native/opennow-core/src/<name>.rs`; `core_services.push` replaces both `push_registry.rs` and `push/`.

## Where it differs from Rust

- **Workers.** Rust services start their own threads. Here the caller starts a thread for the function in
  the table, asks it to end, joins it, and only then releases the service.
- **`release`** stands in for `Drop` on every service that holds a lock, a channel or an HTTP client.
- **Failures** are `core_app.Failure`, whose `message` is the text of Rust's `String` error.
  `ReportsClient.submit` fails with `core_services.reports.Failure`, which also says whether to retry.

| Service | Runs on its own thread | Ends when |
|---|---|---|
| `PushRegistry` | `run(token_for, publish)` | `shutdown()` |
| `DiscordService` | `run()` | `shutdown()` |
| `AnalyticsService` | `run()` | `shutdown()`, then within about a second |
| `ArtworkCache` | `work(publish)`, on `WORKERS` threads | `close()` |
| `DiagnosticsService` | `watch_master_log(stop)` | `stop.notify_all()`; it writes the log once more first |

`publish` gets each event as a complete protocol message.

| Namespace | Difference |
|---|---|
| `push` | `reconcile` takes the signed-in account and the device id. Call it at the start and after every method for which `is_reconciled_after` is true. `run` needs `Account`, which `Account.Of(accounts)` provides, and a function that gives the token of an account. |
| `diagnostics` | `export_with_runtime(.None)` is Rust's `export()`. |
| `analytics`, `bug_reports` | `ui_surface`, `shell_event`, `sanitize`, `rpc_incident` and `shell_incident` are free functions. `BugReporter.admit` takes the time from `std.sys.Clock.now()`. |
| `discord` | Pipe calls on Windows return at once. Rust starts calls that it may have to cancel, and turns Discord off when that fails; this cannot happen here. |
| `media`, `discord` | Need their own `Sys` service for operating system calls. |

Use `core_services.files` for paths from the operating system: its functions understand Windows paths.

## Kept from Rust on purpose

- Automatic reports and usage events are on until the setting is `"disabled"`. Turning them off empties the
  queue and removes the saved file; events that the sender has already taken can still go out.
- A saved push registration that cannot be read is never replaced, so push stays off for that account.

## Known difference in speed

Redacting one line of 16 MB takes 2 to 8 times as long as in Rust, up to about 3 seconds. The text is the same.

## Comparing with Rust

`parity/` holds a program in each language and `compare.py`, which gives both the same generated input,
malformed input included. For Discord and push it also plays the other side of the connection
(`fake_discord.py`, `fake_push.py`) and compares every request, frame, event and saved record. Push
changes that fall due within milliseconds of each other are compared in any order.

```sh
cargo build --release --manifest-path core_services/parity/Cargo.toml
blood build core_services.parity.main -o /tmp/blood-parity
python3 core_services/parity/compare.py core_services/parity/target/release/core-services-parity /tmp/blood-parity --cases 4000
```

`.github/workflows/blood-core-services.yml` runs the tests and this comparison on Windows and macOS.
