# webrtc

ICE, DTLS, SCTP, SRTP, RTP and SDP without sockets or threads: the parts of `str0m` 0.23 that
`transport` and `engine` use, with our two local patches (`native/opennow-streamer/vendor/str0m`).
You feed it datagrams and the time, and poll it for datagrams, events and the next timeout.

```blood
let rtc = webrtc.RtcConfig.new().set_rtp_mode(true).build(now)?
defer rtc.free()
let _ = rtc.add_local_candidate(webrtc.Candidate.host(addr, .Udp)?)
rtc.start_dtls(true)?
loop {
    match move rtc.poll_output()? {
        .Timeout(at) => { break at }
        .Transmit(t) => { send(t) }
        .Event(e) => { handle(move e) }
    }
}
```

Everything that reaches OpenSSL says `needs { webrtc.Native }`. Provide it once at the root.

## How it differs from the Rust interface

| Rust | Blood | Why |
|---|---|---|
| `Instant`, `Duration` | `u64` nanoseconds; instants are `std.perf.now_ns()` | Blood has no such types |
| `SystemTime` | `u64` Unix nanoseconds | same |
| `Input::Timeout(now)` | `rtc.handle_timeout(now)` | the payload is a borrow |
| `Input::Receive(now, r)`, `rtc.accepts(&input)` | `rtc.handle_receive(now, r)`, `rtc.accepts(r)` | same |
| `rtc.direct_api().f(..)` | `rtc.f(..)` | Blood cannot return a mutable borrow |
| `rtc.sdp_api().accept_offer(o)` | `rtc.accept_offer(o)` | same |
| `let c = rtc.sdp_api(); c.add_media(..); c.apply()` | `let c = webrtc.change.SdpChange.new(); rtc.add_media(mut c, ..); rtc.apply(move c)` | same |
| `rtc.channel(id)` is `Some` | `rtc.has_channel(id)` | same |
| `rtc.channel(id)?.write(b, d)` | `rtc.channel_write(id, b, d)`; an unknown id is `WriteBeforeEstablished` | same |
| `rtc.channel(id)?.buffered_amount()` | `rtc.channel_buffered_amount(id)`, 0 for an unknown id | same |
| `declare_stream_tx(..).write_rtp(w)` | `rtc.declare_stream_tx(..)`, then `rtc.write_rtp(ssrc, w)` | same |
| `stream_rx(&ssrc).is_some()` | `rtc.has_stream_rx(ssrc)` | same |
| `stream_rx_by_mid(m, r).map(ssrc)` | `rtc.stream_rx_ssrc(m, r)` | same |
| `rtc.writer(mid)` + `write` | `rtc.write_media(mid, rid, pt, wallclock, time, data)` | same |
| `writer.request_keyframe(rid, kind)` | `rtc.request_keyframe(mid, rid, kind)` | same |
| `Arc<[u8]>` payloads | `Vec<u8>`, moved | nothing shares them |
| `mid.to_string()`, `Mid::from(s)` | `mid.to_text()`, `Mid.from_str(s)` | no `Deref`; `"$mid"` also works |
| `*ssrc`, `*pt`, `*seq` | `.value` | same |
| `SdpOffer: Deref<Target = Sdp>` | `offer.sdp` | same |
| `media.attrs.push(direction.into())` | `line.set_direction(direction)` | no `Into` |
| dropping `Rtc` | `rtc.free()`, enforced by the compiler | Blood has no destructor for C memory |
| `install_process_default()` | nothing | OpenSSL is the only provider |

## Safer than Rust on purpose

A packet from an unknown SSRC that names a known media section moves that stream only after it opened with
the session's key and proved newer than any seen from its SSRC. str0m moves the stream first, so one forged
packet cuts it off.

## Where it follows the RFCs instead of `sctp-proto`

- A late, repeated or forged INIT leaves a live association alone. When the peer did restart, every open
  channel gets `ChannelClose`, and new channels can be opened.
- A channel with a limit of N retransmissions gets N, not N - 1.
- A message past its lifetime is not sent again, and a message is given up with all its fragments.
- The lifetime starts when the application writes the message, not when it is first sent. An unordered message
  that waits longer than that is never sent. One in flight is given up once its lifetime is over and an answer
  is overdue; it then takes no more room in the congestion window or the send buffer.
- The message written first is sent first, also when it is ordered and later ones are not. Rust sends every
  waiting unordered message before the ordered ones, so mouse movement held up the keys.
- An empty message is sent as one zero byte and no longer blocks an ordered channel. An empty message that
  a Rust peer writes is still lost, but the messages after it arrive.

`parity/sctp/README.md` has the details, and the faults of `sctp-proto` that are kept.

## Left out

Nothing OpenNOW reaches uses these: bandwidth estimation, the pacer and probes, raw packet events,
custom header extensions, merging a pending offer into a new change, offering simulcast (an offer with
it is still answered), SNAP, TCP candidate gathering, DTLS 1.3, and packetizers other than Opus,
G.711, H264 and H265. VP8, VP9, AV1 and H266 still negotiate in SDP and pass through RTP mode; in
frame mode they fail with `PacketError.UnsupportedCodec`.

## Compared with Rust as a whole

`python3 webrtc/parity/stack/run.py [SEEDS]` connects `Rtc` to OpenNOW's str0m in both roles, with SDP and
without it as NVST does, on links that lose and reorder packets, next to str0m connected to itself. The
parts have their own comparisons in the other folders of `parity`.
