# core_gfn.queue_servers

The port of `queue_servers.rs`: public queue lengths of NVIDIA's zones, from printedwaste.com, with a
measured ping for each and one recommended zone.

- `list()` answers `queue.servers.list`. It downloads the queue and the zone names together, then measures
  32 zones at a time. It fails with `queue_servers_failed` or `cancelled`. Nothing is cached, as in Rust.
- `zone_url(zone)` is the streaming URL of an NVIDIA zone id, or `None` for any other text.
- `rank(..)` is `list` without the network.

## Differences from Rust

- Rust looks each download's host up once and gives the client the addresses. `base.http` cannot take
  addresses, so its client looks the host up a second time.
- A cancellation ends a download at once. Rust notices it when the server next sends something or after five
  seconds. Both answer `cancelled`.

## Tests

`testdata/wire.jsonl` holds 234 scripted answers, the requests the Rust code sent for them and what it
returned. In a recorded answer `{{PAD 3}}` is three spaces, `{{FF}}` a byte that is not UTF-8, `{{AGE 5}}` the
time five seconds ago, and `{{STALL}}` a server that goes silent. No name resolves in these tests, so the
recorded zones have no ping.
