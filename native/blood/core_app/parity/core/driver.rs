// Appended to a copy of opennow-core's main.rs by build_rust.sh, so it reaches private items.
fn parity_hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap()).collect()
}

fn parity_json(line: &str) -> String {
    match serde_json::from_slice::<Value>(&parity_hex(line)) {
        Ok(value) => format!("ok {} {}", value, json!(serde_json::to_string_pretty(&value).unwrap())),
        Err(error) => format!("err {error}"),
    }
}

fn parity_result(result: Result<Value, String>) -> String {
    match result {
        Ok(value) => format!("ok {value}"),
        Err(error) => format!("err {error}"),
    }
}

fn parity_settings(store: &mut Option<SettingsStore>, line: &str) -> String {
    let request: Value = serde_json::from_str(line).unwrap();
    let directory = PathBuf::from(request["dir"].as_str().unwrap_or_default());
    match request["op"].as_str().unwrap() {
        "load" => match SettingsStore::load(Some(directory)) {
            Ok(loaded) => {
                let all = loaded.all();
                *store = Some(loaded);
                format!("ok {all}")
            }
            Err(error) => {
                *store = None;
                format!("err {error}")
            }
        },
        "gpu" => match SettingsStore::windows_gpu_device_id_read_only(Some(directory)) {
            Ok(id) => format!("ok {}", json!(id)),
            Err(error) => format!("err {error}"),
        },
        op => {
            let Some(store) = store.as_mut() else { return "no store".into() };
            parity_result(match op {
                "all" => Ok(store.all()),
                "set" => store.set(request["key"].as_str().unwrap(), request["value"].clone()),
                "reset" => store.reset(),
                "shortcuts" => store.set_shortcuts(&request["bindings"]).map(Value::Object),
                "region" => store.set_provider_region(request["provider"].as_str().unwrap(), request["value"].clone()),
                _ => panic!("unknown op"),
            })
        }
    }
}

fn parity_vault(line: &str) -> String {
    let request: Value = serde_json::from_str(line).unwrap();
    if !request["service"].is_null() {
        return parity_keyring(line);
    }
    let directory = PathBuf::from(request["dir"].as_str().unwrap());
    let vault = credential_vault::CredentialVault::new(directory.clone());
    let user = request["user"].as_str().unwrap_or_default();
    let session = || serde_json::from_value::<gfn::AuthSession>(request["session"].clone()).unwrap();
    let encode = |session: Option<gfn::AuthSession>| serde_json::to_value(session).unwrap();
    let answer = parity_result(match request["op"].as_str().unwrap() {
        "save" => vault.save(&session()).map(|()| Value::Null),
        "load" => vault.load(user).map(encode),
        "active" => vault.load_active().map(encode),
        "set_active" => vault.set_active(user).map(|()| Value::Null),
        "sign_in" => vault.mark_needs_sign_in(user).map(|()| Value::Null),
        "remove" => vault.remove(user).map(|()| Value::Null),
        "remove_all" => vault.remove_all().map(|()| Value::Null),
        "migrate" => vault.migrate_legacy_electron_sessions().map(|count| json!(count)),
        "list" => vault.list().map(Value::Array),
        "state" => Ok(json!([vault.durable(&session()), vault.persistence_state(&session()), vault.failed_save_state(&session())])),
        "device" => device_identity::load(&directory, || request["legacy"].as_str().unwrap().to_owned()).map(|id| json!(id)),
        _ => panic!("unknown op"),
    });
    format!("{answer} {}", json!(vault.warnings()))
}

/// The credential store as push registrations use it.
fn parity_keyring(line: &str) -> String {
    let request: Value = serde_json::from_str(line).unwrap();
    let text = |key: &str| request[key].as_str().unwrap_or_default().to_owned();
    let Ok(entry) = keyring::Entry::new(&text("service"), &text("account")) else { return "err failed".into() };
    let answer = match request["op"].as_str().unwrap() {
        "get" => entry.get_password().map(|secret| json!(secret)),
        "set" => entry.set_password(&text("secret")).map(|()| Value::Null),
        "set_bytes" => entry.set_secret(&parity_hex(&text("secret"))).map(|()| Value::Null),
        "delete" => entry.delete_credential().map(|()| Value::Null),
        _ => panic!("unknown op"),
    };
    match answer {
        Err(keyring::Error::NoEntry) => "ok null".into(),
        answer => parity_result(answer.map_err(|_| "failed".into())),
    }
}

fn main() {
    let mode = env::args().nth(1).unwrap_or_default();
    let mut store = None;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        println!("{}", match mode.as_str() {
            "json" => parity_json(&line),
            "settings" => parity_settings(&mut store, &line),
            "vault" => parity_vault(&line),
            "keyring" => parity_keyring(&line),
            _ => panic!("usage: core-parity json|settings|vault|keyring"),
        });
    }
}
