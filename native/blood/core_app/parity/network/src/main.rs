//! Answers the same requests as the Blood parity program, using the Rust sources Blood replaces.
//! Each line on stdin is `<operation> <hex input>`; each answer is a line of hex.
#![recursion_limit = "512"]
#![allow(dead_code, unused_imports)]

include!(concat!(env!("OUT_DIR"), "/core/root.rs"));

use serde_json::{Value, json};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
        .collect()
}

fn answer(operation: &str, input: &[u8]) -> String {
    let text = || String::from_utf8(input.to_vec()).unwrap();
    let value = || serde_json::from_slice::<Value>(input).unwrap();
    match operation {
        "proxy" | "known-gap" => show_proxy(proxy::normalize_proxy_url(&text()).map(Some)),
        "proxy-settings" => show_proxy(proxy::config_from_settings(&value())),
        "language" => language::valid_game_language(&text()).to_string(),
        "setting" => {
            let value = value();
            format!("{:?}", language::validate_setting(value[0].as_str().unwrap(), &value[1]).err().unwrap_or_default())
        }
        "keyboards" => language::keyboard_choices().to_string(),
        "preferences" => {
            let value = value();
            let Ok(mut url) = url::Url::parse(value[0].as_str().unwrap()) else { return "malformed".into() };
            language::append_session_preferences(&mut url, &value[1]);
            url.to_string()
        }
        "query-pairs" => match url::Url::parse(&text()) {
            Ok(url) => json!(url.query_pairs().collect::<Vec<_>>()).to_string(),
            Err(_) => "malformed".into(),
        },
        "nettest-url" => match url::Url::parse(&text()) {
            Ok(url) => network_test::nettest_url(&url).map_or_else(show_error, |url| url.to_string()),
            Err(_) => "malformed".into(),
        },
        "decode" => show_message(network_test::NetworkTestMessage::decode(input)),
        "decode-reply" => show_message(network_test::NetworkTestMessage::decode_reply(input)),
        "seal" => {
            let value = value();
            let number = |index: usize| value[index].as_u64().unwrap() as u32;
            let mut message = network_test::NetworkTestMessage::mtu_probe(
                number(2), &unhex(value[1].as_str().unwrap()), number(3));
            message.seal(&unhex(value[0].as_str().unwrap()))
                .map_or_else(show_error, |()| hex(&message.encode()))
        }
        "allocation" => show_allocation(network_test::parse_allocation(&value())),
        "locations" => persistent_storage::parity(&value()),
        _ => account_connections::parity(operation, input),
    }
}

fn show_error(error: gfn::ServiceError) -> String {
    format!("{}: {}", error.code, error.message)
}

fn show_proxy(config: Result<Option<proxy::ProxyConfig>, String>) -> String {
    match config {
        Ok(Some(config)) => format!("{} {} {}", config.normalized_url, config.cache_scope, config.has_credentials),
        Ok(None) => "none".into(),
        Err(message) => message,
    }
}

fn show_message(message: Result<network_test::NetworkTestMessage, gfn::ServiceError>) -> String {
    message.map_or_else(show_error, |message| {
        format!("{} {} {:?} {}", hex(&message.encode()), message.message_type(),
            message.payload_size(), hex(message.session_id()))
    })
}

fn show_allocation(session: Result<network_test::NetworkTestSession, gfn::ServiceError>) -> String {
    session.map_or_else(show_error, |session| {
        let limits = session.thresholds;
        let bits = [limits.bandwidth_recommended_mbps, limits.bandwidth_limit_mbps, limits.latency_recommended_ms,
            limits.latency_limit_ms, limits.packet_loss_recommended_pct, limits.packet_loss_limit_pct]
            .map(|number| format!("{:016x}", number.to_bits())).join(" ");
        json!([session.session_id, session.server_id, session.address.to_string(), session.port, session.secure,
            session.hmac_key.map(|key| hex(&key)), bits]).to_string()
    })
}

fn main() {
    let input = std::io::read_to_string(std::io::stdin()).unwrap();
    let mut output = String::new();
    for line in input.lines() {
        let (operation, body) = line.split_once(' ').unwrap();
        output.push_str(&hex(answer(operation, &unhex(body)).as_bytes()));
        output.push('\n');
    }
    print!("{output}");
}
