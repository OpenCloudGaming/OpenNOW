# OpenNOW str0m patch

This directory is the published `str0m` 0.23.0 crate with upstream fixes backported.
It replaces the crates.io package through `[patch.crates-io]` in
`native/opennow-streamer/Cargo.toml`.

## Provenance

- Source: `str0m-0.23.0.crate` from crates.io, SHA-256
  `840d11fdd44459d71bc7b3dd6796f55e9ac86c8e3fa8678098a8642f5701c5ff` (the checksum the
  workspace lockfile recorded before this patch). Upstream commit for that release:
  `67820c52ff58df5350659063129e94d7d87225e4` (see `.cargo_vcs_info.json`).
- License: `MIT OR Apache-2.0`, unchanged. `LICENSE-MIT.txt` is the crate's own file.
- Removed from the published crate because they are not built as a dependency: `tests/`,
  `examples/`, `docs/`, `logo/`, editor/CI configuration, the crate's own `Cargo.lock`, and the
  `[[test]]`/`[[example]]` targets that referenced them in `Cargo.toml`. `Cargo.toml.orig` is
  the unmodified upstream manifest.

## Changes

### Depacketizer cache

`src/packet/buffer_rx.rs` backports the depacketizer cache invalidation and its
`late_packet_in_front_of_waiting_frame` unit test from upstream commit
`67c6b4e7ccb25a989b65c835b575d6ecf881f84a` (first released in str0m 0.24.0).

In 0.23.0, a frame waiting behind a sequence gap is depacketized ahead and cached under its
queue-index range. A late or retransmitted packet inserted in front of it shifts the queue
without invalidating that cache, so the repaired frame is emitted with the following frame's
payload and timestamp and is reported as contiguous.

### Packet length checks

`src/rtp/srtp.rs` backports the length checks from upstream commit
`e03680b048eb6512522fab8fc33743ba8e16a3dd` (first released in str0m 0.23.1). A packet too short
to hold its header, SRTCP index and authentication tag is now dropped like one that fails
authentication.

`src/rtp/ext.rs` takes the absolute send time change from the same commit: a time earlier than the
platform clock can represent is left as it is instead of underflowing. This can only happen shortly
after boot on Windows, where the clock starts at zero, so it has no test of its own.

The other changes in that commit (REMB, TWCC, data channel allocation and SCTP) are not included.

### STUN message integrity

`src/io/mod.rs` rejects a STUN message whose first attribute is MESSAGE-INTEGRITY, which `is` 0.11
accepts but cannot verify. This check is OpenNOW's own. Upstream fixed the verification in commit
`5a083231e7c182406bcfa0b30900b1b70433bb85`, first released in `is` 0.12.0, which str0m 0.23 cannot
use. The ICE messages str0m acts on always carry another attribute before it.

### Peers without ICE

`src/change/direct.rs` adds `DirectApi::set_fixed_peer`. str0m sends DTLS only after ICE has chosen
an address, but some GeForce NOW alliance seats never answer ICE on the bundle port and expect the
DTLS ClientHello as the first datagram. This is OpenNOW's own and must be carried over to any newer
str0m.

## Verification

- `late_packet_in_front_of_waiting_frame` fails on unpatched 0.23.0
  (`Time not matching 4 != 3`) and passes with the patch.
- `opennow-streamer-transport`'s
  `repairable_delta_loss_waits_for_retransmission_and_stays_contiguous` holds back one
  original SRTP datagram, re-injects it, and requires all 20 frames with their sender
  timestamps and payloads.
- `unprotect_rtp_rejects_payload_shorter_than_tag` and
  `unprotect_rtcp_rejects_packet_shorter_than_overhead` (both AES-GCM profiles) and
  `stun_with_leading_message_integrity_is_rejected` fail on unpatched 0.23.0.
- `opennow-streamer-transport`'s `undersized_rtcp_is_dropped_without_ending_the_session`,
  `undersized_rtp_is_dropped_without_ending_the_session` and
  `malformed_ice_error_response_is_dropped_without_ending_the_session` require a connected session
  to keep delivering video.

- `opennow-streamer-transport`'s `bundle_without_ice_starts_with_dtls_and_never_sends_stun` needs
  `set_fixed_peer`.

## Removal

Delete this directory and its `[patch.crates-io]` entry when the workspace moves to
str0m 0.25.0 or later, which contains these fixes and depends on `is` 0.12, and has another way
to send without ICE. Keep the transport regression tests.
