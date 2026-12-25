//! Answers the same requests as the Blood parity program, using the Rust sources Blood replaces.
//! Each line on stdin is `<operation> <hex of the UTF-8 input>`; each answer is a line of hex.
#![allow(dead_code)]

mod diagnostics {
    include!(concat!(env!("OUT_DIR"), "/diagnostics.rs"));

    pub fn parity(operation: &str, input: &str) -> Option<String> {
        Some(match operation {
            "redact-trace" => redact_trace(input, usize::MAX),
            "redact-480" => redact_trace(input, 480),
            "redact-20" => redact_trace(input, 20),
            "failure-reason" => runtime_failure_reason(input),
            "clean-48" => clean(input, 48),
            "timestamp" => format!("{:?}", trace_timestamp(input)),
            _ => return None,
        })
    }
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
        .collect()
}

fn main() {
    let input = std::io::read_to_string(std::io::stdin()).unwrap();
    let mut output = String::new();
    for line in input.lines() {
        let (operation, hex) = line.split_once(' ').unwrap();
        let text = String::from_utf8(unhex(hex)).unwrap();
        let answer = diagnostics::parity(operation, &text).expect("unknown operation");
        for byte in answer.bytes() {
            output.push_str(&format!("{byte:02x}"));
        }
        output.push('\n');
    }
    print!("{output}");
}
