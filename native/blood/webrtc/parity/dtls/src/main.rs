//! The Rust end of `run.py`. Arguments: `client|server`, own port, peer port, percent of datagrams
//! to drop in each direction (which also turns on reordering), seed.
use std::net::UdpSocket;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dimpl::{Config, Dtls, Output};
use sha2::{Digest, Sha256};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

struct Link {
    state: u64,
    loss: u64,
    held: Option<Vec<u8>>,
}

impl Link {
    fn next(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state % 100
    }

    fn pass(&mut self, packet: Vec<u8>) -> Vec<Vec<u8>> {
        if self.loss == 0 {
            return vec![packet];
        }
        if self.next() < self.loss {
            return vec![];
        }
        if self.held.is_none() && self.next() < 20 {
            self.held = Some(packet);
            return vec![];
        }
        let mut out = vec![packet];
        out.extend(self.held.take());
        out
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let active = args[1] == "client";
    let peer = format!("127.0.0.1:{}", args[3]);
    let loss = args[4].parse().unwrap();
    let seed: u64 = args[5].parse().unwrap();
    let mut out_link = Link { state: seed * 2 + 1, loss, held: None };
    let mut in_link = Link { state: seed * 7 + 3, loss, held: None };
    let socket = UdpSocket::bind(format!("127.0.0.1:{}", args[2])).unwrap();
    socket.set_read_timeout(Some(Duration::from_millis(2))).unwrap();

    let cert = dimpl::certificate::generate_self_signed_certificate().unwrap();
    println!("local sha-256 {}", hex(&Sha256::digest(&cert.certificate)));
    let config = Config::builder().use_server_cookie(false).mtu(1150).build().unwrap();
    let started = Instant::now();
    let mut dtls = Dtls::new_12(Arc::new(config), cert, started);
    dtls.set_active(active);
    dtls.handle_timeout(started).unwrap();

    let mut buf = vec![0; 4096];
    let mut next_timeout;
    let mut connected = false;
    let mut sent = 0;
    let mut echoes = 0;
    let mut closing = false;
    while started.elapsed() < Duration::from_secs(60) {
        loop {
            match dtls.poll_output(&mut buf) {
                Output::Packet(p) => {
                    for p in out_link.pass(p.to_vec()) {
                        socket.send_to(&p, &peer).unwrap();
                    }
                }
                Output::Timeout(at) => {
                    next_timeout = at;
                    break;
                }
                Output::Connected => {
                    println!("connected");
                    connected = true;
                }
                Output::PeerCert(der) => println!("remote sha-256 {}", hex(&Sha256::digest(der))),
                Output::KeyingMaterial(km, profile) => {
                    let id = match format!("{profile:?}").as_str() {
                        "AES128_CM_SHA1_80" => 1,
                        "AEAD_AES_128_GCM" => 7,
                        "AEAD_AES_256_GCM" => 8,
                        other => panic!("{other}"),
                    };
                    println!("keys {id} {}", hex(&Sha256::digest(&km[..])));
                }
                Output::ApplicationData(data) => {
                    assert!(data.len() == 1000 && data.iter().all(|b| *b == data[0]));
                    echoes += 1;
                }
                other => println!("{other:?}"),
            }
        }
        if dtls.is_closed() {
            break;
        }
        if connected && sent < 200 {
            dtls.send_application_data(&vec![sent as u8; 1000]).unwrap();
            sent += 1;
        } else if sent == 200 && !closing && started.elapsed() > Duration::from_secs(1) && echoes >= if loss == 0 { 200 } else { 1 } {
            closing = true;
            in_link.loss = 0;
            out_link.loss = 0;
            println!("echoes {}", if loss == 0 { echoes.to_string() } else { "some".into() });
            dtls.close().unwrap();
        }
        // Not only when `next_timeout` is due: dimpl 0.7.2 arms the retransmission timer of a new
        // flight in `handle_timeout`, but until then `poll_output` reports the 40 s limit instead.
        // A caller that waits for the reported time, as str0m does, never retransmits.
        let now = Instant::now();
        if !connected || next_timeout <= now {
            dtls.handle_timeout(now).unwrap();
        }
        if let Ok((n, _)) = socket.recv_from(&mut buf) {
            for p in in_link.pass(buf[..n].to_vec()) {
                dtls.handle_packet(&p).unwrap();
            }
        }
    }
}
