# SCTP parity

`check.py` compares `webrtc/sctp` with `sctp-proto` 0.10.3 under our vendored str0m. It needs `cargo` and `blood`.

- `packets`: both sides describe and rewrite the same generated, truncated and mutated packets.
- `replay`: Rust with Rust and Blood with Blood over the same simulated link in virtual time. Every packet, event and timeout must be the same.
- `mixed`: Rust with Blood in both roles. Each channel must deliver what it promises.
- `hostile`: `replay` with forged packets added, whose checksums and tags are good.

`faults.py` shows each fault below on Rust and what Blood does in the same place.

`build.py` builds Rust twice from copies in `target/`; the repository's Rust is not touched. `published` is the crate as it is. `fixed` takes its tag, first TSN and cookie from the test, uses the caller's clock where `Endpoint::connect` calls `Instant::now()`, and has ordered maps where the published order changes from run to run.

`hostile` counts apart the connections where a forged TSN brings out `lost_at_wrap` below.

## Rust faults that Blood does not have

- `lost_at_wrap`: `get_gap_ack_blocks` does not wrap. A packet lost while the TSN passes 2^32 gives a gap block 0-0, and the association is lost. Blood sends the right block, but cannot save the association when the Rust side sends the wrong one. `mixed` counts those connections apart.
- `available`: `RtcSctp::available` underflows when more than 128 KiB is buffered. Blood returns 0.
- `RtcSctp::write` panics for a stream it does not know. Blood fails with `WriteBeforeEstablished`.
- The order of buffered-amount-low events and of the streams in a FORWARD-TSN is that of a hash map. Blood goes by stream id.

## Rust faults that Blood keeps

Changing these would change what goes over the wire.

- `expired`: the lifetime of a message is only checked just after a chunk is sent. A lost message is sent once more however late that is, one second or more unless a fast retransmission comes first.
- `one_retransmit`: the first transmission counts as a retransmission. A limit of 1 allows none, and a limit of 2 allows one.
- `fragments`: only the last fragment of a message can be given up. The others are sent until they arrive.
- `empty`: an empty message on an ordered channel takes a sequence number but is not sent, so nothing after it is delivered. RFC 8831 asks for one zero byte.
- `closed`: `shutdown` does not wait for data that is not sent or not acknowledged.
- `restarted`: an INIT that reaches an established association closes it. A copy of the peer's own INIT that the network delays or repeats is enough; `mixed` counts those connections apart. The first INIT of a peer that restarted is ignored, and its repetition closes the association.
- A FORWARD-TSN that was not negotiated is answered with an error whose cause is 0 where 6 is meant.
- After a shutdown both sides repeat themselves for ever.

## Left out

SNAP, sending I-DATA (`sctp-proto` rejects packets that contain it), and limits on how often INIT, COOKIE-ECHO, DATA and RE-CONFIG are retransmitted, which str0m does not set.
