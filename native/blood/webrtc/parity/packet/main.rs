fn main() {
    let mut args = std::env::args().skip(1);
    let passes = match args.next().as_deref() {
        Some("bench") => args.next().and_then(|n| n.parse().ok()).expect("bench N"),
        _ => 0,
    };
    str0m::parity::run(passes);
}
