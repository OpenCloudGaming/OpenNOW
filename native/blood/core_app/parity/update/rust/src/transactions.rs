//! Plan, outcome and acknowledgement files, whole and damaged.
use crate::generate::{Random, damage, put, scramble};

const NUMBERS: [&str; 7] = ["1", "0", "4242", "4294967295", "4294967296", "18446744073709551615", "-1"];
const TEXTS: [&str; 9] = [
    "\"1.2.3\"", "\"\"", "\"/opt/OpenNOW\"", "\"\\u00e9\"", "\"\u{1f3ae}\"", "\"a\\\"b\\\\c\\n\"", "\"\\u0001\\u007f\"",
    "\"C:\\\\OpenNOW\"", "\"\\ud83c\\udfae\"",
];
const KINDS: [&str; 9] = [
    "\"appImage\"", "\"windowsPortable\"", "\"macBundle\"", "\"windowsMsi\"", "\"debianPackage\"", "\"AppImage\"", "{\"appImage\":null}",
    "{\"appImage\":1}", "0",
];
const STATUSES: [&str; 14] = [
    "\"prepared\"", "\"waitingForExit\"", "\"backingUp\"", "\"installing\"", "\"awaitingStartup\"", "\"completed\"", "\"rolledBack\"",
    "\"failed\"", "\"managedPending\"", "\"rebootRequired\"", "{\"completed\":null}", "\"Completed\"", "{}", "null",
];

fn number(random: &mut Random) -> String {
    let index = if random.below(12) == 0 { random.below(7) } else { random.below(3) };
    NUMBERS[index].to_owned()
}

fn text(random: &mut Random) -> String {
    random.pick(&TEXTS).to_owned()
}

/// A struct that is usually right, so that the damage elsewhere is reached.
fn object(random: &mut Random, fields: Vec<(&str, String)>) -> String {
    let fields: Vec<(String, String)> = fields.into_iter().map(|(name, value)| (name.to_owned(), value)).collect();
    if random.below(3) == 0 {
        return scramble(random, fields);
    }
    let parts: Vec<String> = fields.iter().map(|(name, value)| format!("\"{name}\":{value}")).collect();
    format!("{{{}}}", parts.join(","))
}

fn process(random: &mut Random) -> String {
    let fields = vec![
        ("pid", number(random)),
        ("started", number(random)),
        ("executable", text(random)),
        ("group", number(random)),
        ("boot_id", text(random)),
    ];
    object(random, fields)
}

fn optional(random: &mut Random, make: fn(&mut Random) -> String) -> String {
    if random.below(2) == 0 { "null".to_owned() } else { make(random) }
}

fn identity(random: &mut Random) -> String {
    let fields = ["package", "version", "architecture", "installed_product"].map(|name| (name, text(random)));
    object(random, fields.to_vec())
}

fn plan(random: &mut Random) -> String {
    let count = random.below(4);
    let processes: Vec<String> = (0..count).map(|_| process(random)).collect();
    let kind = KINDS[if random.below(6) == 0 { random.below(9) } else { random.below(5) }];
    let fields = vec![
        ("schemaVersion", number(random)),
        ("version", text(random)),
        ("kind", kind.to_owned()),
        ("package", text(random)),
        ("target", text(random)),
        ("applicationExecutable", text(random)),
        ("dataDir", text(random)),
        ("processes", format!("[{}]", processes.join(","))),
        ("nonce", text(random)),
        ("managedIdentity", optional(random, identity)),
    ];
    object(random, fields)
}

fn outcome(random: &mut Random) -> String {
    let status = STATUSES[if random.below(6) == 0 { random.below(14) } else { random.below(10) }];
    let schema = if random.below(5) == 0 { number(random) } else { "1".to_owned() };
    let fields = vec![
        ("schemaVersion", schema),
        ("version", text(random)),
        ("status", status.to_owned()),
        ("message", text(random)),
        ("installedVersion", optional(random, text)),
        ("restartedProcess", optional(random, process)),
    ];
    object(random, fields)
}

fn acknowledgement(random: &mut Random) -> String {
    let fields = vec![("nonce", text(random)), ("version", text(random)), ("application", process(random))];
    object(random, fields)
}

pub fn transactions() -> Vec<u8> {
    let mut random = Random::new(20261226);
    let mut out = Vec::new();
    for index in 0..60_000 {
        let (kind, whole) = match index % 3 {
            0 => ("plan", plan(&mut random)),
            1 => ("outcome", outcome(&mut random)),
            _ => ("ack", acknowledgement(&mut random)),
        };
        let mut bytes = if random.below(3) == 0 { damage(&mut random, whole) } else { whole.into_bytes() };
        if random.below(500) == 0 {
            bytes.resize(64 * 1024 + random.below(3) - 1, b' ');
        }
        put(&mut out, kind.as_bytes());
        put(&mut out, &bytes);
    }
    out
}
