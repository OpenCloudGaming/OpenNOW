//! The Rust half of the catalog parity check. compare.py copies opennow-core, adds this file as
//! `gfn::blood_parity`, and runs it over lines of `operation<TAB>JSON`.
use super::catalog_actions::{LaunchDecision, launch_decision};
use super::dlss_support::{DlssIndex, annotate, loose_title, normalize_title, parse_list};
use super::store_launch::{requested_store, resolved_store_target, store_launch_decision, store_launch_intent};
use super::*;

fn games_by_id(value: &Value) -> HashMap<String, Value> {
    value.as_object().into_iter().flatten().map(|(key, game)| (key.clone(), game.clone())).collect()
}

fn outcome<T>(result: Result<T, ServiceError>, show: impl FnOnce(T) -> String) -> String {
    match result {
        Ok(value) => show(value),
        Err(error) => format!("error {}: {}", error.code, json!(error.message)),
    }
}

fn decision(value: LaunchDecision) -> String {
    serde_json::to_value(value).unwrap().to_string()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn run(operation: &str, input: &Value) -> String {
    match operation {
        "public" => json!(public_game_to_info(input)).to_string(),
        "game" => json!(app_to_game(input)).to_string(),
        "games" => outcome(catalog::complete_games(&input["items"]), |games| json!(games).to_string()),
        "feature" => gfn_feature_enabled(&input["features"], text(input, "key")).to_string(),
        "images" => json!([
            image_values(&input["value"], 900),
            string_array(&input["value"]),
            graphql_error_message(input),
            game_identity(input),
            marquee_hero_image(input)
        ])
        .to_string(),
        "url" => json!(sized_artwork_url(input.as_str().unwrap(), 1920)).to_string(),
        "marquee" => json!(parse_store_marquee(&input["payload"], &games_by_id(&input["browse"]))).to_string(),
        "panels" => json!(parse_store_panels(&input["payload"], &games_by_id(&input["browse"]))).to_string(),
        "definitions" => json!(parse_store_definitions(input)).to_string(),
        "projection" => catalog::store_panel_projection(
            json!({"items":parse_store_panels(&input["payload"], &HashMap::new())}),
            text(input, "section"),
        )
        .to_string(),
        "id" => outcome(catalog::bounded_id(input, "id", text(input, "mode") == "required"), |id| json!(id).to_string()),
        "launch" => outcome(
            launch_decision(&input["game"], text(input, "appId"), text(input, "variantId"), &input["access"], || {
                if input["membership"] == "unavailable" {
                    return Err(ServiceError::invalid("membership"));
                }
                Ok(input["membership"].clone())
            }),
            decision,
        ),
        "store" => {
            let games = input["games"].as_array().cloned().unwrap_or_default();
            let (app_id, variant_id) = (text(input, "appId"), text(input, "variantId"));
            let found = resolved_store_target(&games, "STEAM", (input["exact"] == true).then_some((app_id, variant_id)));
            let intent = outcome(store_launch_intent(input), |wanted| wanted.to_string());
            let store = outcome(requested_store(input), str::to_owned);
            let chosen = found.map(|(game, variant)| json!([game["id"], variant["id"]]));
            let decided = decision(store_launch_decision(
                &input["game"], app_id, variant_id, "STEAM", &input["membership"], &input["access"], input["exact"] == true,
            ));
            format!("{intent} {store} {} {decided}", json!(chosen))
        }
        "title" => {
            let title = normalize_title(input.as_str().unwrap());
            format!("{title}|{}", loose_title(&title))
        }
        "dlss" => outcome(parse_list(text(input, "list").as_bytes()), |rows| {
            let index = DlssIndex::from_rows(&rows);
            let mut response = input["response"].clone();
            annotate(&mut response, Some(&index));
            let annotated = response.to_string();
            annotate(&mut response, None);
            format!("{} {annotated} {response}", json!(rows))
        }),
        "payload" => {
            let body: Vec<u8> = match &input["body"] {
                Value::String(body) => body.clone().into_bytes(),
                body => body.to_string().into_bytes(),
            };
            let response = http::Response::builder().status(input["status"].as_u64().unwrap() as u16).body(body).unwrap();
            let budget = input["budget"].as_u64().unwrap() as usize;
            outcome(
                catalog::catalog_payload_with_budget(response.into(), input["token"].as_str(), budget),
                |payload| payload.to_string(),
            )
        }
        _ => panic!("unknown operation {operation}"),
    }
}

#[test]
fn blood_parity() {
    use std::io::Write;
    let input = std::fs::read_to_string(std::env::var("PARITY_IN").unwrap()).unwrap();
    let mut output = std::io::BufWriter::new(std::fs::File::create(std::env::var("PARITY_OUT").unwrap()).unwrap());
    for line in input.lines() {
        let (operation, document) = line.split_once('\t').unwrap();
        writeln!(output, "{}", run(operation, &serde_json::from_str(document).unwrap())).unwrap();
    }
    for point in (0..=0x10ffff).filter_map(char::from_u32) {
        writeln!(output, "{:x} {}", point as u32, normalize_title(&format!("a{point}b"))).unwrap();
    }
}
