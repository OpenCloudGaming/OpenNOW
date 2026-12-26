# ICE parity

`run.sh` compares `webrtc/ice` with the Rust crate `is` 0.11.0, which str0m uses.

- `ice.blood` answers one line per input line. `rust/src/answer.rs` gives the same answers from `is`.
- `corpus`: STUN messages, candidates, priorities, error text and retransmit timing, with truncated and mutated input. The two outputs must be the same bytes.
- `link`: two agents on a simulated link in virtual time, with loss, duplicates, reordering, corruption, address translation, a path that dies and an ICE restart. In a lockstep scenario every command goes to both implementations and every answer must be the same, datagrams included. In an independent one Blood is one end and Rust the other.

`is` is built as published. Only the random numbers it takes from `str0m-proto` are replaced (`rust/src/rng.rs`), so that both sides draw what `webrtc.Rng` draws.

`INCOMPLETE` lines name scenarios that did not connect, notice the dead path and connect again on the same path in time. They are no difference between the implementations: `parity-ice link SEED COUNT parity-ice answer` puts Rust on both ends and prints the same totals.

## Where Blood differs on purpose

- `StunMessage::verify` panics in Rust when MESSAGE-INTEGRITY is the first attribute. Blood answers that it does not verify.
- A check or reply that does not fit the MTU, or whose username is longer than 128 bytes, panics in Rust. Blood does not send it.
