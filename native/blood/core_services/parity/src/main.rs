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
            "endpoint-evidence" => stream_endpoint_evidence(&parse(input)).to_string(),
            "profile-evidence" => stream_profile_evidence(&parse(input)).to_string(),
            "runtime-evidence" => native_runtime_evidence(&parse(input)).to_string(),
            "drop-evidence" => embedded_drop_evidence(&parse(input)).to_string(),
            "log-files" => log_files(&parse(input)),
            _ => return None,
        })
    }

    fn parse(input: &str) -> Value {
        serde_json::from_str(input).unwrap()
    }

    /// Runs the steps against a service in the working directory and describes what each left behind.
    fn log_files(input: &Value) -> String {
        let root = PathBuf::from(input["root"].as_str().unwrap());
        let directory = root.join("diagnostics");
        fs::create_dir_all(&directory).unwrap();
        let mut service = DiagnosticsService::new(&root).unwrap();
        let mut output = String::new();
        for step in input["steps"].as_array().unwrap() {
            let name = step["name"].as_str().unwrap_or_default();
            let path = directory.join(name);
            match step["do"].as_str().unwrap() {
                "write" => fs::write(path, super::unhex(step["hex"].as_str().unwrap())).unwrap(),
                "append" => OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .unwrap()
                    .write_all(&super::unhex(step["hex"].as_str().unwrap()))
                    .unwrap(),
                "size" => OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(false)
                    .open(path)
                    .unwrap()
                    .set_len(step["size"].as_u64().unwrap())
                    .unwrap(),
                "rename" => drop(fs::rename(path, directory.join(step["to"].as_str().unwrap()))),
                "restart" => service = DiagnosticsService::new(&root).unwrap(),
                "record" => {
                    service.record(name, step["event"].as_str().unwrap(), step["detail"].as_str().unwrap());
                    let log = String::from_utf8_lossy(&fs::read(&service.current_path).unwrap()).into_owned();
                    let line = log.trim_end_matches('\n').rsplit('\n').next().unwrap();
                    output.push_str(line.split_once(' ').unwrap().1);
                }
                "refresh" => {
                    let path = service.refresh_master_log().unwrap();
                    output.push_str(&String::from_utf8(fs::read(path).unwrap()).unwrap());
                }
                "snapshot" => output.push_str(&service.snapshot().to_string()),
                "export" => {
                    let mut exported = service.export_with_runtime(Some(&step["runtime"])).unwrap();
                    let path = exported["path"].take();
                    output.push_str(&fs::read_to_string(path.as_str().unwrap()).unwrap());
                    output.push_str(&exported.to_string());
                }
                "acceptance" => match service.export_acceptance(&step["runtime"]) {
                    Ok(mut exported) => {
                        let path = exported["path"].take();
                        output.push_str(&fs::read_to_string(path.as_str().unwrap()).unwrap());
                        output.push_str(&exported.to_string());
                    }
                    Err(error) => output.push_str(&error.to_string()),
                },
                other => panic!("unknown step {other}"),
            }
            output.push('\n');
        }
        output
    }
}

mod version {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/version.rs"));
}

mod streamer {
    use serde_json::Value;

    include!(concat!(env!("OUT_DIR"), "/streamer.rs"));
}

mod analytics {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/analytics.rs"));

    pub fn parity(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let mut output = Value::Object(sanitize(input["event"].as_str().unwrap(), &input["props"])).to_string();
        output.push_str(&match shell_event(&input) {
            Ok(event) => format!("\n{} {}", event.name, Value::Object(event.props)),
            Err(error) => format!("\n{error}"),
        });
        output.push_str(&match ui_surface(&input) {
            Ok(surface) => format!("\n{}", surface.unwrap_or("none")),
            Err(error) => format!("\n{error}"),
        });
        output.push_str(&format!("\n{}", gpu_vendor(input["gpu"].as_str())));
        let root = std::env::current_dir().unwrap();
        let service = AnalyticsService::new("http://127.0.0.1:9", &root).unwrap();
        service.observe_runtime(&input["capabilities"]);
        output.push_str(&format!("\n{}", service.device()));
        for item in input["queue"].as_array().unwrap() {
            let props = item["props"].as_object().unwrap().clone();
            service.enqueue(item["install"].as_str().unwrap(), item["account"].clone(), "app_opened", props);
        }
        let queue = service.state.lock().unwrap().queue.drain(..).collect::<Vec<_>>();
        for mut batch in batches(queue.into_iter()) {
            for event in batch["events"].as_array_mut().unwrap() {
                event["ts"] = json!(0);
            }
            output.push_str(&format!("\n{batch}"));
        }
        output
    }
}

mod bug_reports {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/bug_reports.rs"));

    pub fn parity(input: &Value) -> String {
        let text = |key: &str| input[key].as_str().unwrap();
        let reporter = BugReporter::default();
        let mut output = format!("{}", enabled(&input["settings"]));
        for launch in input["launches"].as_array().unwrap() {
            output.push_str(&format!("\n{}", reporter.observe_launch(launch)));
        }
        output.push_str(&format!("\n{}", reporter.activity()));
        let rpc = BugReporter::rpc_incident(text("method"), text("code"), text("message"));
        let shell = BugReporter::shell_incident(&input["incident"]);
        for incident in rpc.iter().chain(shell.iter()) {
            output.push_str(&format!("\n{} {}", incident.trigger(), incident.details));
        }
        if let Err(error) = shell {
            output.push_str(&format!("\n{error}"));
        }
        output
    }
}

mod reports {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/reports.rs"));

    pub fn parity(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let mut output = super::bug_reports::parity(&input);
        output.push_str(&match required_text(&input["title"], 2, 9, "Title") {
            Ok(text) => format!("\n{text}"),
            Err(error) => format!("\n{error}"),
        });
        let install = input["install"].as_str().unwrap();
        output.push_str(&format!("\n{}", valid_install_id(install)));
        let document = || Document {
            install_id: install,
            account: &input["account"],
            activity: input["settings"].clone(),
            app: json!({}),
        };
        output.push_str(&format!("\n{}", document().automatic(input["incident"].clone())));
        output.push_str(&format!("\n{}", document().manual(install, "d")));
        let root = PathBuf::from(input["root"].as_str().unwrap());
        let client = ReportsClient::new("http://127.0.0.1:0", &root).unwrap();
        fs::create_dir_all(&client.pending).unwrap();
        for file in input["files"].as_array().unwrap() {
            fs::write(client.pending.join(file["name"].as_str().unwrap()), file["text"].as_str().unwrap()).unwrap();
        }
        assert!(client.retry_pending(1_000_000_000_000).is_empty());
        let mut left = fs::read_dir(&client.pending)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        left.sort();
        output.push_str(&format!("\n{}", left.join(" ")));
        output
    }
}

mod community {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/community.rs"));

    pub fn parity(input: &Value) -> String {
        let text = |key: &str| input[key].as_str().unwrap();
        [
            normalize_queue(&input["payload"]).map(|value| value.to_string()),
            normalize_server_mapping(&input["payload"]).map(|value| value.to_string()),
            build_community_proxy_url(text("user"), text("password")),
            normalize_community_proxy_url(text("url")),
        ]
        .map(|answer| answer.unwrap_or_else(|error| error))
        .join("\n")
    }
}

mod thanks {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/thanks.rs"));

    pub fn parity(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let mut output = super::community::parity(&input);
        output.push_str(&format!("\n{}", json!(parse_supporters(input["html"].as_str().unwrap()))));
        for person in input["people"].as_array().unwrap() {
            output.push_str(&match serde_json::from_value::<Contributor>(person.clone()) {
                Ok(person) => format!("\n{}", json!(normalize_contributor(person).into_iter().collect::<Vec<_>>())),
                Err(_) => "\nGitHub contributors response was invalid".to_owned(),
            });
        }
        output
    }
}

mod media {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/media.rs"));

    /// The names, paths, URLs and answers for one directory of files.
    pub fn parity(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let root = env::current_dir().unwrap().join(format!("{}-pictures", input["root"].as_str().unwrap())).join("OpenNOW");
        for folder in ["Screenshots", "Recordings"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in input["files"].as_array().unwrap() {
            fs::write(root.join(file.as_str().unwrap()), file.as_str().unwrap()).unwrap();
        }
        let service = MediaService { root: Some(root.clone()) };
        let mut output = String::new();
        let mut answer = |result: Result<Value, String>| {
            output.push_str(&result.map_or_else(|error| error, |value| value.to_string()));
            output.push('\n');
        };
        for title in input["titles"].as_array().unwrap() {
            let mut listed = service.list(&json!({"gameTitle":title})).unwrap();
            let items = listed["items"].as_array_mut().unwrap();
            for item in items.iter_mut() {
                item["createdAtMs"] = json!(0);
            }
            items.sort_by_key(Value::to_string);
            answer(Ok(listed));
            answer(Ok(json!(sanitized_title(title.as_str().unwrap()))));
        }
        for path in input["paths"].as_array().unwrap() {
            let path = path.as_str().unwrap().replace("ROOT", root.to_str().unwrap());
            answer(service.validate_recording_target(&json!({"outputPath":path})));
        }
        for (id, kind) in input["ids"].as_array().unwrap().iter().zip(["screenshot", "recording", "x"].iter().cycle()) {
            answer(service.delete(&json!({"confirmed":true, "kind":kind, "id":id})));
        }
        let mut left = [root.join("Screenshots"), root.join("Recordings")]
            .iter()
            .flat_map(|directory| fs::read_dir(directory).unwrap())
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        left.sort();
        answer(Ok(json!(left)));
        output
    }
}

mod proxy {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/proxy.rs"));
}

mod artwork_cache {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/artwork_cache.rs"));

    /// Opens a cache on the given files and looks each URL up without downloading any.
    pub fn parity(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let root = std::env::current_dir().unwrap().join(input["root"].as_str().unwrap());
        let version = root.join("artwork-cache/v1");
        fs::create_dir_all(version.join("objects")).unwrap();
        for file in input["files"].as_array().unwrap() {
            fs::write(version.join(file["name"].as_str().unwrap()), file["text"].as_str().unwrap()).unwrap();
        }
        let cache = ArtworkCache::new(&root, mpsc::channel().0);
        let mut output = String::new();
        for url in input["urls"].as_array().unwrap() {
            let answer = match validate_source_url(url.as_str().unwrap(), false) {
                Err(error) => error,
                Ok(url) => cache.state.lookup(&cache_key(&url), None).map_or_else(
                    || format!("pending {url}"),
                    |cached| format!("ready {url} {} {}", cached.file_url, cached.file_path),
                ),
            };
            output.push_str(&answer.replace(root.to_str().unwrap(), "ROOT"));
            output.push('\n');
        }
        drop(cache);
        let saved: Value = serde_json::from_slice(&fs::read(version.join("index.json")).unwrap()).unwrap();
        for (key, entry) in saved["entries"].as_object().unwrap() {
            let old = entry["lastAccessMs"].as_u64().unwrap() > 1 << 50;
            output.push_str(&format!("{key} {} {} {old}\n", entry["extension"], entry["sizeBytes"]));
        }
        for part in [&version, &version.join("objects")] {
            let mut names = fs::read_dir(part)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>();
            names.sort();
            output.push_str(&names.join(" "));
            output.push('\n');
        }
        output
    }
}

mod discord {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/discord.rs"));

    pub fn parity(input: &str) -> String {
        match activity_payload(&serde_json::from_str(input).unwrap()) {
            Ok(activity) => activity.to_string(),
            Err(message) => message,
        }
    }

    /// Runs the steps against whatever answers in the given directory, or on the pipe on Windows.
    pub fn live(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let service = DiscordService::with_directories(vec![PathBuf::from(input["directory"].as_str().unwrap())]);
        let mut output = String::new();
        for step in input["steps"].as_array().unwrap() {
            if let Some(pause) = step["pause"].as_u64() {
                thread::sleep(Duration::from_millis(pause));
                continue;
            }
            match service.sync(step) {
                Ok(status) => output.push_str(&format!("{status}\n")),
                Err(message) => output.push_str(&format!("{message}\n")),
            }
        }
        output
    }
}

mod console_profiles {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../opennow-core/src/console_profiles.rs"));

    /// Runs the steps on a store in the working directory; ends with the file they left.
    pub fn parity(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let root = PathBuf::from(input["root"].as_str().unwrap());
        let path = root.join("console-profiles-qt.json");
        fs::create_dir_all(&root).unwrap();
        fs::write(&path, input["file"].as_str().unwrap()).unwrap();
        let profiles = ConsoleProfiles::load(&root);
        let mut output = String::new();
        for step in input["steps"].as_array().unwrap() {
            let user = step["user"].as_str().unwrap();
            let pin = step["pin"].as_str().unwrap_or_default();
            let mut answer = match step["do"].as_str().unwrap() {
                "set" => profiles.set_pin(user, pin, step["current"].as_str()).unwrap(),
                "clear" => profiles.clear_pin(user, pin).unwrap(),
                "verify" => profiles.verify(user, pin).unwrap(),
                "status" => profiles.status(user),
                "forget" => json!(profiles.forget(user).is_ok()),
                "forget-all" => json!(profiles.forget_all().is_ok()),
                other => panic!("unknown step {other}"),
            };
            if let Some(until) = answer["lockedUntilMs"].as_u64() {
                answer["lockedUntilMs"] = relative(until);
            }
            output.push_str(&answer.to_string());
            output.push('\n');
        }
        output.push_str(&fs::read_to_string(path).unwrap());
        output
    }

    /// A time close to now, as the tens of seconds until it.
    fn relative(until: u64) -> Value {
        let left = until.saturating_sub(now_ms());
        if left < 1_000_000 { json!(format!("+{}", left.div_ceil(10_000))) } else { json!(until) }
    }
}

mod push {
    use aes_gcm::aead::{Aead, KeyInit};
    use aes_gcm::{Aes128Gcm, Nonce};
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use opennow_core::push::*;
    use p256::elliptic_curve::sec1::ToSec1Point;
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use std::io::{ErrorKind, Read, Write};
    use std::net::{Shutdown, TcpStream};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn text(value: &Value) -> String {
        value.as_str().unwrap_or_default().to_owned()
    }

    fn decode(value: &Value) -> Vec<u8> {
        URL_SAFE_NO_PAD.decode(value.as_str().unwrap()).unwrap()
    }

    /// The configuration that a push.json gives.
    pub fn config(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let root = std::path::PathBuf::from(input["root"].as_str().unwrap());
        std::fs::create_dir_all(&root).unwrap();
        if let Some(file) = input["file"].as_str() {
            std::fs::write(root.join(PUSH_CONFIG_FILE), file).unwrap();
        }
        let provider = input["provider"].as_str().unwrap();
        let found = match push_config_for_provider(&root, provider, "device".into()) {
            PushConfig::Absent => bundled_push_config(provider, "device".into()),
            PushConfig::Configured(config) => *config,
            PushConfig::Suppressed => return "off".into(),
        };
        let (e, i) = (found.endpoints, found.identity);
        [
            e.checkin, e.c2dm, e.fis, e.fcm_registration, e.fcm_send, e.mcs_host, e.mcs_port.to_string(), e.pns, e.pns_client_id,
            i.project_id, i.api_key, i.sender_id, i.app_id, i.firebase_app_id, i.vapid_key.unwrap_or_default(),
            found.provider_id, found.device_id,
            format!("{:?}", [found.registration_timeout, found.connect_timeout, found.login_timeout, found.heartbeat_interval,
                found.minimum_heartbeat_interval, found.maximum_heartbeat_interval, found.heartbeat_ack_timeout, found.coalescing_window,
                found.backoff_initial, found.backoff_maximum].map(|time| time.as_millis() as u64)),
        ]
        .join("\n")
    }

    /// Seals a message as a push service does.
    pub fn seal(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let (public, auth) = (decode(&input["public"]), decode(&input["auth"]));
        let plain = input["plain"].as_str().unwrap().as_bytes();
        let secret = p256::SecretKey::from_slice(&rand::random::<[u8; 32]>()).unwrap();
        let ours = secret.public_key().to_sec1_point(false).as_bytes().to_vec();
        let shared = secret.diffie_hellman(&p256::PublicKey::from_sec1_bytes(&public).unwrap());
        let salt: [u8; 16] = rand::random();
        let derive = |salt: &[u8], key: &[u8], info: &[u8], length: usize| {
            let mut out = vec![0; length];
            hkdf::Hkdf::<sha2::Sha256>::new(Some(salt), key).expand(info, &mut out).unwrap();
            out
        };
        let padding = input["padding"].as_u64().unwrap_or(0) as usize;
        let body = if input["scheme"] == "aesgcm" {
            let context = [&[0, 65], &public[..], &[0, 65], &ours[..]].concat();
            let info = |name: &str| [format!("Content-Encoding: {name}\0P-256\0").as_bytes(), &context].concat();
            let input_key = derive(&auth, shared.raw_secret_bytes(), b"Content-Encoding: auth\0", 32);
            let key = derive(&salt, &input_key, &info("aesgcm"), 16);
            let nonce = derive(&salt, &input_key, &info("nonce"), 12);
            let record = [&(padding as u16).to_be_bytes()[..], &vec![0; padding], plain].concat();
            Aes128Gcm::new_from_slice(&key).unwrap().encrypt(Nonce::from_slice(&nonce), &record[..]).unwrap()
        } else {
            let input_key = derive(&auth, shared.raw_secret_bytes(), &[b"WebPush: info\0", &public[..], &ours[..]].concat(), 32);
            let cipher = Aes128Gcm::new_from_slice(&derive(&salt, &input_key, b"Content-Encoding: aes128gcm\0", 16)).unwrap();
            let nonce = derive(&salt, &input_key, b"Content-Encoding: nonce\0", 12);
            let size = input["record"].as_u64().unwrap_or(4096) as usize;
            let mut body = [&salt[..], &(size as u32).to_be_bytes(), &[65], &ours].concat();
            let chunks: Vec<&[u8]> = plain.chunks(size - 17).collect();
            for (number, chunk) in chunks.iter().enumerate() {
                let last = number + 1 == chunks.len();
                let mut record = [chunk, &[if last { 2 } else { 1 }][..]].concat();
                if last {
                    record.resize((record.len() + padding).min(size - 16), 0);
                }
                let mut nonce = nonce.clone();
                for (byte, count) in nonce[4..].iter_mut().zip((number as u64).to_be_bytes()) {
                    *byte ^= count;
                }
                body.extend(cipher.encrypt(Nonce::from_slice(&nonce), &record[..]).unwrap());
            }
            body
        };
        json!({"body": hex(&body), "dh": URL_SAFE_NO_PAD.encode(ours), "salt": URL_SAFE_NO_PAD.encode(salt)}).to_string()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// What the app is told of a sealed message.
    pub fn open(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let keys = EceKeyPair::from_parts(&decode(&input["private"]), &decode(&input["public"]), &decode(&input["auth"])).unwrap();
        let body = super::unhex(input["body"].as_str().unwrap());
        let Ok(plain) = decrypt_web_push(&keys, input["encoding"].as_str(), input["key"].as_str(), input["encryption"].as_str(), &body) else {
            return "refused".into();
        };
        event(&plain).map_or("nothing".into(), |event| push_event_payload(&event, 7).to_string())
    }

    /// The worker's own steps from a message to an event, which are private.
    fn event(plain: &[u8]) -> Option<PushEvent> {
        let value: Value = serde_json::from_slice(plain).ok()?;
        let read = PushMessage::parse(value.get("data")?.as_object()?)?;
        let mut changed_ids: Vec<String> = Vec::new();
        for id in read.changed_ids {
            if changed_ids.len() < MAXIMUM_CHANGED_IDS && !changed_ids.contains(&id) {
                changed_ids.push(id);
            }
        }
        Some(match read.message_type? {
            MessageType::LibraryChange => PushEvent::LibraryChanged { changed_ids },
            MessageType::FavoritesChange => PushEvent::FavoritesChanged { changed_ids },
            MessageType::SubscriptionChange => PushEvent::SubscriptionChanged { changed_ids },
            MessageType::LinkedAccountChange => PushEvent::LinkedAccountChanged { account_type: read.account_type, linked: read.account_linked },
            MessageType::PlatformSyncChange => PushEvent::PlatformSyncChanged {
                platform_code: read.platform_code,
                sync_state: read.sync_state,
                sync_date: read.sync_date,
                sync_game_count: read.sync_game_count,
            },
            _ => return None,
        })
    }

    /// Saves registrations as `RegistrationStore` does, but in memory.
    struct Store(Arc<Mutex<BTreeMap<String, String>>>);

    impl PushStateStore for Store {
        fn load(&self, account: &str) -> Result<Option<Registration>, PushError> {
            let saved = self.0.lock().unwrap().get(account).cloned();
            saved.map(|text| serde_json::from_str(&text).map_err(|_| PushError::new("push_store_corrupt", ""))).transpose()
        }

        fn save(&self, account: &str, registration: &Registration) -> Result<(), PushError> {
            self.0.lock().unwrap().insert(account.into(), serde_json::to_string(registration).unwrap());
            Ok(())
        }

        fn clear(&self, account: &str) -> Result<(), PushError> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }

    /// The transport without TLS, whose roots are built in.
    struct Plain(TcpStream);

    impl PushTransport for Plain {
        fn send(&mut self, frame: &[u8], _: Duration) -> Result<(), PushError> {
            self.0.write_all(frame).map_err(|_| PushError::new("push_transport_failed", ""))
        }

        fn recv(&mut self, timeout: Duration) -> Result<Vec<u8>, PushError> {
            self.0.set_read_timeout(Some(timeout)).map_err(|_| PushError::new("push_transport_failed", ""))?;
            let mut buffer = vec![0; 16 * 1024];
            match self.0.read(&mut buffer) {
                Ok(0) => Err(PushError::new("push_transport_closed", "")),
                Ok(count) => Ok(buffer[..count].to_vec()),
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(Vec::new()),
                Err(_) => Err(PushError::new("push_transport_failed", "")),
            }
        }

        fn close(&mut self) {
            let _ = self.0.shutdown(Shutdown::Both);
        }
    }

    struct Dial;

    impl PushTransportFactory for Dial {
        fn connect(&self, _: &str, port: u16, _: Duration) -> Result<Box<dyn PushTransport>, PushError> {
            let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|_| PushError::new("push_transport_failed", ""))?;
            Ok(Box::new(Plain(stream)))
        }
    }

    fn live_config(input: &Value, given: &Value) -> PushOwnerConfig {
        let url = input["url"].as_str().unwrap();
        let identity = &given["identity"];
        let time = |name: &str| Duration::from_millis(given["timing"][name].as_u64().unwrap());
        PushOwnerConfig {
            registration_timeout: time("request"),
            connect_timeout: time("connect"),
            login_timeout: time("login"),
            heartbeat_interval: time("heartbeat"),
            minimum_heartbeat_interval: time("minimumHeartbeat"),
            maximum_heartbeat_interval: time("maximumHeartbeat"),
            heartbeat_ack_timeout: time("heartbeatAnswer"),
            coalescing_window: time("collect"),
            backoff_initial: time("firstRetry"),
            backoff_maximum: time("lastRetry"),
            ..PushOwnerConfig::bounded(
                PushEndpoints {
                    checkin: format!("{url}/checkin"),
                    c2dm: format!("{url}/c2dm"),
                    fis: format!("{url}/fis"),
                    fcm_registration: format!("{url}/fcm/"),
                    fcm_send: format!("{url}/send"),
                    mcs_host: "localhost".into(),
                    mcs_port: input["port"].as_u64().unwrap() as u16,
                    pns: format!("{url}/pns"),
                    pns_client_id: "client".into(),
                },
                PushIdentity {
                    project_id: text(&identity["projectId"]),
                    api_key: text(&identity["apiKey"]),
                    sender_id: text(&identity["senderId"]),
                    app_id: text(&identity["appId"]),
                    firebase_app_id: text(&identity["firebaseAppId"]),
                    vapid_key: Some(text(&identity["vapidKey"])).filter(|key| !key.is_empty()),
                },
                text(&given["providerId"]),
                text(&given["deviceId"]),
            )
        }
    }

    fn scope(account: &Value) -> Option<PushScope> {
        Some(PushScope {
            user_id: account.get("user")?.as_str()?.into(),
            provider_id: account["provider"].as_str()?.into(),
            generation: account["generation"].as_u64()?,
        })
    }

    /// Runs the worker against the given servers and answers its events and what it saved.
    pub fn live(input: &str) -> String {
        let input: Value = serde_json::from_str(input).unwrap();
        let saved = Arc::new(Mutex::new(BTreeMap::new()));
        if let Some(text) = input["saved"].as_str() {
            saved.lock().unwrap().insert("nvidia:user".to_owned(), text.to_owned());
        }
        let account = Arc::new(Mutex::new((scope(&input["account"]), true)));
        let events = Arc::new(Mutex::new(Vec::new()));
        let (sink, current, tokens) = (Arc::clone(&events), Arc::clone(&account), Arc::clone(&account));
        let mut owner = PushOwner::new(
            live_config(&input, &input["config"]),
            PushOwnerDeps {
                http: Arc::new(ReqwestPushHttp::new().unwrap()),
                transport: Arc::new(Dial),
                store: Arc::new(Store(Arc::clone(&saved))),
                sink: Arc::new(move |event, generation| sink.lock().unwrap().push(push_event_payload(&event, generation))),
                scope_source: Arc::new(move || current.lock().unwrap().0.clone()),
                token_source: Arc::new(move |scope| {
                    let (now, has_token) = tokens.lock().unwrap().clone();
                    (has_token && now.as_ref() == Some(scope)).then(|| format!("token-{}", scope.user_id))
                }),
            },
        );
        owner.start().unwrap();
        for step in input["steps"].as_array().unwrap() {
            if let Some(pause) = step.as_u64() {
                std::thread::sleep(Duration::from_millis(pause));
            } else if let Some(value) = step.get("account") {
                account.lock().unwrap().0 = scope(value);
            } else if let Some(value) = step.get("token") {
                account.lock().unwrap().1 = value.as_bool().unwrap();
            } else if step["config"].is_null() {
                owner.stop();
            } else {
                let config = live_config(&input, &step["config"]);
                if owner.config().0 != config {
                    owner.update_config(config);
                }
                owner.start().unwrap();
            }
        }
        assert!(owner.shutdown(Duration::from_secs(5)));
        json!({"events": *events.lock().unwrap(), "saved": *saved.lock().unwrap()}).to_string()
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
        let answer = match operation {
            "analytics" => analytics::parity(&text),
            "discord" => discord::parity(&text),
            "discord-live" => discord::live(&text),
            "push-config" => push::config(&text),
            "push-seal" => push::seal(&text),
            "push-open" => push::open(&text),
            "push-live" => push::live(&text),
            "thanks" => thanks::parity(&text),
            "artwork" => artwork_cache::parity(&text),
            "media" => media::parity(&text),
            "reports" => reports::parity(&text),
            "profiles" => console_profiles::parity(&text),
            _ => diagnostics::parity(operation, &text).expect("unknown operation"),
        };
        for byte in answer.bytes() {
            output.push_str(&format!("{byte:02x}"));
        }
        output.push('\n');
    }
    print!("{output}");
}
