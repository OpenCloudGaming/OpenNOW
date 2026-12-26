# core_gfn/gfn

`native/opennow-core/src/gfn.rs` without its catalog half, which is in `core_gfn/catalog`: sign-in and
saved accounts, regions, the subscription, the public game list, sessions, linked store accounts and
persistent storage. Everything hangs off `GfnService`.

| File | Holds |
|---|---|
| `service.blood` | `GfnService`, its client and its caches |
| `accounts.blood`, `saved_accounts.blood`, `account_scope.blood` | `Accounts`: QR sign-in, renewal, switching, PINs, and running work for one account |
| `auth_requests.blood`, `headers.blood`, `tokens.blood`, `provider.blood` | Sign-in requests, request headers, tokens, login providers |
| `create.blood`, `sessions.blood`, `routing.blood` | Starting a session, every later call on it, and who owns it |
| `regions.blood`, `subscription.blood`, `public_catalog.blood`, `connections.blood` | One service call each, or one family of them |

## Locks

Take them in this order: `GfnService.routing`, then `discovery`, `operation` and `state` of `Accounts`.
`state` is never held while a request runs.

## Where it differs from Rust

- `(session, generation)` is one `AccountView`, and account calls are on `service.accounts`.
- `auth_generation` is `Accounts.generation`, `push_scope` is `Accounts.identity`, and
  `push_token_for_scope` is `Accounts.token_for`.
- `reconcile_active_session` and `remote_sessions` also need `std.tasks.Tasks`, because regions are asked in
  parallel. `start_account_link` also needs `std.sys.Threads`.
- The right to create a session is given back when `create_session` returns. Rust gives it back a moment
  earlier, when CloudMatch has answered.

## Comparing with Rust

The recordings in `testdata` were made by the Rust service against a local server that gives scripted
answers. Blood must send the same requests and return the same text.

| Recording | Test | Covers |
|---|---|---|
| `parity.jsonl` | `parity_tests` | Functions that send nothing |
| `wire.jsonl` | `wire_tests` | Sign-in requests |
| `service.jsonl` | `service_parity_tests` | Subscription, regions, public games, session routes |
| `flows.jsonl` | `session_flow_tests` | Runs of session and linked-account calls on one service |

They were made on Linux. `core_gfn.text.on_this_system` turns the operating system named in them into the one
the tests run on.
