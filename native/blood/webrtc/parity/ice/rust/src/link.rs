//! Two agents on a simulated link in virtual time. One end is the Blood program, asked over a pipe.
use crate::answer::{Answers, hex, unhex};
use crate::corpus::{Dice, mutate};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const MS: u64 = 1_000_000;
const SEC: u64 = 1_000 * MS;
/// Long after boot, because Rust orders some instants by going back a minute.
const START: u64 = 100 * SEC;

pub struct Blood {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Blood {
    pub fn start(command: &[String]) -> Self {
        let mut child = Command::new(&command[0])
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the Blood program starts");
        let output = BufReader::new(child.stdout.take().unwrap());
        Blood { input: child.stdin.take(), child, output }
    }

    fn answer(&mut self, line: &str) -> String {
        writeln!(self.input.as_mut().unwrap(), "{line}").expect("the Blood program is running");
        let mut reply = String::new();
        self.output.read_line(&mut reply).unwrap();
        assert!(reply.ends_with('\n'), "the Blood program stopped at: {line}");
        reply.pop();
        reply
    }
}

impl Drop for Blood {
    fn drop(&mut self) {
        self.input.take();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Lite { Nobody, One(usize), Both }

struct Plan {
    /// Which end's answers come from Blood. The other end is Rust.
    blood_end: usize,
    /// Every command goes to both implementations, whose answers must be the same.
    lockstep: bool,
    controlling: [bool; 2],
    lite: Lite,
    loss: u64,
    duplicates: u64,
    latency: u64,
    jitter: u64,
    corrupt: u64,
    nat: Option<bool>,
    chaos: bool,
}

enum What {
    Datagram { to: usize, proto: String, source: String, destination: String, data: String },
    /// Commands for an agent, in order.
    Signal { to: usize, lines: Vec<String> },
    PathDies,
    Restart,
    Chaos,
}

#[derive(Default)]
pub struct Totals {
    counts: BTreeMap<String, u64>,
}

impl Totals {
    fn add(&mut self, what: impl Into<String>, n: u64) {
        *self.counts.entry(what.into()).or_default() += n;
    }
    pub fn print(&self) {
        for (what, n) in &self.counts {
            println!("{n:>10}  {what}");
        }
    }
}

struct World<'a> {
    d: Dice,
    plan: Plan,
    rust: Answers,
    blood: &'a mut Blood,
    totals: &'a mut Totals,
    now: u64,
    queue: BinaryHeap<Reverse<(u64, u64)>>,
    waiting: BTreeMap<u64, What>,
    sequence: u64,
    timers: [Option<u64>; 2],
    state: [String; 2],
    nominated: [Option<(String, String)>; 2],
    signal_time: [u64; 2],
    alive: bool,
    /// Address translation in front of end 0: inside and remote address to outside address.
    nat: BTreeMap<(String, String), String>,
    history: Vec<String>,
    accepted: [u64; 2],
    generation: u64,
}

const OUTSIDE: &str = "198.51.100.7";

impl World<'_> {
    fn ask(&mut self, end: usize, line: String) -> String {
        let from_blood = self.plan.blood_end == end;
        let reply = if self.plan.lockstep {
            let (want, got) = (self.rust.answer(&line), self.blood.answer(&line));
            self.totals.add("answers compared with Rust", 1);
            if want != got {
                for old in self.history.iter().rev().take(12).rev() { println!("    {old}") }
                println!("  {line}\nrust  {want}\nblood {got}");
                std::process::exit(1);
            }
            got
        } else if from_blood {
            self.blood.answer(&line)
        } else {
            self.rust.answer(&line)
        };
        self.history.push(line);
        reply
    }

    fn at(&mut self, time: u64, what: What) {
        self.sequence += 1;
        self.queue.push(Reverse((time, self.sequence)));
        self.waiting.insert(self.sequence, what);
    }

    /// Signalling is slow at times, but loses and reorders nothing.
    fn signal(&mut self, to: usize, lines: Vec<String>) {
        let delay = self.d.pick(&[1, 20, 300]) * MS + self.d.below(MS);
        self.signal_time[to] = self.signal_time[to].max(self.now + delay) + 1;
        self.at(self.signal_time[to], What::Signal { to, lines });
    }

    fn add_local(&mut self, end: usize, what: &str) {
        let reply = self.ask(end, format!("local {end} {what}"));
        if let Some(line) = reply.strip_prefix('[') {
            let sdp = hex(line.trim_end_matches(']').as_bytes());
            self.signal(1 - end, vec![format!("remote {} sdp {sdp}", 1 - end)]);
        }
    }

    /// Takes everything out of an agent and acts on it.
    fn drain(&mut self, end: usize) {
        let max = if self.d.chance(90) { 50 } else { self.d.below(2) };
        let reply = self.ask(end, format!("poll {end} {max}"));
        let (sent, rest) = reply.strip_prefix("tx").unwrap().split_once(" ev").unwrap();
        let (events, rest) = rest.split_once(" at ").unwrap();
        for t in sent.split(' ').skip(1) { self.send(end, t) }
        for e in events.split(' ').skip(1) {
            let p: Vec<&str> = e.split('/').collect();
            match p[0] {
                "restart" => self.signal(1 - end, vec![format!("peer {} {} {}", 1 - end, p[1], p[2])]),
                "state" => {
                    self.totals.add(format!("state {}", p[1]), 1);
                    self.state[end] = p[1].into();
                }
                "send" => self.nominated[end] = Some((p[2].into(), p[3].into())),
                _ => {}
            }
        }
        if let Ok(at) = rest.split(' ').next().unwrap().parse::<u64>() {
            let late = if self.d.chance(20) { self.d.below(8 * MS) } else { 0 };
            self.timers[end] = Some(at.max(self.now) + late);
        }
    }

    fn send(&mut self, from: usize, t: &str) {
        let p: Vec<&str> = t.split('/').collect();
        let (proto, mut source, mut destination, data) = (p[0].to_string(), p[1].to_string(), p[2].to_string(), p[3].to_string());
        if self.plan.blood_end == from { self.totals.add("datagrams from Blood to Rust", 1) } else { self.totals.add("datagrams from Rust to Blood", 1) }
        // Port 9999 answers nobody, and private addresses are not reachable through the translator.
        if !self.alive || source.ends_with(":9999") || destination.ends_with(":9999") || self.d.chance(self.plan.loss) { return }
        if let Some(symmetric) = self.plan.nat {
            if from == 0 && source.starts_with("10.") {
                let key = (source.clone(), if symmetric { destination.clone() } else { String::new() });
                let port = 20000 + self.nat.len();
                source = self.nat.entry(key).or_insert(format!("{OUTSIDE}:{port}")).clone();
            } else if from == 1 && destination.starts_with("10.") {
                return;
            } else if from == 1 && destination.starts_with(OUTSIDE) {
                let inside = self.nat.iter().find(|((_, to), out)| **out == destination && (!symmetric || *to == source));
                let Some(((inside, _), _)) = inside else { return };
                destination = inside.clone();
            }
        }
        let copies = if self.d.chance(self.plan.duplicates) { 2 } else { 1 };
        for _ in 0..copies {
            let mut data = data.clone();
            if self.d.chance(self.plan.corrupt) {
                let mut bytes = unhex(&data);
                mutate(&mut self.d, &mut bytes);
                data = hex(&bytes);
            }
            let odd_source = self.plan.chaos && self.d.chance(2);
            let source = if odd_source { format!("203.0.113.{}:7", self.d.below(200)) } else { source.clone() };
            let delay = self.plan.latency + self.d.below(self.plan.jitter + 1);
            let what = What::Datagram { to: 1 - from, proto: proto.clone(), source, destination: destination.clone(), data };
            self.at(self.now + delay, what);
        }
    }

    fn run_until(&mut self, end: u64, done: impl Fn(&Self) -> bool) -> bool {
        while !done(self) {
            let queued = self.queue.peek().map(|q| q.0.0);
            let timer = (0..2).filter_map(|i| Some((self.timers[i]?, i))).min();
            let next = [queued, timer.map(|t| t.0)].into_iter().flatten().min().unwrap_or(end);
            if next > end {
                self.now = end;
                return false;
            }
            self.now = self.now.max(next);
            if queued == Some(next) {
                let id = self.queue.pop().unwrap().0.1;
                let what = self.waiting.remove(&id).unwrap();
                self.perform(what);
            } else {
                let i = timer.unwrap().1;
                self.timers[i] = None;
                self.ask(i, format!("timeout {i} {}", self.now));
                self.drain(i);
            }
        }
        true
    }

    fn perform(&mut self, what: What) {
        match what {
            What::Datagram { to, proto, source, destination, data } => {
                // The clock of a socket and the clock of a timer need not agree.
                let behind = if self.plan.chaos && self.d.chance(5) { self.d.below(3 * SEC) } else { 0 };
                let reply = self.ask(to, format!("packet {to} {} {proto} {source} {destination} {data}", self.now - behind));
                if reply == "11" { self.accepted[to] += 1 }
                self.drain(to);
            }
            What::Signal { to, lines } => {
                for line in lines {
                    let restart = line.starts_with("restart");
                    self.ask(to, line);
                    if restart { self.drain(to) }
                }
                if self.timers[to].is_none() { self.timers[to] = Some(self.now) }
                self.drain(to);
            }
            What::PathDies => self.alive = false,
            What::Restart => self.restart(),
            What::Chaos => self.chaos(),
        }
    }

    fn credentials(&mut self, end: usize) -> String {
        self.generation += 1;
        format!("ufrag{}{}abcdefg pass{:016x}{}", self.generation, end, self.d.next(), end)
    }

    /// End 0 offers a restart, and end 1 restarts when it hears of it.
    fn restart(&mut self) {
        self.alive = true;
        self.nominated = [None, None];
        let creds = self.credentials(0);
        self.ask(0, format!("restart 0 {creds} 1"));
        let other = self.credentials(1);
        self.signal(1, vec![format!("restart 1 {other} 1")]);
        self.drain(0);
        for end in 0..2 {
            let reply = self.ask(end, format!("poll {end} 0"));
            let local = reply.split_once(" local").unwrap().1.split_once(" remote").unwrap().0;
            let lines: Vec<String> = local
                .split('[')
                .skip(1)
                .map(|c| format!("remote {} sdp {}", 1 - end, hex(c.trim_end().trim_end_matches(']').replace(" ufrag ", " was ").as_bytes())))
                .collect();
            self.signal(1 - end, lines);
        }
    }

    /// Something an application or a peer may do at any time.
    fn chaos(&mut self) {
        let i = self.d.below(2) as usize;
        let c = format!("{}.{}.0.{}:4000", 11 + i, self.d.below(3), self.d.below(3));
        match self.d.below(16) {
            0..=2 => self.add_local(i, &format!("host {c} - udp")),
            3 => { self.ask(i, format!("invalidate {i} host {c} - udp")); }
            4 => { let c = format!("{}.0.0.1:4000", 11 - i as u64 + 1); self.ask(i, format!("invalidate {i} host {c} - udp")); }
            5 => { self.ask(i, format!("recreate {i}")); }
            6 => { let n = self.d.below(6); self.ask(i, format!("pairs {i} {n}")); }
            7 => { let n = self.d.pick(&[100, 250, 1000]) * MS; self.ask(i, format!("rto {i} {n}")); }
            8 => { let n = self.d.pick(&[500, 3000, 8000]) * MS; self.ask(i, format!("max-rto {i} {n}")); }
            9 => { let n = 1 + self.d.below(12); self.ask(i, format!("retransmits {i} {n}")); }
            10 => { let n = self.d.below(2); self.ask(i, format!("controlling {i} {n}")); }
            11 => { let n = self.d.pick(&[140, 200, 1150]); self.ask(i, format!("mtu {i} {n} 1280")); }
            12 => { let n = self.d.below(2); self.ask(i, format!("lite {i} {n}")); }
            13 => { let n = self.d.pick(&[0, 5, 50, 70]) * MS; self.ask(i, format!("advance {i} {n}")); }
            14 => { let t = self.now - self.d.below(3 * SEC); self.ask(i, format!("timeout {i} {t}")); }
            _ => { let n = self.d.next(); self.ask(i, format!("tie {i} {n}")); }
        }
        self.drain(i);
    }

    fn connected(&self) -> bool {
        self.state.iter().all(|s| s == "Connected" || s == "Completed")
    }

    /// Each end sends to where the other end listens.
    fn agreed(&self) -> bool {
        match &self.nominated {
            [Some(a), Some(b)] => self.plan.nat.is_some() || (a.0 == b.1 && a.1 == b.0),
            _ => false,
        }
    }
}

fn plan(d: &mut Dice, lockstep: bool) -> Plan {
    let lite = match d.below(20) { 0..=10 => Lite::Nobody, 19 => Lite::Both, n => Lite::One(n as usize % 2) };
    let first = d.chance(50);
    let controlling = match lite {
        // A lite agent is controlled by the full one.
        Lite::One(end) => [end != 0, end != 1],
        _ => match d.below(10) { 0 => [true, true], 1 => [false, false], _ => [first, !first] },
    };
    let chaos = lockstep && d.chance(35);
    // A lite agent sends nothing first, so it cannot be reached behind a translator.
    let nat = if d.chance(25) && lite != Lite::One(0) && lite != Lite::Both { Some(d.chance(50)) } else { None };
    Plan {
        blood_end: d.below(2) as usize,
        lockstep,
        controlling,
        lite,
        loss: d.pick(&[0, 0, 5, 20, 40]),
        duplicates: d.pick(&[0, 10, 40]),
        latency: d.pick(&[0, 1, 15, 100]) * MS,
        jitter: d.pick(&[0, 3, 60, 400]) * MS,
        corrupt: if chaos { d.pick(&[0, 10, 30]) } else { d.pick(&[0, 0, 5]) },
        nat,
        chaos,
    }
}

fn scenario(blood: &mut Blood, totals: &mut Totals, seed: u64, lockstep: bool) {
    let mut d = Dice(seed);
    let plan = plan(&mut d, lockstep);
    let (nat, chaos, lite, blood_end, controlling) = (plan.nat, plan.chaos, plan.lite, plan.blood_end, plan.controlling);
    let hard = chaos || lite == Lite::Both;
    let mut w = World {
        d,
        plan,
        rust: Answers::new(),
        blood,
        totals,
        now: START,
        queue: BinaryHeap::new(),
        waiting: BTreeMap::new(),
        sequence: 0,
        timers: [Some(START), Some(START)],
        state: ["New".into(), "New".into()],
        nominated: [None, None],
        signal_time: [START; 2],
        alive: true,
        nat: BTreeMap::new(),
        history: vec![format!("scenario {seed}")],
        accepted: [0, 0],
        generation: 0,
    };
    w.rust.answer("reset");
    w.blood.answer("reset");
    for end in 0..2 {
        let line = format!("new {} {}", w.d.next(), w.credentials(end));
        w.rust.answer(&line);
        w.blood.answer(&line);
        w.history.push(line);
        w.ask(end, format!("controlling {end} {}", controlling[end] as u8));
        if lite == Lite::Both || lite == Lite::One(end) { w.ask(end, format!("lite {end} 1")); }
        // The first candidate always works, and the rest need not.
        let inside = if end == 0 && nat.is_some() { "10" } else if end == 0 { "11" } else { "12" };
        w.add_local(end, &format!("host {inside}.0.0.1:4000 - udp"));
        for i in 1..w.d.below(4) {
            let port = w.d.pick(&[4000, 9999]);
            let what = match w.d.below(6) {
                0 => format!("host [2001:db8::{end}:{i}]:{port} - udp"),
                1 => format!("host {inside}.0.1.{i}:{port} - tcp"),
                2 if end == 1 || nat.is_none() => format!("srflx 198.51.{end}.{i}:{port} {inside}.0.0.1:4000 udp"),
                3 => format!("relay 192.0.2.{}:{port} {inside}.0.0.1:4000 udp", 10 * end as u64 + i),
                4 => format!("relay [2001:db8:2::{end}:{i}]:{port} {inside}.0.0.1:4000 udp"),
                _ => format!("host {inside}.0.2.{i}:{port} - udp"),
            };
            w.add_local(end, &what);
        }
    }
    if chaos {
        for _ in 0..w.d.below(25) { let t = START + w.d.below(50 * SEC); w.at(t, What::Chaos) }
    }

    let kind = match lite { Lite::Nobody => "full", Lite::Both => "lite with lite", Lite::One(e) if e == blood_end => "Blood lite", _ => "Rust lite" };
    let role = match controlling { [a, b] if a == b => "conflict", c if c[blood_end] => "Blood controlling", _ => "Rust controlling" };
    let name = if chaos { "disturbed".to_string() } else { format!("{}, {kind}, {role}", if lockstep { "lockstep" } else { "independent" }) };
    w.totals.add(format!("{name}: scenarios"), 1);

    let up = w.run_until(START + 40 * SEC, |w| w.connected() && w.agreed());
    let settle = w.now + 3 * SEC;
    w.run_until(settle, |_| false);
    if up { w.totals.add(format!("{name}: 1 connected, same path"), 1) }
    let death = w.now + 1;
    w.at(death, What::PathDies);
    let down = w.run_until(death + 90 * SEC, |w| !w.alive && w.state.iter().all(|s| s == "Disconnected"));
    if down { w.totals.add(format!("{name}: 2 noticed the dead path"), 1) }
    let restart = w.now + 1;
    w.at(restart, What::Restart);
    let again = w.run_until(restart + 40 * SEC, |w| w.now > restart && w.connected() && w.agreed());
    if again { w.totals.add(format!("{name}: 3 connected after ICE restart"), 1) }
    if !hard && !(up && down && again) { w.totals.add(format!("INCOMPLETE {name} loss {} (seed {seed})", w.plan.loss), 1) }
    let accepted = w.accepted;
    w.totals.add("datagrams accepted by Blood", accepted[blood_end]);
    w.totals.add("datagrams accepted by Rust", accepted[1 - blood_end]);
}

pub fn run(command: &[String], seed: u64, count: u64) {
    let mut blood = Blood::start(command);
    let mut totals = Totals::default();
    for i in 0..count {
        scenario(&mut blood, &mut totals, seed.wrapping_add(i), i % 4 != 3);
    }
    totals.print();
}
