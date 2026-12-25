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
        let client = ReportsClient::new("http://127.0.0.1:9", &root).unwrap();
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
        let root = env::current_dir().unwrap().join(input["root"].as_str().unwrap());
        for folder in ["Screenshots", "Recordings"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in input["files"].as_array().unwrap() {
            fs::write(root.join(file.as_str().unwrap()), file.as_str().unwrap()).unwrap();
        }
        let service = MediaService { root: Some(root.clone()) };
        let mut output = String::new();
        let mut answer = |result: Result<Value, String>| {
            let text = result.map_or_else(|error| error, |value| value.to_string());
            output.push_str(&text.replace(root.to_str().unwrap(), "ROOT"));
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
