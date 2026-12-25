pub fn parity(operation: &str, input: &[u8]) -> String {
    let value = || serde_json::from_slice::<Value>(input).unwrap();
    match operation {
        "date" => match chrono::DateTime::parse_from_rfc3339(std::str::from_utf8(input).unwrap()) {
            Ok(date) => format!("{} {}", date.timestamp(), date.timestamp_subsec_nanos()),
            Err(_) => "none".into(),
        },
        "connection" => {
            let input = value();
            connection_from_store(&input[0], input.get(1).filter(|_| input[3] == true), input[2].as_i64().unwrap()).to_string()
        }
        "sync-phase" => {
            let input = value();
            observed_sync_phase(&input[0], input.get(1).filter(|_| input[2] == true)).into()
        }
        "provider" => {
            let input = value();
            required_provider(&input)
                .and_then(|provider| {
                    ensure_provider_feature(&provider_definitions(), &provider, input["feature"].as_str().unwrap_or(""))?;
                    Ok(provider)
                })
                .unwrap_or_else(|error| format!("{}: {}", error.code, error.message))
        }
        "providers" => {
            let definitions = value();
            let auth = serde_json::from_value::<AuthSession>(json!({
                "provider":{"idpId":"","code":"","displayName":"","streamingServiceUrl":"","priority":0},
                "tokens":{"accessToken":"a","expiresAt":0,"authClientId":""},
                "user":{"userId":"u","displayName":"","membershipTier":""}
            }));
            let auth = auth.unwrap();
            json!(AccountContext {
                client: &Client::new(),
                auth: &auth,
                generation: 1,
                graphql: "",
                als: "",
                definitions: &definitions,
                requests: &crate::store_requests::StoreRequests::default(),
                check: &|| Ok(()),
            }.providers()).to_string()
        }
        "callback" => {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let address = listener.local_addr().unwrap();
            let cancelled = AtomicBool::new(false);
            thread::scope(|scope| {
                let waiting = scope.spawn(|| wait_for_callback(listener, "GOG", &cancelled));
                let mut client = std::net::TcpStream::connect(address).unwrap();
                client.write_all(input).unwrap();
                client.shutdown(std::net::Shutdown::Write).unwrap();
                let mut response = Vec::new();
                let _ = client.read_to_end(&mut response);
                let response = String::from_utf8(response).unwrap();
                if response.contains(" 204 ") {
                    cancelled.store(true, Ordering::Release);
                    let _ = waiting.join();
                    return response;
                }
                format!("{response}{:?}", waiting.join().unwrap().map(|value| value.to_string()))
            })
        }
        _ => panic!("unknown operation {operation}"),
    }
}
