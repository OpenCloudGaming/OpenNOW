use serde_json::{Value, json};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod master;

const ENTRY_LIMIT: usize = 1_200;
const ENTRY_SUMMARY_BYTES: usize = 480;
const ENTRY_LOG_BYTES: usize = 16 * 1024;
const LOG_LIMIT_BYTES: u64 = 5 * 1024 * 1024;

pub fn stream_endpoint_evidence(session: &Value) -> Value {
    let number = |value: &Value| {
        value
            .as_u64()
            .or_else(|| value.as_str().and_then(|text| text.parse::<u64>().ok()))
            .filter(|number| *number <= u64::from(u16::MAX))
    };
    let connections = session["connectionInfo"].as_array();
    let descriptors = connections
        .into_iter()
        .flatten()
        .take(16)
        .map(|connection| {
            let resource = connection["resourcePath"].as_str().unwrap_or_default();
            let kind = if resource.is_empty() {
                "missing"
            } else if resource.starts_with('/') {
                "relative"
            } else {
                match url::Url::parse(resource)
                    .ok()
                    .as_ref()
                    .map(|url| url.scheme())
                {
                    Some("wss") => "wss",
                    Some("https") => "https",
                    Some("rtsps") => "rtsps",
                    Some("rtsp") => "rtsp",
                    _ => "other",
                }
            };
            json!({"usage":number(&connection["usage"]),
            "appLevelProtocol":number(&connection["appLevelProtocol"]),
            "protocol":number(&connection["protocol"]),
            "port":number(&connection["port"]), "resourceKind":kind,
            "hasAddress":connection["ip"].as_str().is_some_and(|value| !value.is_empty())})
        })
        .collect::<Vec<_>>();
    json!({"transportMode":session["transportMode"].as_str().filter(|mode| matches!(*mode, "nvst" | "webrtc")),
        "connectionCount":connections.map_or(0, Vec::len), "connections":descriptors,
        "hasSignalingUrl":session["signalingUrl"].as_str().is_some_and(|value| !value.is_empty()),
        "signalingPort":session["signalingUrl"].as_str().and_then(|raw| url::Url::parse(raw).ok()).and_then(|url| url.port_or_known_default()),
        "reportedNativeTransport":session["reportedNativeTransport"].as_bool()})
}

pub fn stream_profile_evidence(session: &Value) -> Value {
    let profile = &session["negotiatedStreamProfile"];
    let mut evidence = json!({
        "codec": profile["codec"].as_str().filter(|value| matches!(*value, "H264" | "H265" | "HEVC" | "AV1")),
        "codecSource": profile["codecSource"].as_str().filter(|value| matches!(*value, "request" | "server" | "unreported")),
        "colorQuality": profile["colorQuality"].as_str().filter(|value| matches!(*value, "8bit_420" | "8bit_444" | "10bit_420" | "10bit_444")),
        "enableHdr": profile["enableHdr"].as_bool()
    });
    for section in ["requestedStreamingFeatures", "finalizedStreamingFeatures"] {
        let mut fields = serde_json::Map::new();
        for field in ["codec", "bitDepth", "chromaFormat"] {
            if let Some(value) = session[section].get(field) {
                let number = value
                    .as_i64()
                    .or_else(|| value.as_str().and_then(|text| text.parse::<i64>().ok()));
                fields.insert(field.to_owned(), json!(number));
            }
        }
        evidence[section] = Value::Object(fields);
    }
    evidence
}

pub fn native_runtime_evidence(capabilities: &Value) -> Value {
    let mut evidence = serde_json::Map::new();
    for field in [
        "supportsVideoDecode",
        "supportsVideoPresent",
        "nativeHdrSupported",
    ] {
        if let Some(value) = capabilities[field].as_bool() {
            evidence.insert(field.to_owned(), json!(value));
        }
    }
    if let Some(version) = capabilities["protocolVersion"]
        .as_u64()
        .filter(|v| *v <= u32::MAX as u64)
    {
        evidence.insert("protocolVersion".to_owned(), json!(version));
    }
    let mut backends = Vec::new();
    for backend in capabilities["videoBackends"]
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
    {
        let Some(name) = backend["backend"].as_str().filter(|name| {
            matches!(
                *name,
                "vulkan"
                    | "cuda"
                    | "vaapi"
                    | "v4l2"
                    | "d3d11"
                    | "d3d12"
                    | "videotoolbox"
                    | "software"
                    | "ffmpeg"
            )
        }) else {
            continue;
        };
        let mut entry = serde_json::Map::from_iter([("backend".to_owned(), json!(name))]);
        if let Some(platform) = backend["platform"]
            .as_str()
            .filter(|name| matches!(*name, "linux" | "windows" | "macos" | "cross-platform"))
        {
            entry.insert("platform".to_owned(), json!(platform));
        }
        if let Some(value) = backend["available"].as_bool() {
            entry.insert("available".to_owned(), json!(value));
        }
        if let Some(reason) = backend["reason"].as_str() {
            entry.insert("reason".to_owned(), json!(runtime_failure_reason(reason)));
        }
        let mut codecs = Vec::new();
        for codec in backend["codecs"].as_array().into_iter().flatten().take(8) {
            let Some(name) = codec["codec"]
                .as_str()
                .filter(|name| matches!(*name, "h264" | "h265" | "av1"))
            else {
                continue;
            };
            let mut item = serde_json::Map::from_iter([("codec".to_owned(), json!(name))]);
            for field in ["available", "hdrSupported"] {
                if let Some(value) = codec[field].as_bool() {
                    item.insert(field.to_owned(), json!(value));
                }
            }
            if let Some(reason) = codec["reason"].as_str() {
                item.insert("reason".to_owned(), json!(runtime_failure_reason(reason)));
            }
            codecs.push(Value::Object(item));
        }
        entry.insert("codecs".to_owned(), json!(codecs));
        backends.push(Value::Object(entry));
    }
    evidence.insert("videoBackends".to_owned(), json!(backends));
    if let Some(adapters) = graphics_adapter_evidence(capabilities) {
        evidence.insert("graphicsAdapters".to_owned(), Value::Array(adapters));
    }
    Value::Object(evidence)
}

fn graphics_adapter_evidence(capabilities: &Value) -> Option<Vec<Value>> {
    let source = capabilities.get("graphicsAdapters")?.as_array()?;
    if source.is_empty() {
        return None;
    }
    let mut adapters = Vec::new();
    for adapter in source.iter().take(8) {
        let mut entry = serde_json::Map::new();
        if let Some(name) = adapter["name"].as_str() {
            entry.insert("name".to_owned(), json!(runtime_failure_reason(name)));
        }
        if let Some(active) = adapter["active"].as_bool() {
            entry.insert("active".to_owned(), json!(active));
        }
        if let Some(main10) = adapter["h265Main10"].as_bool() {
            entry.insert("h265Main10".to_owned(), json!(main10));
        }
        let codecs = adapter["codecs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|codec| {
                codec
                    .as_str()
                    .filter(|name| matches!(*name, "h264" | "h265" | "av1"))
                    .map(|name| json!(name))
            })
            .take(4)
            .collect::<Vec<_>>();
        entry.insert("codecs".to_owned(), json!(codecs));
        if let Some(reason) = adapter["reason"].as_str() {
            entry.insert("reason".to_owned(), json!(runtime_failure_reason(reason)));
        }
        adapters.push(Value::Object(entry));
    }
    Some(adapters)
}

pub fn runtime_failure_reason(value: &str) -> String {
    let bounded = value.chars().take(4096).collect::<String>();
    redact_trace(&bounded, 480)
}

fn redact_trace(value: &str, limit: usize) -> String {
    static SENSITIVE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = SENSITIVE.get_or_init(|| {
        regex::Regex::new(concat!(
            r#"(?i)(?:https?://|wss://|/home/|/users/|[a-z]:\\+users\\+)\S+"#,
            r#"|\b(?:bearer|gfnjwt)\s+[^\s,;]+"#,
            r#"|\b[a-z_]*(?:token|authorization|password|secret)[a-z_]*["']?\s*[:=]\s*"#,
            r#"(?:\"(?:\\.|[^\"\\])*\"|'(?:\\.|[^'\\])*'|(?:(?:bearer|gfnjwt|basic)\s+)?[^\s,;]+)"#,
        ))
        .unwrap()
    });
    let normalized = if value.chars().any(char::is_control) {
        std::borrow::Cow::Owned(value.replace(char::is_control, " "))
    } else {
        std::borrow::Cow::Borrowed(value)
    };
    let redacted = pattern.replace_all(&normalized, "[redacted]");
    redact(&redact_ipv4(&redacted), limit)
}

fn redact_ipv4(value: &str) -> std::borrow::Cow<'_, str> {
    static IPV4: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = IPV4.get_or_init(|| {
        regex::Regex::new(
            r"(?:(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])\.){3}(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])",
        )
        .unwrap()
    });
    let bounded = |c: char| !(c.is_ascii_alphanumeric() || c == '.');
    let mut result: Option<String> = None;
    let mut last = 0;
    for found in pattern.find_iter(value) {
        if !value[..found.start()]
            .chars()
            .next_back()
            .is_none_or(bounded)
            || !value[found.end()..].chars().next().is_none_or(bounded)
        {
            continue;
        }
        let output = result.get_or_insert_with(|| String::with_capacity(value.len()));
        output.push_str(&value[last..found.start()]);
        output.push_str("[redacted]");
        last = found.end();
    }
    match result {
        Some(mut output) => {
            output.push_str(&value[last..]);
            std::borrow::Cow::Owned(output)
        }
        None => std::borrow::Cow::Borrowed(value),
    }
}

pub fn embedded_drop_evidence(params: &Value) -> Value {
    let mut evidence = serde_json::Map::new();
    for section in ["embeddedStream", "lastSessionReport"] {
        let Some(source) = params[section]["drops"].as_object() else {
            continue;
        };
        let mut drops = serde_json::Map::new();
        for field in [
            "videoDropCount",
            "audioDiscardedMs",
            "audioPacketDropCount",
            "callbackDropCount",
            "otherQueueDropCount",
        ] {
            if let Some(value) = source.get(field).filter(|value| {
                value.as_f64().is_some_and(|number| {
                    (0.0..=9_007_199_254_740_991.0).contains(&number)
                        && (field == "audioDiscardedMs" || number.fract() == 0.0)
                })
            }) {
                drops.insert(field.to_owned(), value.clone());
            }
        }
        evidence.insert(section.to_owned(), json!({"drops": drops}));
    }
    Value::Object(evidence)
}

#[derive(Clone)]
struct Entry {
    at_ms: u128,
    area: String,
    event: String,
    detail: String,
}

pub struct MasterLogWorker {
    stop: Option<mpsc::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for MasterLogWorker {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn trace_timestamp(value: &str) -> Option<i64> {
    value.parse().ok().or_else(|| {
        let iso = value.strip_suffix('Z').unwrap_or(value);
        chrono::NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M:%S%.f")
            .ok()
            .map(|time| time.and_utc().timestamp_millis())
    })
}

pub struct DiagnosticsService {
    directory: PathBuf,
    current_path: PathBuf,
    previous_path: PathBuf,
    entries: Mutex<VecDeque<Entry>>,
    master: Mutex<master::MasterLog>,
}

impl DiagnosticsService {
    pub fn new(data_dir: &Path) -> io::Result<Self> {
        let directory = data_dir.join("diagnostics");
        fs::create_dir_all(&directory)?;
        let current_path = directory.join("current.log");
        let previous_path = directory.join("previous.log");
        let service = Self {
            directory,
            current_path,
            previous_path,
            entries: Mutex::new(VecDeque::with_capacity(ENTRY_LIMIT)),
            master: Mutex::default(),
        };
        service.rotate_log(0)?;
        Ok(service)
    }

    pub fn watch_master_log(self: &Arc<Self>) -> io::Result<MasterLogWorker> {
        let (stop, signal) = mpsc::channel();
        let service = Arc::clone(self);
        let worker = thread::Builder::new()
            .name("opennow-diagnostics".to_owned())
            .spawn(move || {
                loop {
                    let _ = service.refresh_master_log();
                    if signal.recv_timeout(Duration::from_secs(5))
                        != Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        let _ = service.refresh_master_log();
                        break;
                    }
                }
            })?;
        Ok(MasterLogWorker {
            stop: Some(stop),
            worker: Some(worker),
        })
    }

    fn refresh_master_log(&self) -> io::Result<PathBuf> {
        self.master
            .lock()
            .expect("master diagnostics poisoned")
            .refresh(&self.directory)
    }

    fn rotate_log(&self, incoming_bytes: u64) -> io::Result<()> {
        let size = match self.current_path.metadata() {
            Ok(metadata) => metadata.len(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if size.saturating_add(incoming_bytes) <= LOG_LIMIT_BYTES {
            return Ok(());
        }
        match fs::remove_file(&self.previous_path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if size <= LOG_LIMIT_BYTES {
            return fs::rename(&self.current_path, &self.previous_path);
        }
        let mut current = fs::File::open(&self.current_path)?;
        current.seek(SeekFrom::Start(size.saturating_sub(LOG_LIMIT_BYTES)))?;
        let mut tail = BufReader::new(current.take(LOG_LIMIT_BYTES));
        tail.skip_until(b'\n')?;
        let mut previous = fs::File::create(&self.previous_path)?;
        io::copy(&mut tail, &mut previous)?;
        OpenOptions::new()
            .write(true)
            .open(&self.current_path)?
            .set_len(0)
    }

    pub fn record(&self, area: &str, event: &str, detail: impl AsRef<str>) {
        let detail = redact_trace(detail.as_ref(), ENTRY_LOG_BYTES);
        let entry = Entry {
            at_ms: now_ms(),
            area: clean(area, 48),
            event: clean(event, 72),
            detail: redact(&detail, ENTRY_SUMMARY_BYTES),
        };
        let mut entries = self.entries.lock().expect("diagnostics poisoned");
        if entries.len() == ENTRY_LIMIT {
            entries.pop_front();
        }
        entries.push_back(entry.clone());
        let line = format!(
            "{} [{}] {}: {detail}\n",
            entry.at_ms, entry.area, entry.event
        );
        if self.rotate_log(line.len() as u64).is_err() {
            return;
        }
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.current_path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }

    pub fn snapshot(&self) -> Value {
        let entries = self.entries.lock().expect("diagnostics poisoned");
        let mut values = entries
            .iter()
            .rev()
            .take(200)
            .map(|entry| {
                json!({
                    "atMs": entry.at_ms.to_string(),
                    "area": entry.area,
                    "event": entry.event,
                    "detail": entry.detail
                })
            })
            .collect::<Vec<_>>();
        drop(entries);
        // The in-app diagnostics screen uses this same bounded entry contract.
        // Read adjacent embedded-runtime traces only on an explicit snapshot request.
        for name in ["qt-native.log", "native-streamer.log", "core-process.log"] {
            if let Ok(tail) = native_log_tail(&self.directory.join(name)) {
                for line in tail.lines().rev().take(60) {
                    let Some((timestamp, detail)) = line.split_once(' ') else {
                        continue;
                    };
                    let Some(at_ms) = trace_timestamp(timestamp) else {
                        continue;
                    };
                    values.push(json!({
                        "atMs":at_ms.to_string(), "area":name,
                        "event":"trace", "detail":redact(detail, 480)
                    }));
                }
            }
        }
        values.sort_by_key(|entry| {
            std::cmp::Reverse(
                entry["atMs"]
                    .as_str()
                    .and_then(|value| value.parse::<u128>().ok())
                    .unwrap_or(0),
            )
        });
        values.truncate(200);
        json!({
            "entries": values,
            "persistent": true,
            "redacted": true,
            "currentBytes": self.current_path.metadata().map(|value| value.len()).unwrap_or(0),
            "previousRunAvailable": self.previous_path.is_file()
        })
    }

    pub fn export(&self) -> io::Result<Value> {
        self.export_with_runtime(None)
    }

    pub fn export_with_runtime(&self, runtime: Option<&Value>) -> io::Result<Value> {
        fs::create_dir_all(&self.directory)?;
        // Serialize export with the live master writer so the copy sees one
        // complete snapshot, including any source appends since the last tick.
        let mut master = self.master.lock().expect("master diagnostics poisoned");
        let master_path = master.refresh(&self.directory)?;
        let mut timestamp = now_ms();
        let (path, temporary, file) = loop {
            let path = self
                .directory
                .join(format!("opennow-diagnostics-{timestamp}.txt"));
            let temporary = path.with_extension("txt.tmp");
            if !path.try_exists()? {
                match OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temporary)
                {
                    Ok(file) => break (path, temporary, file),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
            }
            timestamp += 1;
        };
        let mut output = BufWriter::new(file);
        output.write_all(
            b"OpenNOW Qt/Rust diagnostics\nSecrets, URLs, tokens, e-mail addresses and local user paths are redacted.\n\n",
        )?;
        io::copy(&mut fs::File::open(&master_path)?, &mut output)?;
        drop(master);
        if let Some(runtime) = runtime {
            output.write_all(b"\nStructured runtime snapshot\n---------------------------\n")?;
            let mut runtime = runtime.clone();
            redact_snapshot(&mut runtime);
            serde_json::to_writer_pretty(&mut output, &runtime).map_err(io::Error::other)?;
            output.write_all(b"\n")?;
        }
        output.flush()?;
        let size_bytes = output.get_ref().metadata()?.len();
        drop(output);
        fs::rename(&temporary, &path)?;
        Ok(json!({
            "path": path.to_string_lossy(),
            "sizeBytes": size_bytes,
            "redacted": true,
            "runtimeSnapshotIncluded": runtime.is_some(),
            "masterLogPath": master_path
        }))
    }

    pub fn export_acceptance(&self, manifest: &Value) -> io::Result<Value> {
        if manifest["schemaVersion"].as_u64() != Some(1)
            || manifest["kind"].as_str() != Some("opennow.live-acceptance")
            || !acceptance_value_is_safe(manifest)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Acceptance manifest is invalid or contains sensitive values",
            ));
        }
        fs::create_dir_all(&self.directory)?;
        let path = self
            .directory
            .join(format!("opennow-live-acceptance-{}.json", now_ms()));
        let temporary = path.with_extension("json.tmp");
        let mut bytes = serde_json::to_vec_pretty(manifest).map_err(io::Error::other)?;
        bytes.push(b'\n');
        fs::write(&temporary, &bytes)?;
        fs::rename(&temporary, &path)?;
        Ok(json!({
            "path": path.to_string_lossy(),
            "sizeBytes": bytes.len(),
            "redacted": true,
            "schemaVersion": 1
        }))
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn clean(value: &str, limit: usize) -> String {
    value
        .chars()
        .filter(|value| !value.is_control())
        .take(limit)
        .collect()
}

fn redact(value: &str, limit: usize) -> String {
    let mut result = String::with_capacity(value.len().min(limit));
    for token in value.split_whitespace() {
        let normalized = token.trim_start_matches(['"', '\'', '{', '[', '(', ',', ':']);
        let lower = normalized.to_ascii_lowercase();
        let sensitive = lower.contains("token")
            || lower.contains("authorization")
            || lower.contains("password")
            || lower.contains("secret")
            || lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("wss://")
            || normalized.contains('@')
            || lower.starts_with("/home/")
            || lower.starts_with("/users/")
            || lower.starts_with("c:\\users\\")
            || lower.starts_with("c:\\\\users\\\\");
        let rendered = if sensitive { "[redacted]" } else { token };
        if !result.is_empty() {
            result.push(' ');
        }
        if result.len() + rendered.len() > limit {
            result.push('…');
            break;
        }
        result.push_str(rendered);
    }
    result
}

fn redact_snapshot(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                if ["token", "authorization", "password", "secret"]
                    .iter()
                    .any(|sensitive| key.to_ascii_lowercase().contains(sensitive))
                {
                    *value = json!("[redacted]");
                } else {
                    redact_snapshot(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact_snapshot),
        Value::String(text) => *text = redact_trace(text, usize::MAX),
        _ => {}
    }
}

pub(crate) fn acceptance_text_is_safe(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    !value.contains('@')
        && !lower.starts_with("http://")
        && !lower.starts_with("https://")
        && !lower.starts_with("wss://")
        && !lower.starts_with("/home/")
        && !lower.starts_with("/users/")
        && !lower.starts_with("c:\\users\\")
        && !lower.contains("c:\\\\users\\\\")
}

pub(crate) fn acceptance_value_is_safe(value: &Value) -> bool {
    match value {
        Value::Object(values) => values.iter().all(|(key, value)| {
            let key = key.to_ascii_lowercase();
            ![
                "token",
                "authorization",
                "password",
                "secret",
                "sessionid",
                "processid",
                "executable",
                "filepath",
                "url",
            ]
            .iter()
            .any(|needle| key.contains(needle))
                && acceptance_value_is_safe(value)
        }),
        Value::Array(values) => values.iter().all(acceptance_value_is_safe),
        Value::String(value) => acceptance_text_is_safe(value),
        _ => true,
    }
}

fn native_log_tail(path: &Path) -> io::Result<String> {
    log_tail(path, 262_144)
}

fn log_tail(path: &Path, limit: u64) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(limit);
    file.seek(SeekFrom::Start(start.saturating_sub(1)))?;
    let mut bytes = Vec::new();
    file.take(limit + u64::from(start > 0))
        .read_to_end(&mut bytes)?;
    let tail = if start > 0 {
        bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(&[][..], |newline| &bytes[newline + 1..])
    } else {
        &bytes
    };
    Ok(String::from_utf8_lossy(tail).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn combined_log_merges_live_and_rotated_sources_and_redacts_details() {
        let directory = tempfile::tempdir().unwrap();
        let service = Arc::new(DiagnosticsService::new(directory.path()).unwrap());
        let worker = service.watch_master_log().unwrap();
        fs::write(
            &service.previous_path,
            "1000 [rpc] core.hello: outcome=ok\n",
        )
        .unwrap();
        fs::write(
            service.directory.join("native-streamer.log"),
            "1970-01-01T00:00:02.000Z connected https://private.example/session\n",
        )
        .unwrap();
        fs::write(
            service.directory.join("qt-native.log"),
            "3000 qt-native first frame\n4000 incomplete",
        )
        .unwrap();
        fs::write(
            service.directory.join("core-process.log"),
            "1970-01-01T00:00:04.500Z artwork: source=steam outcome=http-not-found\n",
        )
        .unwrap();
        drop(worker);

        let exported = service.export().unwrap();
        let log = fs::read_to_string(exported["masterLogPath"].as_str().unwrap()).unwrap();
        let entries = log.lines().skip(1).collect::<Vec<_>>();
        assert_eq!(
            entries,
            [
                "1000 [core] [rpc] core.hello: outcome=ok",
                "2000 [streamer] connected [redacted]",
                "3000 [qt] qt-native first frame",
                "4500 [process] artwork: source=steam outcome=http-not-found",
            ]
        );
    }

    #[test]
    fn master_and_export_keep_complete_rotated_history_and_long_lines() {
        let directory = tempfile::tempdir().unwrap();
        let service = DiagnosticsService::new(directory.path()).unwrap();
        let sources = [
            ("previous.log", "old core"),
            ("current.log", "new core"),
            ("qt-native.log.previous", "old qt"),
            ("qt-native.log", "new qt"),
            ("native-streamer.log.previous", "old streamer"),
            ("native-streamer.previous.log", "legacy streamer"),
            ("native-streamer.log", "new streamer"),
            ("core-process.log.previous", "old process"),
            ("core-process.log", "new process"),
        ];
        let history = "40 retained diagnostic event café 🎮\n".repeat(28_000);
        let long_detail = "packet counters ".repeat(400);
        for (filename, marker) in sources {
            fs::write(
                service.directory.join(filename),
                format!("10 {marker}\n{history}60 café {long_detail}done token=private-value\ncontinued line\n"),
            )
            .unwrap();
        }
        let exported = service.export().unwrap();
        let master = fs::read_to_string(exported["masterLogPath"].as_str().unwrap()).unwrap();
        let text = fs::read_to_string(exported["path"].as_str().unwrap()).unwrap();
        assert_eq!(exported["sizeBytes"].as_u64().unwrap(), text.len() as u64);
        assert!(master.len() > 8 * 1024 * 1024);
        assert!(
            text.ends_with(&master),
            "export must contain the same timeline once"
        );
        for (_, marker) in sources {
            assert_eq!(master.matches(marker).count(), 1);
        }
        assert_eq!(
            master.matches("retained diagnostic event café 🎮").count(),
            9 * 28_000
        );
        assert_eq!(
            master
                .matches(&format!("café {long_detail}done [redacted]"))
                .count(),
            9
        );
        assert_eq!(master.matches("continued line").count(), 9);
        assert!(!text.contains("private-value"));
    }

    #[test]
    fn live_master_picks_up_partial_writes_late_entries_and_rotation() {
        let directory = tempfile::tempdir().unwrap();
        let service = DiagnosticsService::new(directory.path()).unwrap();
        let native = service.directory.join("native-streamer.log");
        fs::write(&native, "header without a timestamp\n1 first\n2 café").unwrap();
        let master = service.refresh_master_log().unwrap();
        assert!(
            fs::read_to_string(&master)
                .unwrap()
                .contains("undated [streamer] header without a timestamp")
        );
        assert!(!fs::read_to_string(&master).unwrap().contains("café"));

        let mut native_log = OpenOptions::new().append(true).open(&native).unwrap();
        native_log.write_all(" 🎮\n3 third\n".as_bytes()).unwrap();
        drop(native_log);
        service.refresh_master_log().unwrap();
        let contents = fs::read_to_string(&master).unwrap();
        assert!(contents.contains("2 [streamer] café 🎮\n3 [streamer] third\n"));
        assert_eq!(contents.matches("1 [streamer] first").count(), 1);

        fs::write(&service.current_path, "2 core arrived late\n").unwrap();
        service.refresh_master_log().unwrap();
        let contents = fs::read_to_string(&master).unwrap();
        assert!(contents.find("core arrived late").unwrap() < contents.find("third").unwrap());

        let previous = service.directory.join("native-streamer.log.previous");
        fs::rename(&native, &previous).unwrap();
        fs::write(
            &native,
            "4 after rotation\nlonger replacement file for the active source\n",
        )
        .unwrap();
        service.refresh_master_log().unwrap();
        let contents = fs::read_to_string(&master).unwrap();
        assert_eq!(contents.matches("1 [streamer] first").count(), 1);
        assert_eq!(contents.matches("4 [streamer] after rotation").count(), 1);
    }

    #[test]
    fn master_rebuilds_when_the_active_source_is_replaced_or_master_is_edited() {
        let directory = tempfile::tempdir().unwrap();
        let service = DiagnosticsService::new(directory.path()).unwrap();
        fs::write(&service.current_path, "1 original\n").unwrap();
        let master = service.refresh_master_log().unwrap();

        fs::write(&service.current_path, "2 longer replacement\n").unwrap();
        service.refresh_master_log().unwrap();
        let contents = fs::read_to_string(&master).unwrap();
        assert!(!contents.contains("original"));
        assert!(contents.contains("2 [core] longer replacement"));

        let modified = fs::metadata(&master).unwrap().modified().unwrap();
        let last_line_start = contents.trim_end_matches('\n').rfind('\n').unwrap() + 1;
        let edited = format!(
            "{}{}",
            &contents[..last_line_start],
            "x".repeat(contents.len() - last_line_start)
        );
        fs::write(&master, edited).unwrap();
        fs::File::options()
            .write(true)
            .open(&master)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        service.refresh_master_log().unwrap();
        assert_eq!(fs::read_to_string(master).unwrap(), contents);
    }

    #[test]
    fn core_disk_entries_preserve_details_beyond_the_ui_summary() {
        let directory = tempfile::tempdir().unwrap();
        let service = DiagnosticsService::new(directory.path()).unwrap();
        service.record(
            "streamer",
            "detail",
            format!("{} trailing-value", "stats ".repeat(300)),
        );
        let master = service.refresh_master_log().unwrap();
        assert!(
            fs::read_to_string(master)
                .unwrap()
                .contains("trailing-value")
        );
        assert!(
            !service.snapshot()["entries"][0]["detail"]
                .as_str()
                .unwrap()
                .contains("trailing-value")
        );
    }

    #[test]
    fn diagnostics_export_keeps_the_complete_structured_runtime_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let service = DiagnosticsService::new(directory.path()).unwrap();
        let runtime = json!({
            "entries": vec!["runtime entry"; 20_000],
            "lastEntry": "final runtime sample",
            "accessToken": "opaque-capture-value",
        });
        let exported = service.export_with_runtime(Some(&runtime)).unwrap();
        let text = fs::read_to_string(exported["path"].as_str().unwrap()).unwrap();
        let (_, section) = text
            .split_once("Structured runtime snapshot\n---------------------------\n")
            .unwrap();
        assert!(section.len() > 200_000);
        let snapshot: Value = serde_json::from_str(section).unwrap();
        assert_eq!(snapshot["entries"], runtime["entries"]);
        assert_eq!(snapshot["lastEntry"], runtime["lastEntry"]);
        assert_eq!(snapshot["accessToken"], "[redacted]");
        assert!(!text.contains("opaque-capture-value"));
    }

    #[test]
    fn diagnostics_rotate_during_a_session_and_replace_the_previous_log() {
        let directory = tempfile::tempdir().unwrap();
        let service = DiagnosticsService::new(directory.path()).unwrap();
        for marker in *b"abc" {
            let mut current = fs::File::create(&service.current_path).unwrap();
            current.set_len(LOG_LIMIT_BYTES).unwrap();
            current.seek(SeekFrom::End(-1)).unwrap();
            current.write_all(&[marker]).unwrap();
            drop(current);

            service.record("test", "rotation", "new entry");

            let previous = fs::read(&service.previous_path).unwrap();
            assert_eq!(previous.len() as u64, LOG_LIMIT_BYTES);
            assert_eq!(previous.last(), Some(&marker));
            let current = fs::read_to_string(&service.current_path).unwrap();
            assert!(current.contains("new entry"));
            assert!((current.len() as u64) < LOG_LIMIT_BYTES);
            assert_eq!(fs::read_dir(&service.directory).unwrap().count(), 2);
        }
    }

    #[test]
    fn diagnostics_startup_retains_a_bounded_tail_of_an_oversized_log() {
        let directory = tempfile::tempdir().unwrap();
        let diagnostics = directory.path().join("diagnostics");
        fs::create_dir_all(&diagnostics).unwrap();
        let mut current = fs::File::create(diagnostics.join("current.log")).unwrap();
        current.set_len(LOG_LIMIT_BYTES * 2).unwrap();
        current.seek(SeekFrom::Start(LOG_LIMIT_BYTES - 1)).unwrap();
        current.write_all("é\n".as_bytes()).unwrap();
        current.seek(SeekFrom::End(-5)).unwrap();
        current.write_all(b"tail\n").unwrap();
        drop(current);

        let service = DiagnosticsService::new(directory.path()).unwrap();

        let previous = fs::read_to_string(&service.previous_path).unwrap();
        assert_eq!(previous.len() as u64, LOG_LIMIT_BYTES - 2);
        assert!(previous.ends_with("tail\n"));
        assert_eq!(service.current_path.metadata().unwrap().len(), 0);
    }

    #[test]
    fn diagnostics_rotation_failure_does_not_grow_the_log() {
        let directory = tempfile::tempdir().unwrap();
        let service = DiagnosticsService::new(directory.path()).unwrap();
        fs::File::create(&service.current_path)
            .unwrap()
            .set_len(LOG_LIMIT_BYTES)
            .unwrap();
        fs::create_dir(&service.previous_path).unwrap();

        service.record("test", "rotation", "still available in memory");

        assert_eq!(
            service.current_path.metadata().unwrap().len(),
            LOG_LIMIT_BYTES
        );
        assert_eq!(service.entries.lock().unwrap().len(), 1);
        fs::remove_dir(&service.previous_path).unwrap();
        service.record("test", "recovered", "disk logging resumed");
        assert!(
            fs::read_to_string(&service.current_path)
                .unwrap()
                .contains("disk logging resumed")
        );
    }

    #[test]
    fn diagnostics_concurrent_writers_rotate_without_losing_entries() {
        let directory = tempfile::tempdir().unwrap();
        let service = DiagnosticsService::new(directory.path()).unwrap();
        fs::File::create(&service.current_path)
            .unwrap()
            .set_len(LOG_LIMIT_BYTES - 1)
            .unwrap();

        std::thread::scope(|scope| {
            for worker in 0..8 {
                let service = &service;
                scope.spawn(move || {
                    for entry in 0..100 {
                        service.record(
                            "test",
                            "concurrent",
                            format!("worker-{worker}-entry-{entry}"),
                        );
                    }
                });
            }
        });

        let current = fs::read_to_string(&service.current_path).unwrap();
        assert_eq!(current.lines().count(), 800);
        for worker in 0..8 {
            for entry in 0..100 {
                assert!(current.contains(&format!("worker-{worker}-entry-{entry}\n")));
            }
        }
        assert!((current.len() as u64) <= LOG_LIMIT_BYTES);
        assert_eq!(
            service.previous_path.metadata().unwrap().len(),
            LOG_LIMIT_BYTES - 1
        );
    }

    #[test]
    fn diagnostics_export_includes_complete_redacted_native_log() {
        let directory = env::temp_dir().join(format!("opennow-native-diagnostics-{}", now_ms()));
        let service = DiagnosticsService::new(&directory).unwrap();
        let path = directory.join("diagnostics/native-streamer.log");
        fs::write(
            &path,
            format!(
                "{}\ndecoder initialization failed token=secret https://example.com\n",
                "x".repeat(300_000)
            ),
        )
        .unwrap();
        let tail = native_log_tail(&path).unwrap();
        assert!(tail.len() < 262_144);
        let exported = service.export().unwrap();
        let text = fs::read_to_string(exported["path"].as_str().unwrap()).unwrap();
        assert!(text.contains(&format!("undated [streamer] {}\n", "x".repeat(300_000))));
        assert!(text.contains("undated [streamer] decoder initialization failed"));
        assert!(!text.contains("secret"));
        assert!(!text.contains("example.com"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn diagnostics_redact_and_export_atomically() {
        let directory = env::temp_dir().join(format!("opennow-diagnostics-{}", now_ms()));
        let service = DiagnosticsService::new(&directory).unwrap();
        service.record(
            "auth",
            "failure",
            "token=abc user@example.com https://example.com /home/alice/file",
        );
        let exported = service.export().unwrap();
        let text = fs::read_to_string(exported["path"].as_str().unwrap()).unwrap();
        assert!(!text.contains("abc"));
        assert!(!text.contains("user@example.com"));
        assert!(!text.contains("example.com"));
        assert!(!text.contains("alice"));
        assert!(text.contains("[redacted]"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn diagnostics_export_embeds_a_redacted_structured_runtime_snapshot() {
        let directory = env::temp_dir().join(format!("opennow-runtime-diagnostics-{}", now_ms()));
        let service = DiagnosticsService::new(&directory).unwrap();
        fs::write(
            directory.join("diagnostics/qt-native.log"),
            "first handshake\nsecond user@example.com\n",
        )
        .unwrap();
        let exported = service
            .export_with_runtime(Some(&json!({
                "kind":"opennow.acceptance",
                "streamer":{"mediaBackend":"ffmpeg","queueDropCount":2},
                "unsafe":"user@example.com /home/alice/recording.mkv C:\\Users\\Alice\\capture.mkv /Users/alice/capture.mkv"
            })))
            .unwrap();
        let text = fs::read_to_string(exported["path"].as_str().unwrap()).unwrap();
        assert_eq!(exported["runtimeSnapshotIncluded"], true);
        assert!(text.contains("Structured runtime snapshot"));
        assert!(text.contains("opennow.acceptance"));
        assert!(text.contains("queueDropCount"));
        assert!(text.contains("undated [qt] first handshake\nundated [qt] second [redacted]\n"));
        assert!(!text.contains("user@example.com"));
        assert!(!text.contains("/home/alice"));
        assert!(!text.contains("Alice"));
        assert!(!text.contains("/Users/alice"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn native_runtime_evidence_allowlists_bounds_and_redacts_probe_results() {
        let capabilities = json!({
            "protocolVersion": 8, "supportsVideoDecode": false, "supportsVideoPresent": "yes",
            "sessionId": "private-session", "accessToken": "private-access",
            "videoBackends": [{
                "backend": "v4l2", "platform": "linux", "available": false,
                "devicePath": "/home/alice/device", "unknown": "private-extra",
                "reason": "HEVC topology probe failed path=/home/alice/private Authorization: Bearer abc123 token=xyz password: hunter2 https://example.com user@example.com",
                "codecs": [{"codec": "h265", "available": false,
                    "reason": "MEDIA_IOC_G_TOPOLOGY failed", "secret": "private-codec"},
                    {"codec": "private-unknown-codec", "available": true}]
            }, {"backend": "private-unknown-backend", "available": true}]
        });
        let evidence = native_runtime_evidence(&capabilities);
        assert_eq!(evidence["supportsVideoDecode"], false);
        assert!(evidence.get("supportsVideoPresent").is_none());
        assert_eq!(evidence["videoBackends"].as_array().unwrap().len(), 1);
        let backend = &evidence["videoBackends"][0];
        assert_eq!(backend["available"], false);
        assert_eq!(
            backend["codecs"],
            json!([{"codec":"h265", "available":false, "reason":"MEDIA_IOC_G_TOPOLOGY failed"}])
        );
        let rendered = evidence.to_string();
        assert!(rendered.contains("HEVC topology probe failed"));
        for sensitive in [
            "private",
            "alice",
            "abc123",
            "xyz",
            "hunter2",
            "example.com",
        ] {
            assert!(
                !rendered.contains(sensitive),
                "{sensitive} leaked: {rendered}"
            );
        }
        let oversized = json!({"protocolVersion": u64::MAX, "videoBackends": vec![json!({
            "backend":"v4l2", "reason":"x".repeat(10000), "codecs":vec![json!({
                "codec":"h265", "available":"true", "reason":"y".repeat(10000)
            }); 100]
        }); 100]});
        let evidence = native_runtime_evidence(&oversized);
        assert!(evidence.get("protocolVersion").is_none());
        let backends = evidence["videoBackends"].as_array().unwrap();
        assert_eq!(backends.len(), 16);
        assert!(backends[0]["reason"].as_str().unwrap().len() <= 483);
        assert_eq!(backends[0]["codecs"].as_array().unwrap().len(), 8);
        assert!(backends[0]["codecs"][0].get("available").is_none());
        assert_eq!(
            native_runtime_evidence(&Value::Null),
            json!({"videoBackends":[]})
        );
        let indexed = native_runtime_evidence(&json!({
            "videoBackends":[],
            "graphicsAdapters":[
                {"name":"NVIDIA GeForce MX110","active":true,"codecs":[],"h265Main10":false,
                    "reason":"no supported hardware decoder profile","luid":"private-luid"},
                {"name":"Intel(R) HD Graphics 620 path=/home/alice/gpu","active":false,
                    "codecs":["h264","h265","private-codec"],"h265Main10":true}
            ]
        }));
        assert!(indexed.get("graphicsAdapters").is_some());
        assert_eq!(indexed["graphicsAdapters"][0]["codecs"], json!([]));
        assert_eq!(
            indexed["graphicsAdapters"][1]["codecs"],
            json!(["h264", "h265"])
        );
        assert_eq!(indexed["graphicsAdapters"][1]["h265Main10"], true);
        let rendered = indexed.to_string();
        assert!(rendered.contains("NVIDIA GeForce MX110"));
        assert!(!rendered.contains("private-luid"));
        assert!(!rendered.contains("alice"));
        assert!(!rendered.contains("private-codec"));
    }

    #[test]
    fn stream_endpoint_evidence_excludes_endpoint_and_credential_values() {
        let descriptor = json!({"usage":"14","appLevelProtocol":6,"protocol":1,"port":48322,
            "ip":"private-host", "resourcePath":"rtsps://user:private-password@private-host:48322/private-path?token=private-token"});
        let evidence = stream_endpoint_evidence(
            &json!({"sessionId":"private-session", "transportMode":"webrtc",
            "signalingUrl":"wss://private-host/nvst/?token=private-token", "connectionInfo":vec![descriptor; 20]}),
        );
        assert_eq!(evidence["connectionCount"], 20);
        assert_eq!(evidence["connections"].as_array().unwrap().len(), 16);
        assert_eq!(evidence["connections"][0]["resourceKind"], "rtsps");
        assert_eq!(evidence["connections"][0]["appLevelProtocol"], 6);
        assert_eq!(evidence["connections"][0]["usage"], 14);
        assert_eq!(evidence["signalingPort"], 443);
        assert!(!evidence.to_string().contains("private"));
        let invalid = stream_endpoint_evidence(&json!({"transportMode":"private-token",
            "connectionInfo":[{"usage":"private-token","port":99999999,"resourcePath":"private-token"}]}));
        assert_eq!(invalid["connections"][0]["port"], Value::Null);
        assert!(!invalid.to_string().contains("private"));
    }

    #[test]
    fn stream_profile_evidence_preserves_only_codec_and_color_fields() {
        let session = json!({
            "sessionId":"private-session", "accessToken":"private-token",
            "negotiatedStreamProfile":{"codec":"H265", "codecSource":"request", "colorQuality":"10bit_420", "enableHdr":true},
            "requestedStreamingFeatures":{"codec":"2", "bitDepth":1, "chromaFormat":0, "token":"private-token"},
            "finalizedStreamingFeatures":{"bitDepth":null, "chromaFormat":1, "password":"private-password"}
        });
        let evidence = stream_profile_evidence(&session);
        assert_eq!(evidence["codec"], "H265");
        assert_eq!(evidence["codecSource"], "request");
        assert_eq!(evidence["colorQuality"], "10bit_420");
        assert_eq!(evidence["enableHdr"], true);
        assert_eq!(
            evidence["requestedStreamingFeatures"],
            json!({"codec":2,"bitDepth":1,"chromaFormat":0})
        );
        assert_eq!(
            evidence["finalizedStreamingFeatures"],
            json!({"bitDepth":null,"chromaFormat":1})
        );
        assert!(!evidence.to_string().contains("private"));
        let invalid = stream_profile_evidence(&json!({
            "negotiatedStreamProfile":{"codec":"private-token", "codecSource":"private-token", "colorQuality":"private-token", "enableHdr":"private-token"},
            "requestedStreamingFeatures":{"codec":"private-token","bitDepth":{},"chromaFormat":["private-token"]}
        }));
        assert_eq!(invalid["codec"], Value::Null);
        assert_eq!(invalid["codecSource"], Value::Null);
        assert_eq!(invalid["colorQuality"], Value::Null);
        assert_eq!(invalid["enableHdr"], Value::Null);
        assert!(!invalid.to_string().contains("private"));
    }

    #[test]
    fn runtime_failure_reasons_redact_bearer_values_and_quoted_credentials() {
        for reason in [
            "probe failed Bearer private-value",
            r#"probe failed {"Authorization": "Bearer private-value"}"#,
            r#"probe failed access_token: "private-value""#,
            r#"probe failed authorization=GFNJWT private-value"#,
            r#"probe failed password="unrelated private-value""#,
            r"probe failed device=C:\Users\Alice\video path=/Users/Alice/video",
        ] {
            let redacted = runtime_failure_reason(reason);
            assert!(redacted.starts_with("probe failed"));
            assert!(!redacted.contains("private-value"));
            assert!(!redacted.contains("Alice"));
        }
        let evidence = native_runtime_evidence(&json!({"videoBackends":[{
            "backend":"software", "platform":"cross-platform", "available":true,
            "codecs":[{"codec":"h265","available":true},{"codec":"hevc","available":true}]
        }]}));
        assert_eq!(evidence["videoBackends"][0]["platform"], "cross-platform");
        assert_eq!(
            evidence["videoBackends"][0]["codecs"],
            json!([{"codec":"h265","available":true}])
        );
    }

    #[test]
    fn trace_redaction_removes_ipv4_addresses_but_keeps_ports_and_fields() {
        let route = "NVST media route local=192.168.1.6 bundlePort=49006 videoPort=49005 bundlePeer=185.136.69.136:5004 videoPeer=185.136.69.136:5004 unifiedSocket=false";
        let redacted = redact_trace(route, usize::MAX);
        assert_eq!(
            redacted,
            "NVST media route local=[redacted] bundlePort=49006 videoPort=49005 bundlePeer=[redacted]:5004 videoPeer=[redacted]:5004 unifiedSocket=false"
        );
        assert!(!redacted.contains("192.168.1.6"));
        assert!(!redacted.contains("185.136.69.136"));
        let udp = "nvst-udp video route peer=185.136.69.136 interface_mtu=1500";
        let redacted = redact_trace(udp, usize::MAX);
        assert_eq!(
            redacted,
            "nvst-udp video route peer=[redacted] interface_mtu=1500"
        );
    }

    #[test]
    fn trace_redaction_leaves_dotted_versions_and_invalid_octets_untouched() {
        let versions = "app=1.0.9 api=1.2.363 mesa=26.3.2";
        assert_eq!(redact_trace(versions, usize::MAX), versions);
        for value in [
            "1.2.3",
            "1.2.3.256",
            "1.2.3.4.5",
            "999.1.1.1",
            "v1.2.3.4",
            "192.168.1.6.1",
        ] {
            assert_eq!(redact_trace(value, usize::MAX), value, "{value}");
        }
    }

    #[test]
    fn diagnostics_export_redacts_ipv4_addresses_in_every_combined_source() {
        let directory = tempfile::tempdir().unwrap();
        let service = DiagnosticsService::new(directory.path()).unwrap();
        let diagnostics = directory.path().join("diagnostics");
        let route = "NVST media route local=192.168.1.6 bundlePort=49006 videoPort=49005 bundlePeer=185.136.69.136:5004 videoPeer=185.136.69.136:5004 unifiedSocket=false";
        let udp = "nvst-udp video route peer=185.136.69.136 interface_mtu=1500";
        fs::write(diagnostics.join("current.log"), format!("{route}\n")).unwrap();
        fs::write(diagnostics.join("qt-native.log"), format!("{udp}\n")).unwrap();
        fs::write(
            diagnostics.join("native-streamer.log"),
            format!("{route}\n{udp}\n"),
        )
        .unwrap();
        fs::write(diagnostics.join("core-process.log"), format!("{udp}\n")).unwrap();
        let exported = service.export().unwrap();
        let text = fs::read_to_string(exported["path"].as_str().unwrap()).unwrap();
        assert!(text.contains(
            "undated [core] NVST media route local=[redacted] bundlePort=49006 videoPort=49005 bundlePeer=[redacted]:5004 videoPeer=[redacted]:5004 unifiedSocket=false"
        ));
        assert!(
            text.contains("undated [qt] nvst-udp video route peer=[redacted] interface_mtu=1500")
        );
        assert!(
            text.contains("undated [streamer] NVST media route local=[redacted] bundlePort=49006")
        );
        assert!(text.contains(
            "undated [streamer] nvst-udp video route peer=[redacted] interface_mtu=1500"
        ));
        assert!(
            text.contains(
                "undated [process] nvst-udp video route peer=[redacted] interface_mtu=1500"
            )
        );
        for address in ["192.168.1.6", "185.136.69.136"] {
            assert!(
                !text.contains(address),
                "{address} leaked into exported log"
            );
        }
    }

    #[test]
    fn diagnostics_export_includes_native_probe_failures_before_stream_start() {
        let directory = env::temp_dir().join(format!("opennow-probe-diagnostics-{}", now_ms()));
        let service = DiagnosticsService::new(&directory).unwrap();
        let streamer = crate::streamer::StreamerService::new();
        let runtime = json!({
            "streamer": streamer.acceptance_snapshot(),
            "nativeRuntime": native_runtime_evidence(&json!({
                "protocolVersion": 8, "supportsVideoDecode": false,
                "videoBackends": [{"backend":"v4l2", "available":false,
                    "reason":"HEVC probe failed", "codecs":[{"codec":"h265", "available":false,
                        "reason":"MEDIA_IOC_G_TOPOLOGY failed"}]}]
            }))
        });
        assert_eq!(runtime["streamer"]["status"], "stopped");
        let exported = service.export_with_runtime(Some(&runtime)).unwrap();
        let text = fs::read_to_string(exported["path"].as_str().unwrap()).unwrap();
        assert!(text.contains("\"nativeRuntime\""));
        assert!(text.contains("\"backend\": \"v4l2\""));
        assert!(text.contains("\"available\": false"));
        assert!(text.contains("MEDIA_IOC_G_TOPOLOGY failed"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn embedded_drop_evidence_preserves_only_bounded_typed_counters() {
        let evidence = embedded_drop_evidence(&json!({
            "embeddedStream": {"drops": {
                "videoDropCount": 7, "audioDiscardedMs": 50.5,
                "audioPacketDropCount": 2, "callbackDropCount": 3,
                "otherQueueDropCount": 1, "token": "must-not-be-exported"
            }},
            "lastSessionReport": {"drops": {
                "videoDropCount": -1, "audioDiscardedMs": "50",
                "audioPacketDropCount": 1.5, "callbackDropCount": 1e100,
                "otherQueueDropCount": null
            }, "sessionId": "must-not-be-exported"}
        }));
        assert_eq!(
            evidence["embeddedStream"]["drops"],
            json!({
                "videoDropCount": 7, "audioDiscardedMs": 50.5,
                "audioPacketDropCount": 2, "callbackDropCount": 3,
                "otherQueueDropCount": 1
            })
        );
        assert_eq!(evidence["lastSessionReport"], json!({"drops": {}}));
        assert_eq!(embedded_drop_evidence(&json!({})), json!({}));
    }

    #[test]
    fn diagnostics_export_retains_embedded_drops_after_native_stop() {
        let directory = env::temp_dir().join(format!("opennow-drop-diagnostics-{}", now_ms()));
        let service = DiagnosticsService::new(&directory).unwrap();
        let runtime = json!({
            "streamer": {"status": "stopped", "queueDropCount": 0},
            "shell": embedded_drop_evidence(&json!({
                "embeddedStream": {"drops": {"videoDropCount": 7, "audioDiscardedMs": 50}},
                "lastSessionReport": {"drops": {"videoDropCount": 7, "audioDiscardedMs": 50}}
            }))
        });
        let exported = service.export_with_runtime(Some(&runtime)).unwrap();
        let text = fs::read_to_string(exported["path"].as_str().unwrap()).unwrap();
        assert!(text.contains("\"videoDropCount\": 7"));
        assert!(text.contains("\"audioDiscardedMs\": 50"));
        assert!(text.contains("\"lastSessionReport\""));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn snapshot_includes_bounded_native_and_qt_handshake_entries() {
        let directory = env::temp_dir().join(format!("opennow-handshake-snapshot-{}", now_ms()));
        let service = DiagnosticsService::new(&directory).unwrap();
        let log = (1..=250)
            .map(|i| format!("{i} qt-native delivered type=ready user@example.com\n"))
            .collect::<String>();
        fs::write(directory.join("diagnostics/qt-native.log"), log).unwrap();
        let snapshot = service.snapshot();
        let entries = snapshot["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 60);
        assert_eq!(entries[0]["atMs"], "250");
        assert!(
            entries[0]["detail"]
                .as_str()
                .unwrap()
                .contains("type=ready")
        );
        assert!(!snapshot.to_string().contains("user@example.com"));
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn live_acceptance_export_is_atomic_machine_readable_and_secret_free() {
        let directory = env::temp_dir().join(format!("opennow-live-acceptance-{}", now_ms()));
        let service = DiagnosticsService::new(&directory).unwrap();
        let manifest = json!({
            "schemaVersion":1,
            "kind":"opennow.live-acceptance",
            "platform":{"os":"linux","cpuArchitecture":"x86_64","windowSystem":"wayland"},
            "stream":{"status":"streaming","firstFrameLatencyMs":1420},
            "media":{"complete":true}
        });
        let exported = service.export_acceptance(&manifest).unwrap();
        let bytes = fs::read(exported["path"].as_str().unwrap()).unwrap();
        let parsed: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed, manifest);
        assert_eq!(exported["redacted"], true);
        assert!(
            service
                .export_acceptance(&json!({
                    "schemaVersion":1,
                    "kind":"opennow.live-acceptance",
                    "sessionId":"secret-session"
                }))
                .is_err()
        );
        assert!(
            service
                .export_acceptance(&json!({
                    "schemaVersion":1,
                    "kind":"opennow.live-acceptance",
                    "message":"/home/alice/private"
                }))
                .is_err()
        );
        let _ = fs::remove_dir_all(directory);
    }
}
