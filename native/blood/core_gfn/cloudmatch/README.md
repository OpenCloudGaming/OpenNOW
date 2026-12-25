# core_gfn.cloudmatch

CloudMatch sessions: allocation, attach, polling, ads, end, discovery in every region, and recovery of
interrupted allocations. It replaces `native/opennow-core/src/cloudmatch.rs`, with the same names,
arguments, error codes and texts except where listed here.

## Where it differs from Rust

- **`admit_create` answers a `CreateAdmission` that has to be used or given back.** Rust holds a mutex
  guard in it; a Blood mutex is only held for the length of a closure. `CreateAdmission.create(move
  admission, ..)` uses it up. A caller that gives up in between must call
  `CreateAdmission.release(move admission)`, or no other session can be allocated. A second create is still
  refused before any network call.
- **`remote_sessions` needs `std.tasks.Tasks`** besides `Online`: it asks the regions on worker threads, as
  Rust does. Provide `std.tasks.PoolTasks`.
- **`release`.** `CloudMatchService` holds connections, so it is released at the end of the program.
- **`reconcile` takes `check: () -> Result<(), ServiceError>`**, as in Rust. It runs on the calling thread.
- **`CloudMatchService.active(s)`** and the other results are owned `core_app.json.Value`s. Rust's
  `service.active()["session"]` is `service.active().index("session")`.
- **`Online`** is the bundle of services the methods need besides `Tasks`.
- **A connection that fails during a redirect** names the requested address in its error text; reqwest names
  the redirect's target. Session requests do not follow redirects in the program.
- **Recovery files** are all written with a sync to disk before they replace the old one. Rust does this
  for two of the three; `webrtc-session.json` it only renames.

## Tests

Every Rust test has a Blood test of the same name; the four `manual_*` codec tests are one table here.

Two more tests replay what the Rust code did:

- `testdata/parity.jsonl`: the answers of 24 functions that need no server, for generated and malformed
  input. `CLOUDMATCH_PARITY` names another file, for a larger run.
- `testdata/exchanges.jsonl`: whole calls against a scripted server. Each step compares the result or
  error text, the request bytes, the three recovery files, the active session, whether another create is
  allowed, and the pending cleanup. `CLOUDMATCH_EXCHANGES` names another file.

Two values are masked because they change: the random `SubSessionId` and `clientTimezoneOffset`.

`support_tests.blood` has what other packages' tests used from Rust's `cfg(test)` methods:
`set_test_control_base`, `seed_owned_session` and `seed_discovered_sessions`.
