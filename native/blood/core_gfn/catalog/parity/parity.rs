//! The Rust half of the catalog parity check. compare.py copies opennow-core, adds this file as
//! `gfn::blood_parity`, and runs it over lines of `operation<TAB>JSON`.
use super::catalog_actions::{LaunchDecision, launch_decision};
use super::dlss_support::{DlssIndex, annotate, loose_title, normalize_title, parse_list};
use super::store_launch::{requested_store, resolved_store_target, store_launch_decision, store_launch_intent};
use super::*;

static STOREFRONT: Mutex<String> = Mutex::new(String::new());

/// Where compare.py makes the storefront documents come from: the fake server of the running case.
pub(super) fn storefront() -> String {
    STOREFRONT.lock().unwrap().clone()
}

/// `line` without the random `huId` of a storefront request.
fn without_attempt(line: String) -> String {
    match line.split_once("&huId=") {
        Some((before, after)) => format!("{before}&huId=ID{}", &after[32..]),
        None => line,
    }
}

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
        "panels_url" => {
            // fetch_panels_document builds this inline and only ever for the live endpoint.
            let extensions = json!({"persistedQuery":{"sha256Hash":text(input, "sha")}}).to_string();
            let mut url = url::Url::parse(GRAPHQL_URL).unwrap();
            url.query_pairs_mut()
                .append_pair("extensions", &extensions)
                .append_pair("huId", text(input, "id"))
                .append_pair("variables", &input["variables"].to_string())
                .append_pair("requestType", text(input, "type"));
            let first = url.to_string();
            url.query_pairs_mut().append_pair("query", text(input, "query"));
            format!("{first} {url}")
        }
        "service" => service(input).to_string(),
        "request" => request_body(input),
        _ => panic!("unknown operation {operation}"),
    }
}

/// Runs service calls against a fake server and returns what was sent and what came back, without
/// the ports, times and hashes that change from run to run. The answer to a request is the first
/// unused route `[text in the request, status, body]`, then the last used one, then `{}`.
fn service(input: &Value) -> Value {
    use std::io::{Read as _, Write as _};
    use std::sync::atomic::{AtomicBool, Ordering};
    let routes = input["routes"].as_array().cloned().unwrap_or_default();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let worker = std::thread::spawn(move || {
        let mut used = vec![false; routes.len()];
        let mut sent = Vec::new();
        while !stop.load(Ordering::Acquire) {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0; 65536];
            let (head, body) = loop {
                let count = stream.read(&mut chunk).unwrap();
                assert!(count > 0, "request ended early");
                bytes.extend_from_slice(&chunk[..count]);
                let request = String::from_utf8_lossy(&bytes);
                let Some((head, body)) = request.split_once("\r\n\r\n") else { continue };
                let length = head
                    .split("\r\n")
                    .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|value| value.trim().parse::<usize>().unwrap()))
                    .unwrap_or(0);
                if body.len() >= length {
                    break (head.to_owned(), body.to_owned());
                }
            };
            let request = format!("{head}\r\n\r\n{body}");
            let matching = (0..routes.len()).filter(|at| request.contains(routes[*at][0].as_str().unwrap())).collect::<Vec<_>>();
            let chosen = matching.iter().copied().find(|at| !used[*at]).or(matching.last().copied());
            let (status, answer) = chosen.map_or((200, "{}".to_owned()), |at| {
                used[at] = true;
                (routes[at][1].as_u64().unwrap(), routes[at][2].to_string())
            });
            write!(stream, "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len()).unwrap();
            let mut headers = head.split("\r\n").map(str::to_owned).collect::<Vec<_>>();
            let line = without_attempt(headers.remove(0));
            headers.retain(|header| !header.to_ascii_lowercase().starts_with("host:"));
            headers.iter_mut().for_each(|header| {
                let (name, value) = header.split_once(':').unwrap();
                *header = format!("{}:{}", name.to_ascii_lowercase(), value.trim());
            });
            headers.sort();
            sent.push(json!([line, headers, body]));
        }
        sent
    });
    let (mut service, path) = tests::test_service(&url);
    service.endpoints.graphql = format!("{url}/graphql");
    *STOREFRONT.lock().unwrap() = service.endpoints.graphql.clone();
    service.endpoints.public_graphql = format!("{url}/public");
    service.endpoints.account_linking = format!("{url}/linking");
    service.endpoints.subscription = format!("{url}/subscription");
    service.endpoints.server_info = Some(format!("{url}/vpc"));
    let session = tests::auth_fixture("fixture-account");
    let scope = scoped_result(json!({}), &session, 0)["scope"].clone();
    {
        let mut state = service.state.lock().unwrap();
        state.session = Some(session);
        state.restore_attempted = true;
    }
    let settings = json!({});
    let mut results = Vec::new();
    for call in input["calls"].as_array().unwrap() {
        let mut params = call["params"].clone();
        if params.is_object() && params.get("scope").is_none() {
            params["scope"] = scope.clone();
        }
        let params = &params;
        let result = match text(call, "call") {
            "languages" => service.catalog_languages(params, &settings),
            "definitions" => service.catalog_definitions(params, &settings),
            "game" => service.catalog_game(params, &settings),
            "library" => service.library_catalog(params, &settings),
            "local" => service.store_local_catalog(params, &settings),
            "store" => service.store_catalog(params, &settings),
            "presentation" => service.store_presentation(params, &settings),
            "favorites" => service.catalog_favorites(&settings),
            "inspect" => service.catalog_launch_inspect(params, &settings),
            "store_launch" => service.store_launch_inspect(params, None, &settings),
            method => service.catalog_mutate(method, params, &settings),
        };
        results.push(match result {
            Ok(mut value) => {
                steady(&mut value);
                value
            }
            Err(error) => json!([error.code, error.message]),
        });
    }
    done.store(true, Ordering::Release);
    let sent = worker.join().unwrap();
    let _ = std::fs::remove_dir_all(path);
    serde_json::from_str(&json!({"sent":sent,"results":results}).to_string().replace(&url, "URL")).unwrap()
}

/// The first catalog body one service call sends that holds `input["marker"]`.
fn request_body(input: &Value) -> String {
    let all = service(&json!({"routes":input["routes"],"calls":[input]}));
    let marker = text(input, "marker");
    all["sent"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|request| request[2].as_str())
        .find(|body| body.contains(marker))
        .unwrap_or_else(|| panic!("{marker} was not sent: {all}"))
        .to_owned()
}

fn steady(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(steady),
        Value::Object(members) => {
            for (key, member) in members {
                match key.as_str() {
                    "fetchedAt" | "expiresAt" if member.is_u64() => *member = json!("TIME"),
                    "catalogContext" => *member = json!("HASH"),
                    _ => steady(member),
                }
            }
        }
        _ => {}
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
