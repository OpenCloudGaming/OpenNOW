//! Copied into `str0m` by `check.py`: one data channel endpoint, driven by the commands that
//! `endpoint.blood` also reads. The channel bookkeeping follows `Rtc`.
use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

use crate::channel::{ChannelConfig, ChannelHandler, Reliability};
use crate::sctp::{RtcSctp, SctpEvent};

fn hex(raw: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(raw.len() * 2);
    for b in raw {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

fn unhex(text: &str) -> Vec<u8> {
    let digit = |c: u8| if c <= b'9' { c - b'0' } else { c - b'a' + 10 };
    text.trim_start_matches('-').as_bytes().chunks(2).map(|p| digit(p[0]) << 4 | digit(p[1])).collect()
}

fn hash(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf29ce484222325, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
}

fn payload(len: usize, seed: usize) -> Vec<u8> {
    (0..len).map(|i| (seed * 31 + i * 7 + (i >> 8)) as u8).collect()
}

/// `secrets` fixes the tag, first TSN and cookie of the next association, where that is possible.
pub fn run(secrets: fn(u32, u32, &[u8], Instant)) {
    let base = Instant::now();
    let at = |ns: &str| base + Duration::from_nanos(ns.parse().unwrap());
    let mut sctp = RtcSctp::new(1200);
    let mut chan = ChannelHandler::default();
    let mut hold = false;
    let mut fixed = (1, 1, vec![0; 32]);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let w: Vec<&str> = line.split(' ').collect();
        let n = |i: usize| w[i].parse::<usize>().unwrap();
        match w[0] {
            "new" => {
                fixed = (w[2].parse().unwrap(), w[3].parse().unwrap(), unhex(w[4]));
                sctp = RtcSctp::new(n(1));
                chan = ChannelHandler::default();
                hold = false;
            }
            "init" => {
                secrets(fixed.0, fixed.1, &fixed.2, at(w[2]));
                let max = w[3].parse().ok();
                if let Err(e) = sctp.init(w[1] == "1", at(w[2]), None, max) {
                    writeln!(out, "failed {e}").unwrap();
                }
            }
            "open" => {
                let config = ChannelConfig {
                    ordered: w[1] == "1",
                    reliability: match w[2] {
                        "0" => Reliability::Reliable,
                        "1" => Reliability::MaxRetransmits { retransmits: n(3) as u16 },
                        _ => Reliability::MaxPacketLifetime { lifetime: n(3) as u16 },
                    },
                    negotiated: w[4].parse().ok(),
                    label: String::from_utf8(unhex(w[5])).unwrap(),
                    protocol: String::from_utf8(unhex(w[6])).unwrap(),
                };
                let id = chan.new_channel(&config);
                chan.confirm(id, config);
            }
            // Behind the channel bookkeeping's back.
            "openstream" => sctp.open_stream(n(1) as u16, ChannelConfig { negotiated: Some(n(1) as u16), ..Default::default() }),
            "closestream" => {
                if let Some(id) = chan.channel_id_by_stream_id(n(1) as u16) {
                    chan.close_channel(id, &mut sctp);
                }
            }
            "close" => {
                if let Err(e) = sctp.close() {
                    writeln!(out, "failed {e}").unwrap();
                }
            }
            "write" => {
                let id = n(1) as u16;
                if sctp.is_open(id) {
                    let data = payload(n(3), n(4));
                    match sctp.write(id, w[2] == "1", &data) {
                        Ok(len) => writeln!(out, "wrote {len} {}", hash(&data)).unwrap(),
                        Err(e) => writeln!(out, "failed {e}").unwrap(),
                    }
                } else {
                    writeln!(out, "notopen").unwrap();
                }
            }
            "low" => {
                if sctp.is_open(n(1) as u16) {
                    sctp.set_buffered_amount_low_threshold(n(1) as u16, n(2));
                }
            }
            "input" => sctp.handle_input(at(w[1]), &unhex(w[2])),
            "timeout" => {
                sctp.handle_timeout(at(w[1]));
                chan.handle_timeout(at(w[1]), &mut sctp);
            }
            // `poll` prints zero where this underflows.
            "available" => writeln!(out, "available {}", sctp.available()).unwrap(),
            // Gives the next batch of packets back once.
            "hold" => hold = true,
            "poll" => {
                while let Some(e) = sctp.poll() {
                    match e {
                        SctpEvent::Transmit { mut packets } => {
                            if hold {
                                hold = false;
                                let rest = packets.split_off(packets.len() / 2);
                                writeln!(out, "held {}", rest.len()).unwrap();
                                sctp.push_back_transmit(rest);
                            }
                            for p in packets {
                                writeln!(out, "tx {}", hex(&p)).unwrap();
                            }
                        }
                        SctpEvent::Open { id, label } => {
                            chan.ensure_channel_id_for(id);
                            writeln!(out, "open {id} {:?} {}", chan.channel_id_by_stream_id(id).unwrap(), hex(label.as_bytes())).unwrap();
                            let c = sctp.config(id).unwrap();
                            let (kind, value) = match c.reliability {
                                Reliability::Reliable => (0, 0),
                                Reliability::MaxRetransmits { retransmits } => (1, retransmits),
                                Reliability::MaxPacketLifetime { lifetime } => (2, lifetime),
                            };
                            writeln!(out, "config {} {kind} {value} {}", c.ordered as u8, hex(c.protocol.as_bytes())).unwrap();
                        }
                        SctpEvent::Close { id, reset_pending } => {
                            if let Some(channel) = chan.channel_id_by_stream_id(id) {
                                chan.remove_channel(channel, reset_pending);
                            }
                            writeln!(out, "closed {id} {}", reset_pending as u8).unwrap();
                        }
                        SctpEvent::StreamResetComplete { id } => {
                            chan.stream_reset_complete(id);
                            writeln!(out, "reset {id}").unwrap();
                        }
                        SctpEvent::Data { id, binary, data } => {
                            writeln!(out, "data {id} {} {} {}", binary as u8, data.len(), hash(&data)).unwrap()
                        }
                        SctpEvent::BufferedAmountLow { id } => writeln!(out, "low {id}").unwrap(),
                        SctpEvent::AssociationLost => {
                            chan.association_lost();
                            writeln!(out, "lost").unwrap();
                        }
                    }
                }
                let ns = |t: Option<Instant>| match t {
                    None => "-".to_string(),
                    Some(t) => t.checked_duration_since(base).map_or(0, |d| d.as_nanos()).to_string(),
                };
                let (a, b) = (ns(sctp.poll_timeout()), ns(chan.poll_timeout(&sctp)));
                let available = sctp.available();
                let available = if available > 128 * 1024 { 0 } else { available };
                writeln!(out, "state {a} {b} {}{}{} {available}", sctp.is_inited() as u8, sctp.is_closing() as u8, sctp.is_closed() as u8).unwrap();
            }
            other => panic!("unknown command {other}"),
        }
        writeln!(out, ".").unwrap();
        out.flush().unwrap();
    }
}
