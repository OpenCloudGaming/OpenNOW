//! A session in simulated time whose upload loses packets: the shipped input delivery, data channels, DTLS
//! and SCTP between two ends in memory. `../upload.blood` does the same with the Blood port and prints the
//! same line; `../upload.py` runs both and explains the numbers.

use super::*;
use str0m::{Candidate, Input, Output};

const OUTAGE_EVERY_MS: u64 = 20_000;
const KEY_EVERY_MS: u64 = 250;
const KEY_HELD_MS: u64 = 80;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// One direction: what is under way with the time it arrives, and which datagrams never do.
struct Wire {
    under_way: VecDeque<(u64, str0m::net::Transmit)>,
    random: Random,
    latency: u64,
    loss: u64,
    out: bool,
    sent: u64,
}

impl Wire {
    fn new(latency: u64, seed: u64) -> Self {
        Self { under_way: VecDeque::new(), random: Random(seed), latency, loss: 0, out: false, sent: 0 }
    }

    fn carry(&mut self, now: u64, packet: str0m::net::Transmit) {
        self.sent += 1;
        let lost = self.random.next() % 100_000 < self.loss;
        if !lost && !self.out {
            self.under_way.push_back((now + self.latency, packet));
        }
    }
}

fn at(ms: u64) -> Instant {
    crate::set_trace_now(ms * 1_000_000);
    crate::trace_at(ms * 1_000_000)
}

fn introduce(rtc: &mut Rtc, peer: &mut Rtc, own: SocketAddr, other: SocketAddr, active: bool) {
    rtc.add_local_candidate(Candidate::host(own, "udp").unwrap());
    rtc.add_remote_candidate(Candidate::host(other, "udp").unwrap());
    let (fingerprint, credentials) = (peer.direct_api().local_dtls_fingerprint().clone(), peer.direct_api().local_ice_credentials());
    let mut api = rtc.direct_api();
    api.set_remote_fingerprint(fingerprint);
    api.set_remote_ice_credentials(credentials);
    api.set_ice_controlling(active);
    api.start_dtls(active).unwrap();
}

fn send(rtc: &mut Rtc, now: u64, wire: &mut Wire, events: &mut Vec<Event>) {
    loop {
        match rtc.poll_output().expect("poll") {
            Output::Timeout(_) => return,
            Output::Transmit(packet) => wire.carry(now, packet),
            Output::Event(event) => events.push(event),
        }
    }
}

/// Runs the timers of `rtc` and hands it what has arrived, sending after each as the app does.
fn turn(rtc: &mut Rtc, now: u64, from: &mut Wire, to: &mut Wire, events: &mut Vec<Event>) {
    rtc.handle_input(Input::Timeout(at(now))).expect("timer");
    send(rtc, now, to, events);
    while from.under_way.front().is_some_and(|(due, _)| *due <= now) {
        let (_, p) = from.under_way.pop_front().unwrap();
        let contents = (&*p.contents).try_into().expect("datagram");
        let packet = Receive { proto: p.proto, source: p.source, destination: p.destination, contents };
        rtc.handle_input(Input::Receive(at(now), packet)).expect("receive");
        send(rtc, now, to, events);
    }
}

fn motion(at_us: u64) -> Vec<u8> {
    let mut bytes = vec![0; 22];
    bytes[..4].copy_from_slice(&7_u32.to_le_bytes());
    bytes[5] = 1;
    bytes[14..].copy_from_slice(&at_us.to_be_bytes());
    bytes
}

fn key(pressed: bool, at_us: u64) -> Vec<u8> {
    let mut bytes = vec![0; 18];
    bytes[..4].copy_from_slice(&if pressed { 3_u32 } else { 4 }.to_le_bytes());
    bytes[5] = 65;
    bytes[10..].copy_from_slice(&at_us.to_be_bytes());
    bytes
}

/// `loss` is in lost packets per 100,000.
pub fn run(hertz: u64, loss: u64, outage_ms: u64, round_trip_ms: u64, seconds: u64, seed: u64) {
    let started = Instant::now();
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    at(0);
    let (mut client, mut server) = (create_nvst_bundle_rtc(&socket).unwrap(), create_nvst_bundle_rtc(&socket).unwrap());
    let (here, there) = ("192.0.2.1:1000".parse().unwrap(), "192.0.2.2:2000".parse().unwrap());
    introduce(&mut client, &mut server, here, there, true);
    introduce(&mut server, &mut client, there, here, false);
    let channels = NvstInputChannels::create(&mut client, true);
    NvstInputChannels::create(&mut server, true);
    client.direct_api().start_sctp(true);
    server.direct_api().start_sctp(false);
    let (mut up, mut down) = (Wire::new(round_trip_ms / 2, seed), Wire::new(round_trip_ms / 2, 0));
    let (mut codec, mut delivery) = (NvstInputCodec::default(), NvstInputDelivery::default());
    let (mut start, mut now) = (None, 0);
    let (mut moves, mut keys, mut arrived, mut late, mut oldest_move) = (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let (mut last_arrival, mut longest_gap, mut slowest_release, mut keys_arrived) = (0, 0, 0, 0_u64);
    let (mut reports, mut refused) = (0_u64, 0_u64);
    let mut waiting = VecDeque::new();
    let mut ended = "-".to_owned();
    let mut ages = Vec::new();
    loop {
        now += 1;
        assert!(start.is_some() || now < 10_000, "no connection");
        let time = now - start.unwrap_or(now);
        up.out = time % OUTAGE_EVERY_MS >= OUTAGE_EVERY_MS / 2 && time % OUTAGE_EVERY_MS < OUTAGE_EVERY_MS / 2 + outage_ms;
        let (mut events, mut replies) = (Vec::new(), Vec::new());
        turn(&mut server, now, &mut up, &mut down, &mut events);
        turn(&mut client, now, &mut down, &mut up, &mut replies);
        if start.is_none() && channels.send_keepalive(&mut client, 1) {
            start = Some(now);
            (up.loss, up.sent) = (loss, 0);
            last_arrival = now;
        } else if start.is_some() && ended == "-" {
            if time >= seconds * 1000 {
                break;
            }
            let mut input = Vec::new();
            if time * hertz % 1000 < hertz {
                moves += 1;
                input.push(motion(now * 1000));
            }
            if time % KEY_EVERY_MS == 0 || time % KEY_EVERY_MS == KEY_HELD_MS {
                let pressed = time % KEY_EVERY_MS == 0;
                keys += 1;
                if !pressed {
                    waiting.push_back(now);
                }
                input.push(key(pressed, now * 1000));
            }
            let mut result = delivery.flush(|message| channels.send_encoded(&mut client, message));
            for bytes in input {
                if result.is_ok() {
                    result = delivery.submit(&mut codec, &bytes, now * 1000, |message| channels.send_encoded(&mut client, message));
                }
            }
            if let Err(error) = result {
                ended = format!("{}s:{}", time / 1000, match error {
                    NvstInputDeliveryError::Closed => "closed",
                    NvstInputDeliveryError::Exhausted => "exhausted",
                    NvstInputDeliveryError::Encoding(_) => "encoding",
                });
            }
            // Frame acknowledgements at 120 fps and quality reports share the channel of the movement.
            for (every, bytes) in [(25, 106), (150, 56)] {
                if time * 3 % every < 3 {
                    reports += 1;
                    refused += u64::from(!channels.send_partial_control(&mut client, &vec![0; bytes]));
                }
            }
            if time % 3000 == 0 {
                channels.send_keepalive(&mut client, 0);
            }
        }
        send(&mut client, now, &mut up, &mut replies);
        if ended == "-" && replies.iter().any(|event| matches!(event, Event::ChannelClose(_))) {
            ended = format!("{}s:channel", time / 1000);
        }
        for event in events {
            let Event::ChannelData(data) = event else { continue };
            let bytes = &data.data;
            if bytes.len() < 28 || bytes[..2] != [0x06, 0x02] {
                continue;
            }
            let sent = u64::from_le_bytes(bytes[bytes.len() - 8..].try_into().unwrap()) / 1000;
            longest_gap = longest_gap.max(now - last_arrival);
            last_arrival = now;
            match bytes[16] {
                7 => {
                    arrived += 1;
                    late += u64::from(now - sent > 300);
                    oldest_move = oldest_move.max(now - sent);
                }
                3 => keys_arrived += 1,
                4 => {
                    keys_arrived += 1;
                    waiting.retain(|at| *at != sent);
                    ages.push(now - sent);
                    slowest_release = slowest_release.max(now - sent);
                }
                _ => {}
            }
        }
        if ended != "-" {
            break;
        }
    }
    longest_gap = longest_gap.max(now - last_arrival);
    if let Some(at) = waiting.front() {
        slowest_release = slowest_release.max(now - at);
    }
    ages.sort_unstable();
    let percentile = |share: usize| ages.get(ages.len() * share / 100).copied().unwrap_or(0);
    println!(
        "moves={moves} dropped={} arrived={arrived} late={late} oldest_move_ms={oldest_move} longest_gap_ms={longest_gap} release_p50_ms={} release_p99_ms={} release_max_ms={slowest_release} keys={keys} keys_arrived={keys_arrived} reports={reports} refused={refused} packets={} ended={ended} cpu_ms={}",
        delivery.snapshot().dropped_motion, percentile(50), percentile(99), up.sent, started.elapsed().as_millis()
    );
}
