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
