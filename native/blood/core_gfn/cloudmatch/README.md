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
- **`remote_sessions` needs `core_gfn.cloudmatch.Regions` and `std.tasks.Tasks`.** The program provides
  `core_gfn.cloudmatch.Regions.Live` and `std.tasks.PoolTasks` once, where it provides `base.net` layers. It is a
  service because Blood's worker threads cannot call a closure their caller was given.
- **`release`.** `CloudMatchService` holds connections, so it is released at the end of the program.
- **`reconcile` takes `check: () -> Result<(), ServiceError>`**, as in Rust. It runs on the calling thread.
- **`CloudMatchService.active(s)`** and the other results are owned `core_app.json.Value`s. Rust's
  `service.active()["session"]` is `service.active().index("session")`.
- **`Online`** is the bundle of services the methods need besides `Tasks` and `Regions`.
- **A connection that fails during a redirect** names the requested address in its error text; reqwest names
  the redirect's target. Session requests do not follow redirects in the program.
- **Recovery files** are all written with a sync to disk before they replace the old one. Rust does this
  for two of the three; `webrtc-session.json` it only renames.

## Tests

`testdata/parity.jsonl` holds what the Rust functions answered for generated input, malformed input
included. `parity_tests.blood` compares every line byte for byte. `CLOUDMATCH_PARITY` names another file
in the same format, for a larger run.

`support_tests.blood` has what other packages' tests used from Rust's `cfg(test)` methods:
`set_test_control_base`, `seed_owned_session` and `seed_discovered_sessions`.
