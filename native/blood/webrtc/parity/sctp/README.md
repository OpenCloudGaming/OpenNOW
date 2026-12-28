# SCTP parity

`check.py` compares `webrtc/sctp` with `sctp-proto` 0.10.3 under our vendored str0m. It needs `cargo` and `blood`.

- `packets`: both sides describe and rewrite the same generated, truncated and mutated packets.
- `replay`: Rust with Rust and Blood with Blood over the same simulated link in virtual time. Every packet, event and timeout must be the same, up to a named exception.
- `mixed`: Rust with Blood in both roles. Each channel must deliver what it promises, and Blood may not send a chunk again once its limit is used up.
- `hostile`: `replay` with forged packets added, whose checksums and tags are good.

`faults.py` shows each fault below on Rust and what Blood does in the same place.

## Exceptions

Blood follows the RFCs in five places where Rust does not. There the two send different packets, so `replay` and `hostile` compare a connection up to that point and count it by name. `exceptions.py` holds a rule for each name but the last two. A rule needs the evidence of its own situation, such as a chunk whose limit was used up; any other difference is a failure.

| Name | What differs |
| --- | --- |
| late INIT | Blood answers with an INIT ACK. Rust ignores the INIT or closes the association. |
| retransmission limit | Rust gives up one retransmission early. |
| expired message | Rust sends it once more. |
| fragment of a message given up | Rust gives up only the last fragment and goes on sending the others. |
| empty message | Blood sends one zero byte. Rust sends nothing. |
| message given up or sent sooner | A lifetime starts when the message is written, and one in flight that is given up frees its room at once. The message written first goes first. The proof is a second build of Blood without these three. It has to pass the whole comparison, and it must agree with Rust at the place where Blood does not. |
| message number that never came | Blood reads on, because no packet can bring that message any more. Rust waits for ever. Only in `hostile`; in `replay` it is a failure. The proof is a third build of Blood that waits as well and agrees with Rust there. |

`problems` in `check.py` also counts what Rust alone gets wrong: associations that the Rust side loses to a late INIT, and empty messages that it did not send. Blood may not lose an association that way.

`hostile` counts apart the connections where a forged TSN brings out `lost_at_wrap` below.

## Building

`build.py` builds Rust twice from copies in `target/`; the repository's Rust is not touched. `published` is the crate as it is. `fixed` takes its tag, first TSN and cookie from the test, uses the caller's clock where `Endpoint::connect` calls `Instant::now()`, and has ordered maps where the published order changes from run to run.

## Rust faults that Blood does not have

- `lost_at_wrap`: `get_gap_ack_blocks` does not wrap. A packet lost while the TSN passes 2^32 gives a gap block 0-0, and the association is lost. Blood sends the right block, but cannot save the association when the Rust side sends the wrong one. `mixed` counts those connections apart.
- `available`: `RtcSctp::available` underflows when more than 128 KiB is buffered. Blood returns 0.
- `RtcSctp::write` panics for a stream it does not know. Blood fails with `WriteBeforeEstablished`.
- The order of buffered-amount-low events and of the streams in a FORWARD-TSN is that of a hash map. Blood goes by stream id.
- `late_init`: an INIT that reaches an established association closes it. A copy of the peer's own INIT that the network delays or repeats is enough. Blood answers with a new tag and cookie and leaves the association alone (RFC 9260 section 5.2).
- `restarted`: Rust ignores the first INIT of a peer that restarted, and the repetition closes the association. Blood starts a new association once the peer returns the cookie (section 5.2.4, action A), and reports `Restarted` and then a `Close` for each stream that was open.
- `retransmits`: Rust counts the first transmission as a retransmission, so a limit of 1 allows none and a limit of 2 allows one. Blood allows as many as the limit says.
- `expired`: Rust checks the lifetime of a message only just after it sends a chunk, so it sends a lost message once more however late that is. Blood checks before it sends a chunk again.
- Rust starts a lifetime when the first fragment is sent. A message that waits does not expire, so after an outage the send buffer fills with old mouse movement. `transport/parity/upload.py` shows what that does to a game.
- Rust sends every waiting unordered message before the ordered ones. Blood goes by when they were written.
- `fragments`: Rust can give up only the last fragment of a message. Blood gives up the whole message, with the fragments that were not sent yet (RFC 3758 section 3.5).
- `empty`: Rust takes a sequence number for an empty message but does not send it, so nothing after it on an ordered channel is delivered. Blood sends one zero byte with the payload type for empty messages (RFC 8831 section 6.6). When a Rust peer skips a number, Blood reads on as soon as every earlier TSN has arrived.

## Rust faults that Blood keeps

- `closed`: `shutdown` does not wait for data that is not sent or not acknowledged.
- An ordered message that waits does not expire before it was sent once, because it has its sequence number already.
- A FORWARD-TSN that was not negotiated is answered with an error whose cause is 0 where 6 is meant.
- After a shutdown both sides repeat themselves for ever.

## Left out

SNAP, sending I-DATA (`sctp-proto` rejects packets that contain it), and limits on how often INIT, COOKIE-ECHO, DATA and RE-CONFIG are retransmitted, which str0m does not set.
