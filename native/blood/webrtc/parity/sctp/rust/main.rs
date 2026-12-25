#[cfg(feature = "fixed")]
fn main() {
    if std::env::args().nth(1).as_deref() == Some("packets") {
        let input = std::fs::read_to_string(std::env::args().nth(2).unwrap()).unwrap();
        let mut out = String::new();
        for line in input.lines() {
            let raw: Vec<u8> = (0..line.len() / 2).map(|i| u8::from_str_radix(&line[2 * i..2 * i + 2], 16).unwrap()).collect();
            out += &sctp_proto::parity::packet(&raw);
            out.push('\n');
        }
        print!("{out}");
        return;
    }
    str0m::parity::run(sctp_proto::parity::set_secrets);
}

#[cfg(not(feature = "fixed"))]
fn main() {
    str0m::parity::run(|_, _, _, _| {});
}
