//! The Rust side of `ice.blood`: the same commands, the same answers.
use is::stun::{StunMessage, StunMessageBuilder, StunPacket, StunTiming, TransId};
use is::{Candidate, DefaultSha1HmacProvider, IceAgent, IceAgentEvent, IceCreds, Protocol, Sha1HmacProvider};
use std::fmt::{Display, Write};
use std::net::SocketAddr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};
use str0m_proto::NonCryptographicRng;

pub fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        write!(s, "{x:02x}").unwrap();
    }
    s
}

pub fn unhex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
        .collect()
}

fn hmac(key: &[u8], payloads: &[&[u8]]) -> [u8; 20] {
    DefaultSha1HmacProvider.sha1_hmac(key, payloads)
}

fn opt<T: Display>(v: Option<T>) -> String {
    v.map_or("-".into(), |v| v.to_string())
}

fn opt_hex(v: Option<&[u8]>) -> String {
    v.map_or("-".into(), |v| format!("x{}", hex(v)))
}

fn opt_ns(v: Option<Duration>) -> String {
    opt(v.map(|d| d.as_nanos()))
}

fn stun(password: &[u8], data: &[u8]) -> String {
    let m = match StunMessage::parse(data) {
        Ok(m) => m,
        Err(e) => return format!("err {}", hex(e.to_string().as_bytes())),
    };
    // The fingerprint is only visible in the debug text.
    let debug = format!("{m:?}");
    let fingerprint = debug.rfind("fingerprint: ").map(|at| {
        let tail = &debug[at + 13..];
        tail[..tail.find(|c: char| !c.is_ascii_digit()).unwrap()].to_string()
    });
    let text = |v: Option<&str>| opt_hex(v.map(str::as_bytes));
    [
        "ok".to_string(),
        format!("{:?}", m.method()),
        format!("{:?}", m.class()),
        hex(&data[8..20]),
        text(m.username()),
        opt(m.split_username().map(|(l, r)| format!("{}/{}", hex(l.as_bytes()), hex(r.as_bytes())))),
        opt(m.error_code().map(|(c, r)| format!("{c}:{}", hex(r.as_bytes())))),
        opt(m.channel_number()),
        opt(m.lifetime()),
        opt(m.xor_peer_address()),
        opt(m.xor_relayed_address()),
        opt(m.mapped_address()),
        opt_hex(m.data()),
        text(m.realm()),
        text(m.nonce()),
        text(m.software()),
        opt(fingerprint),
        opt(m.prio()),
        (m.use_candidate() as u8).to_string(),
        opt(m.ice_controlled()),
        opt(m.ice_controlling()),
        opt(m.network_cost().map(|(n, c)| format!("{n}:{c}"))),
        // Rust panics when MESSAGE-INTEGRITY is the first attribute. Blood answers that it does not verify.
        (catch_unwind(AssertUnwindSafe(|| m.verify(password, hmac))).unwrap_or(false) as u8).to_string(),
    ]
    .join(" ")
}

/// `TransId` cannot be made from bytes, but parsing answers one.
fn trans_id(bytes: &[u8]) -> TransId {
    let mut m = vec![0, 0x11, 0, 0, 0x21, 0x12, 0xa4, 0x42];
    m.extend_from_slice(bytes);
    StunMessage::parse(&m).unwrap().trans_id()
}

fn write(w: &[&str]) -> String {
    let bytes: Vec<Vec<u8>> = w[6..]
        .iter()
        .map(|t| match t.split_once('=').unwrap() {
            ("ec", v) => unhex(v.split_once(':').unwrap().1),
            ("user" | "realm" | "nonce" | "soft" | "data", v) => unhex(v),
            _ => vec![],
        })
        .collect();
    let b = StunMessageBuilder::new();
    let b = match w[1] {
        "0" => b.binding(),
        "1" => b.allocate(),
        "2" => b.refresh(),
        "3" => b.send(),
        "4" => b.data(),
        "5" => b.create_permission(),
        _ => b.channel_bind(),
    };
    let mut b = match w[2] {
        "0" => b.request(),
        "1" => b.indication(),
        "2" => b.success(),
        _ => b.failure(),
    };
    for (t, bytes) in w[6..].iter().zip(&bytes) {
        let (k, v) = t.split_once('=').unwrap();
        let addr = || v.parse::<SocketAddr>().unwrap();
        let text = || std::str::from_utf8(bytes).unwrap();
        b = match k {
            "user" => b.username(text()),
            "ec" => b.error_code(v.split_once(':').unwrap().0.parse().unwrap(), text()),
            "ch" => b.channel_number(v.parse().unwrap()),
            "life" => b.lifetime(v.parse().unwrap()),
            "peer" => b.xor_peer_address(addr()),
            "relay" => b.xor_relayed_address(addr()),
            "mapped" => b.xor_mapped_address(addr()),
            "data" => b.data(bytes),
            "realm" => b.realm(text()),
            "nonce" => b.nonce(text()),
            "soft" => b.software(text()),
            "prio" => b.prio(v.parse().unwrap()),
            "uc" => b.use_candidate(),
            "cd" => b.ice_controlled(v.parse().unwrap()),
            "cg" => b.ice_controlling(v.parse().unwrap()),
            _ => unreachable!("{k}"),
        };
    }
    let password = unhex(w[4].trim_start_matches('-'));
    let mut out = vec![0; w[5].parse().unwrap()];
    let id = trans_id(&unhex(w[3]));
    match b.build(id).to_bytes((w[4] != "-").then_some(&password[..]), &mut out, hmac) {
        Ok(n) => format!("ok {}", hex(&out[..n])),
        Err(e) => format!("err {}", hex(e.to_string().as_bytes())),
    }
}

fn made(w: &[&str]) -> Result<Candidate, is::IceError> {
    let addr = |i: usize| w[i].parse::<SocketAddr>().unwrap();
    match w[0] {
        "sdp" => Candidate::from_sdp_string(&String::from_utf8(unhex(w[1])).unwrap()),
        "host" => Candidate::host(addr(1), w[3]),
        "srflx" => Candidate::server_reflexive(addr(1), addr(2), w[3]),
        _ => Candidate::relayed(addr(1), addr(2), w[3]),
    }
}

fn candidate(w: &[&str]) -> String {
    match made(w) {
        Ok(c) => format!(
            "ok {} {} {} {} {} {} {}",
            c.kind(),
            c.proto(),
            c.addr(),
            c.local(),
            c.prio(),
            opt(c.tcptype()),
            hex(c.to_sdp_string().as_bytes())
        ),
        Err(e) => format!("err {}", hex(e.to_string().as_bytes())),
    }
}

fn timing(w: &[&str]) -> String {
    let ns = |i: usize| Duration::from_nanos(w[i].parse().unwrap());
    let t = StunTiming { initial_rto: ns(1), max_rto: ns(2), max_retransmits: w[3].parse().unwrap() };
    let mut out = format!("ok {} {}", t.timeout().as_nanos(), t.stun_last_resend_delay().as_nanos());
    for n in 0..14 {
        write!(out, " {}", t.stun_resend_delay(n).as_nanos()).unwrap();
    }
    out
}

struct Agent {
    agent: IceAgent,
    rng: u64,
}

/// Agents by number, as the Blood program keeps them. Virtual time counts nanoseconds from `epoch`.
pub struct Answers {
    agents: Vec<Agent>,
    epoch: Instant,
}

fn creds(w: &[&str]) -> IceCreds {
    IceCreds { ufrag: w[2].into(), pass: w[3].into() }
}

fn event(e: IceAgentEvent) -> String {
    match e {
        IceAgentEvent::IceRestart(c) => format!("restart/{}/{}", c.ufrag, c.pass),
        IceAgentEvent::IceConnectionStateChange(s) => format!("state/{s:?}"),
        IceAgentEvent::DiscoveredRecv { proto, source } => format!("recv/{proto}/{source}"),
        IceAgentEvent::NominatedSend { proto, source, destination } => {
            format!("send/{proto}/{source}/{destination}")
        }
    }
}

impl Answers {
    pub fn new() -> Self {
        Answers { agents: vec![], epoch: Instant::now() }
    }

    pub fn answer(&mut self, line: &str) -> String {
        let w: Vec<&str> = line.split(' ').collect();
        match w[0] {
            "stun" => stun(&unhex(w[1]), &unhex(w[2])),
            "write" => write(&w),
            "candidate" => candidate(&w[1..]),
            "preference" => match made(&w[2..]) {
                Ok(c) => format!("ok {}", is::default_local_preference(&c, w[1].parse().unwrap())),
                Err(_) => "err".into(),
            },
            "timing" => timing(&w),
            "reset" => {
                self.agents.clear();
                "ok".into()
            }
            "new" => {
                let outside = NonCryptographicRng::swap_state(w[1].parse().unwrap());
                let agent = IceAgent::new(creds(&w));
                self.agents.push(Agent { agent, rng: NonCryptographicRng::swap_state(outside) });
                "ok".into()
            }
            _ => {
                let i: usize = w[1].parse().unwrap();
                let outside = NonCryptographicRng::swap_state(self.agents[i].rng);
                let reply = self.agent(i, &w);
                self.agents[i].rng = NonCryptographicRng::swap_state(outside);
                reply
            }
        }
    }

    fn agent(&mut self, i: usize, w: &[&str]) -> String {
        let epoch = self.epoch;
        let a = &mut self.agents[i].agent;
        let n = |i: usize| w[i].parse::<u64>().unwrap();
        let at = |i: usize| epoch + Duration::from_nanos(n(i));
        match w[0] {
            "creds" => a.set_local_credentials(creds(w)),
            "peer" => a.set_remote_credentials(creds(w)),
            "controlling" => a.set_controlling(w[2] == "1"),
            "lite" => a.set_ice_lite(w[2] == "1"),
            "rto" => a.set_initial_stun_rto(Duration::from_nanos(n(2))),
            "max-rto" => a.set_max_stun_rto(Duration::from_nanos(n(2))),
            "retransmits" => a.set_max_stun_retransmits(n(2) as usize),
            "pairs" => a.set_max_candidate_pairs(n(2) as usize),
            "advance" => a.set_timing_advance(Duration::from_nanos(n(2))),
            "tie" => a.set_control_tie_breaker(n(2)),
            "mtu" => a.set_mtu(n(2) as usize..=n(3) as usize),
            "local" => {
                return a.add_local_candidate(made(&w[2..]).unwrap()).map_or("-".into(), |c| format!("[{c}]"));
            }
            "remote" => a.add_remote_candidate(made(&w[2..]).unwrap()),
            "invalidate" => return (a.invalidate_candidate(&made(&w[2..]).unwrap()) as u8).to_string(),
            "restart" => a.ice_restart(creds(w), w[4] == "1"),
            "recreate" => a.recreate_candidate_pairs(),
            "timeout" => a.handle_timeout(at(2)),
            "packet" => {
                let data = unhex(w[6]);
                let Ok(message) = StunMessage::parse(&data) else { return "unreadable".into() };
                let accepted = a.accepts_message(&message);
                let proto = Protocol::try_from(w[3]).unwrap();
                let (source, destination) = (w[4].parse().unwrap(), w[5].parse().unwrap());
                let packet = StunPacket { proto, source, destination, message };
                return format!("{}{}", accepted as u8, a.handle_packet(at(2), packet) as u8);
            }
            "poll" => return self.poll(i, n(2)),
            _ => unreachable!("{w:?}"),
        }
        "ok".into()
    }

    fn poll(&mut self, i: usize, max: u64) -> String {
        let a = &mut self.agents[i].agent;
        let mut out = String::from("tx");
        for _ in 0..max {
            let Some(t) = a.poll_transmit() else { break };
            write!(out, " {}/{}/{}/{}", t.proto, t.source, t.destination, hex(&t.contents)).unwrap();
        }
        out.push_str(" ev");
        while let Some(e) = a.poll_event() {
            write!(out, " {}", event(e)).unwrap();
        }
        let s = a.stats();
        let at = opt_ns(a.poll_timeout().map(|t| t - self.epoch));
        write!(out, " at {at} {:?} {} {}", a.state(), a.controlling() as u8, a.ice_lite() as u8).unwrap();
        for n in [
            s.bind_request_sent,
            s.bind_success_recv,
            s.bind_request_recv,
            s.discovered_recv_count,
            s.nomination_send_count,
        ] {
            write!(out, " {n}").unwrap();
        }
        let (rtt, total) = (opt_ns(a.nominated_pair_rtt()), opt_ns(a.nominated_pair_total_rtt()));
        write!(out, " {rtt} {total} {}", opt(a.nominated_pair_responses_received())).unwrap();
        out.push_str(" local");
        for c in a.local_candidates() {
            write!(out, " [{c}]").unwrap();
        }
        out.push_str(" remote");
        for c in a.remote_candidates() {
            write!(out, " [{c}] {}", a.has_viable_remote_candidate(c.addr()) as u8).unwrap();
        }
        out
    }
}
