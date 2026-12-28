//! Generated input for the calls without state.
use crate::answer::{Answers, hex};

/// The generator of `webrtc.Rng`, for choices of the test itself.
pub struct Dice(pub u64);

impl Dice {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }
    pub fn bytes(&mut self, n: u64) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

const TEXTS: [&str; 9] = [
    "user", "abcd:efgh", "a:b:c", ":", "a:", ":b", "Grüße:日本", "example.org", "dcd98b7102dd2f0e8b11d0f600bfb0c093",
];

fn text(d: &mut Dice) -> String {
    match d.below(8) {
        0 => String::new(),
        1 => "é".repeat(d.below(70) as usize),
        2 => "x".repeat(120 + d.below(20) as usize),
        _ => d.pick(&TEXTS).into(),
    }
}

fn ip(d: &mut Dice) -> String {
    const ODD: [&str; 22] = [
        "0.0.0.0", "255.255.255.255", "255.255.255.254", "169.254.1.1", "169.253.255.255", "224.0.0.1", "239.255.255.255",
        "240.0.0.1", "127.0.0.1", "10.0.0.1", "::", "::1", "ff02::1", "fe80::1", "::ffff:1.2.3.4", "::1.2.3.4", "1::",
        "2001:db8:0:0:1:0:0:1", "1:0:0:2:0:0:0:3", "feff::1", "0:0:1::", "1:2:3:4:5:6:7:8",
    ];
    match d.below(4) {
        0 => d.pick(&ODD).parse::<std::net::IpAddr>().unwrap().to_string(),
        1 | 2 => std::net::Ipv4Addr::from(d.next() as u32).to_string(),
        _ => {
            let mask = d.next();
            let groups: [u16; 8] = std::array::from_fn(|i| if mask >> i & 1 == 1 { 0 } else { d.next() as u16 >> d.below(16) });
            std::net::Ipv6Addr::from(groups).to_string()
        }
    }
}

pub fn address(d: &mut Dice) -> String {
    let ip = ip(d);
    let port = d.next() as u16;
    if ip.contains(':') { format!("[{ip}]:{port}") } else { format!("{ip}:{port}") }
}

fn write_command(d: &mut Dice) -> String {
    let password = if d.chance(15) { "-".into() } else { let n = d.below(80); hex(&d.bytes(n)) };
    let password = if password.is_empty() { "61".into() } else { password };
    let cap = if d.chance(15) { d.below(200) } else { 2000 };
    let (method, class) = if d.chance(60) { (0, d.pick(&[0, 0, 2, 3])) } else { (d.below(7), d.below(4)) };
    let mut out = format!("write {method} {class} {} {password} {cap}", hex(&d.bytes(12)));
    let ice = method == 0 && class == 0 && d.chance(80);
    let mut add = |d: &mut Dice, always: bool, percent: u64, f: &dyn Fn(&mut Dice) -> String| {
        if always || d.chance(percent) {
            let v = f(d);
            out.push(' ');
            out.push_str(&v);
        }
    };
    add(d, ice, 30, &|d| format!("user={}", hex(text(d).as_bytes())));
    add(d, ice, 20, &|d| format!("prio={}", d.next() as u32));
    add(d, method == 0 && class == 2 && !d.0.is_multiple_of(5), 10, &|d| format!("mapped={}", address(d)));
    add(d, false, 25, &|_| "uc=1".into());
    add(d, false, 30, &|d| format!("cd={}", d.next()));
    add(d, false, 30, &|d| format!("cg={}", d.next()));
    add(d, class == 3, 5, &|d| format!("ec={}:{}", d.pick(&[300, 400, 401, 487, 699, 200, 700, 65535]), hex(text(d).as_bytes())));
    add(d, false, 10, &|d| format!("ch={}", if d.chance(50) { 0x4000 + d.below(0x4000) } else { d.next() & 0xFFFF }));
    add(d, false, 10, &|d| format!("life={}", d.next() as u32));
    add(d, false, 10, &|d| format!("peer={}", address(d)));
    add(d, false, 10, &|d| format!("relay={}", address(d)));
    add(d, false, 10, &|d| { let n = d.below(300); format!("data={}", hex(&d.bytes(n))) });
    add(d, false, 10, &|d| format!("realm={}", hex(text(d).as_bytes())));
    add(d, false, 10, &|d| format!("nonce={}", hex(text(d).as_bytes())));
    add(d, false, 5, &|d| format!("soft={}", hex(text(d).as_bytes())));
    out
}

/// A message put together attribute by attribute, most of them well formed.
fn loose_message(d: &mut Dice) -> Vec<u8> {
    const TYPES: [(u16, u64); 21] = [
        (0x01, 8), (0x06, 9), (0x08, 20), (0x09, 8), (0x0a, 4), (0x0c, 4), (0x0d, 4), (0x12, 8), (0x13, 7), (0x14, 5), (0x15, 6),
        (0x16, 20), (0x20, 8), (0x22, 3), (0x24, 4), (0x25, 0), (0x8023, 8), (0x8028, 4), (0x8029, 8), (0x802a, 8), (0xc057, 4),
    ];
    let mut body = vec![];
    for _ in 0..d.below(9) {
        let (mut typ, mut len) = d.pick(&TYPES);
        if d.chance(4) { typ = d.next() as u16 }
        if d.chance(12) { len = d.below(24) }
        if d.chance(1) { len = 500 + d.below(300) }
        let mut v = d.bytes(len);
        match typ {
            0x06 | 0x14 | 0x15 | 0x22 if d.chance(85) => v = text(d).into_bytes(),
            0x09 if d.chance(85) => { v = vec![0, 0, 3 + d.below(5) as u8, d.next() as u8]; v.extend(text(d).into_bytes()) }
            0x0c if d.chance(80) && len >= 4 => v[0] = 0x40 | v[0] & 0x3f,
            0x12 | 0x16 | 0x20 if d.chance(85) && len >= 2 => v[1] = if len > 8 { 2 } else { 1 },
            _ => {}
        }
        let claimed = if d.chance(3) { d.next() as u16 >> d.below(16) } else { v.len() as u16 };
        body.extend(typ.to_be_bytes());
        body.extend(claimed.to_be_bytes());
        body.extend(&v);
        let filler = d.next() as u8;
        body.resize(body.len().next_multiple_of(4), filler);
    }
    let typ = if d.chance(70) { d.pick(&[0x0001u16, 0x0101, 0x0111, 0x0011]) } else { d.next() as u16 };
    let mut m = typ.to_be_bytes().to_vec();
    m.extend((body.len() as u16).to_be_bytes());
    m.extend([0x21, 0x12, 0xa4, 0x42]);
    m.extend(d.bytes(12));
    m.extend(body);
    m
}

pub fn mutate(d: &mut Dice, m: &mut Vec<u8>) {
    if m.is_empty() { return }
    let at = d.below(m.len() as u64) as usize;
    match d.below(5) {
        0 => m[at] ^= 1 << d.below(8),
        1 => m[at] = d.next() as u8,
        2 => m.truncate(at),
        3 => {
            // A cut the length field agrees with.
            m.truncate((at & !3).max(20).min(m.len()));
            if m.len() >= 20 {
                let len = (m.len() - 20) as u16;
                m[2..4].copy_from_slice(&len.to_be_bytes());
            }
        }
        _ => { let n = 1 + d.below(8); m.extend(d.bytes(n)) }
    }
}

fn candidate_line(d: &mut Dice) -> String {
    const GAPS: [&str; 9] = ["  ", "\t", "\u{a0}", "\u{2003}", "\u{85}", "\n", "\u{3000}", "\u{1680}", "\u{200b}"];
    const NUMBERS: [&str; 14] =
        ["0", "1", "+7", "-1", "+", "-", "65535", "65536", "4294967295", "4294967296", "99999999999999999999999", "1x", "00012", "٣"];
    const WORDS: [&str; 16] = [
        "typ", "host", "x\"y\\z", "\u{0}\u{1}\u{7f}", "é\u{301}", "\u{200d}🙂", "\u{fffe}", "raddr", "rport", "tcptype", "ufrag", "'", "generation",
        "1.2.3.4", "TYP", "\u{e000}",
    ];
    const IPS: [&str; 16] = [
        "1.2.3", "01.2.3.4", "1.2.3.256", "1.2.3.4.5", "::ffff:1.2.3.4", "fe80::1%1", "1::2::3", ":::", "2001:DB8::A", "0000:0:0:0:0:0:0:00001",
        "[::1]", "::1.2.3", "1:2:3:4:5:6:1.2.3.4", "1:2:3:4:5:6:7::", "host.local", "::01.2.3.4",
    ];
    let mut w: Vec<String> = vec![
        format!("candidate:{:x}", d.next() >> d.below(60)),
        "1".into(),
        d.pick(&["udp", "UDP", "tcp", "Tcp", "ssltcp", "SslTCP", "tls", "TLS"]).into(),
        (d.next() as u32 >> d.below(32)).to_string(),
        ip(d),
        (d.next() as u16).to_string(),
        "typ".into(),
        d.pick(&["host", "srflx", "prflx", "relay"]).into(),
    ];
    let mut extra = |d: &mut Dice, k: &str, v: String| if d.chance(40) { w.push(k.into()); w.push(v) };
    let related = ip(d);
    extra(d, "raddr", related);
    let port = d.next() as u16;
    extra(d, "rport", port.to_string());
    extra(d, "tcptype", ["active", "passive", "so", "SO"][port as usize % 4].into());
    extra(d, "generation", "0".into());
    extra(d, "ufrag", TEXTS[port as usize % 9].into());
    for _ in 0..d.pick(&[0u64, 0, 1, 1, 2]) {
        let at = d.below(w.len() as u64) as usize;
        match d.below(8) {
            0 => { w.remove(at); }
            1 => w.truncate(at),
            2 => w[at] = d.pick(&NUMBERS).into(),
            3 => w[at] = d.pick(&WORDS).into(),
            4 => { let v = d.pick(&IPS); w.iter_mut().skip(at.max(4)).for_each(|t| *t = v.into()) }
            5 => { let v = d.pick(&IPS); if let Some(slot) = w.get_mut(4) { *slot = v.into() } }
            6 => w.insert(at, d.pick(&WORDS).into()),
            _ => { let v = w[at].clone(); w.insert(at, v) }
        }
        if w.is_empty() { break }
    }
    let mut out = if d.chance(3) { "a=".to_string() } else { String::new() };
    for (i, t) in w.iter().enumerate() {
        if i > 0 { out.push_str(if d.chance(4) { d.pick(&GAPS) } else { " " }) }
        out.push_str(t);
    }
    if d.chance(5) { out.push_str(d.pick(&GAPS)) }
    out
}

/// Every character, in the one message that quotes its input.
fn quoted_lines(out: &mut Vec<String>) {
    let all: Vec<char> = (0..=0x10FFFF).filter_map(char::from_u32).filter(|c| !c.is_whitespace()).collect();
    for part in all.chunks(64) {
        let word: String = part.iter().collect();
        out.push(format!("candidate sdp {}", hex(format!("candidate:1 1 udp 1 1.1.1.1 1 {word}").as_bytes())));
    }
}

pub fn generate(seed: u64, count: u64) -> Vec<String> {
    let d = &mut Dice(seed);
    let mut rust = Answers::new();
    let mut out = vec![];
    quoted_lines(&mut out);
    for _ in 0..count {
        let write = write_command(d);
        let answer = rust.answer(&write);
        let w: Vec<&str> = write.split(' ').collect();
        let password = w[4].trim_start_matches('-').to_string();
        let password = if d.chance(10) || password.is_empty() { "00".into() } else { password };
        out.push(write);
        if let Some(message) = answer.strip_prefix("ok ") {
            out.push(format!("stun {password} {message}"));
            for _ in 0..3 {
                let mut m = crate::answer::unhex(message);
                for _ in 0..1 + d.below(2) { mutate(d, &mut m) }
                out.push(format!("stun {password} {}", hex(&m)));
            }
        }
        for _ in 0..3 { out.push(format!("stun {password} {}", hex(&loose_message(d)))) }
        let n = d.below(40);
        out.push(format!("stun 00 {}", hex(&d.bytes(n))));
        for _ in 0..4 { out.push(format!("candidate sdp {}", hex(candidate_line(d).as_bytes()))) }
        for _ in 0..2 {
            let what = format!("{} {} {} {}", d.pick(&["host", "srflx", "relay"]), address(d), address(d), d.pick(&["udp", "tcp", "ssltcp", "tls"]));
            out.push(format!("candidate {what}"));
            out.push(format!("preference {} {what}", d.below(200)));
        }
        if d.chance(20) {
            out.push(format!("timing {} {} {}", d.below(20_000_000_000), d.below(90_000_000_000), d.below(40)));
        }
    }
    out
}
