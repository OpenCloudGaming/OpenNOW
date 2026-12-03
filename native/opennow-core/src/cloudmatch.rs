use crate::gfn::{AuthSession, ServiceError};
use crate::proxy::client_for_settings;
use rand::RngCore as _;
use reqwest::blocking::{Client, Response};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, USER_AGENT};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};
use url::Url;

const LCARS_CLIENT_ID: &str = "ec7e38d4-03af-4b58-b131-cfb0495903ab";
const GFN_CLIENT_VERSION: &str = "2.0.87.131";
const DEFAULT_STREAMING_BASE: &str = "https://prod.cloudmatchbeta.nvidiagrid.net/";
const DEFAULT_STUN_SERVER: &str = "stun:s1.stun.gamestream.nvidia.com:19308";
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(12);
const DISCOVERY_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
const NETWORK_TEST_REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const MAXIMUM_NETWORK_TEST_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_DISCOVERY_REGIONS: usize = 32;
const DISCOVERY_CONCURRENCY: usize = 4;
/// Sweep summaries kept until an RPC records them; bounds memory if nothing drains them.
const DISCOVERY_SUMMARY_BACKLOG: usize = 4;
/// Pause before retrying a fast failure, such as a refused or reset connection, so a transient
/// condition can clear. A timed-out request has already waited out its timeout.
const DISCOVERY_RETRY_DELAY: Duration = Duration::from_millis(750);
/// Per-request timeout of the retry, and the budget that must remain after the delay for the
/// retry to run. A region that answers normally replies well within it, and it bounds what a
/// region that keeps timing out adds to a failing sweep.
const DISCOVERY_RETRY_REQUEST_TIMEOUT: Duration = Duration::from_millis(1500);
const MAX_DISCOVERY_LOG_FAILURES: usize = 6;
const MAX_CLEANUP_RECORD_BYTES: usize = 16 * 1024;

fn webrtc_compatibility_enabled(settings: &Value, auth: &AuthSession) -> bool {
    let provider = auth.provider.code.trim();
    let automatic = !auth.provider.idp_id.is_empty()
        && !provider.is_empty()
        && !provider.eq_ignore_ascii_case("NVIDIA");
    match settings["webrtcCompatibilityMode"].as_str() {
        Some("on") => true,
        Some("off") => false,
        Some("auto") => automatic,
        _ => settings["allianceWebrtcCompatibility"] == true,
    }
}

pub(crate) fn allocation_settings(settings: &Value, auth: &AuthSession) -> Value {
    let mut settings = settings.clone();
    let enabled = webrtc_compatibility_enabled(&settings, auth);
    settings["allianceWebrtcCompatibility"] = json!(enabled);
    if enabled {
        let hevc = codec_wire(&setting_string(&settings, "codec", "auto")) == 2;
        settings["codec"] = json!(if hevc { "h265" } else { "h264" });
        settings["colorQuality"] = json!(if hevc
            && matches!(
                settings["colorQuality"].as_str(),
                Some("10bit_420" | "10bit_444")
            ) {
            "10bit_420"
        } else {
            "8bit_420"
        });
        settings["enableHdr"] = json!(false);
        settings["nativeHdrSupported"] = json!(false);
        settings["microphoneMode"] = json!("disabled");
        settings["enableCloudGsync"] = json!(false);
        settings["nativeCloudGsyncMode"] = json!("disabled");
        let (width, height) =
            parse_resolution(&setting_string(&settings, "resolution", "1920x1080"));
        if (!hevc && (width > 1920 || height > 1080)) || width == 0 || height == 0 {
            settings["resolution"] = json!("1920x1080");
        }
        settings["fps"] = json!(
            settings["fps"]
                .as_u64()
                .filter(|fps| *fps > 0)
                .unwrap_or(60)
                .clamp(30, if hevc { 360 } else { 60 })
        );
    }
    settings
}

pub(crate) fn catalog_hdr_settings(settings: &Value, runtime: &Value, variant: &Value) -> Value {
    let mut settings = settings.clone();
    let display_hdr = runtime
        .get("nativeHdrSupported")
        .unwrap_or(&settings["nativeHdrSupported"])
        == true;
    let declares_hdr = variant["features"]
        .as_array()
        .map(|features| features.iter().any(|feature| feature == "hdr"));
    if setting_bool(&settings, "enableHdr", false) && display_hdr && declares_hdr == Some(false) {
        settings["enableHdr"] = json!(false);
        settings["hdrDowngrade"] = json!("game-unsupported");
    }
    settings
}

fn reported_webrtc_session(session: &Value) -> bool {
    session["sessionRequestData"]["secureRTSPSupported"] != true
        && session["sessionRequestData"]["metaData"]
            .as_array()
            .is_some_and(|metadata| {
                metadata
                    .iter()
                    .any(|entry| entry["key"] == "GSStreamerType" && entry["value"] == "WebRTC")
            })
}

fn reported_native_session(session: &Value) -> bool {
    session["sessionRequestData"]["secureRTSPSupported"] == true
        || value_i64(&session["sessionRequestData"]["streamerVersion"]) == Some(14)
}

#[derive(Clone)]
struct ActiveSession {
    session_id: String,
    control_base: String,
    zone: String,
    app_id: String,
    info: Value,
    lowest_queue_position: Option<i64>,
    client: Client,
}

struct SessionConflict {
    owner: (String, String),
    received: Instant,
    sessions: Vec<Value>,
}

struct FreshAllocation {
    info: Value,
    base: Url,
    client: Client,
    headers: HeaderMap,
    owner: (String, String),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UnresolvedAllocation {
    owner: (String, String),
    provider_code: String,
    provider_base: String,
    allocation_base: String,
    device_id: String,
    #[serde(default)]
    session_id: Option<String>,
}

impl UnresolvedAllocation {
    fn valid(&self) -> bool {
        [
            &self.owner.0,
            &self.owner.1,
            &self.provider_base,
            &self.allocation_base,
            &self.device_id,
        ]
        .iter()
        .all(|value| !value.is_empty() && value.len() <= 1024)
            && self.provider_code.len() <= 1024
            && self.session_id.as_deref().is_none_or(valid_session_id)
    }

    fn matches(&self, auth: &AuthSession, device_id: &str) -> bool {
        self.owner.0 == auth.provider.idp_id
            && self.owner.1 == auth.user.user_id
            && self.provider_code == auth.provider.code
            && self.device_id == device_id
            && self.provider_base == crate::gfn::effective_provider_url(&auth.provider)
    }

    fn verified_base(&self, auth: &AuthSession) -> Option<Url> {
        let base = trusted_cloudmatch_base(&self.allocation_base).ok()?;
        if trusted_cloudmatch_base(&self.provider_base).ok().as_ref() == Some(&base) {
            return Some(base);
        }
        // The free-tier queue selector can allocate in a zone omitted from
        // serverInfo. Use the same canonical NVIDIA origin check as creation.
        if auth.provider.idp_id == crate::gfn::DEFAULT_IDP_ID
            && auth.provider.code.eq_ignore_ascii_case("NVIDIA")
            && base
                .host_str()
                .and_then(|host| host.strip_suffix(".cloudmatchbeta.nvidiagrid.net"))
                .and_then(|zone| crate::queue_servers::zone_url(&zone.to_ascii_uppercase()))
                .as_deref()
                == Some(base.as_str())
        {
            return Some(base);
        }
        None
    }
}

struct VerifiedCleanup {
    owner: (String, String),
    info: Value,
    client: Client,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AttachMode {
    Claim,
    Reconcile,
}

pub struct CloudMatchService {
    client: Client,
    active: Mutex<Option<ActiveSession>>,
    discovered: Mutex<HashMap<String, Value>>,
    discovery_summaries: Mutex<Vec<String>>,
    conflict: Mutex<Option<SessionConflict>>,
    allocation_admission: Mutex<()>,
    fresh: Mutex<Option<FreshAllocation>>,
    unresolved: Mutex<Option<UnresolvedAllocation>>,
    verified_cleanup: Mutex<Option<VerifiedCleanup>>,
    cleanup_path: Option<PathBuf>,
    retained_cleanup: Mutex<Option<Value>>,
    webrtc_allocation: Mutex<Option<Value>>,
    #[cfg(test)]
    test_control_base: Option<Url>,
}

pub(crate) struct CreateAdmission<'a> {
    service: &'a CloudMatchService,
    _guard: MutexGuard<'a, ()>,
}

impl CreateAdmission<'_> {
    pub(crate) fn create(
        self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
    ) -> Result<Value, ServiceError> {
        let service = self.service;
        self.create_at(params, settings, auth, device_id, || {
            let client = client_for_settings(&service.client, settings).map_err(invalid)?;
            #[cfg(test)]
            if let Some(base) = &service.test_control_base {
                return Ok((client, base.clone()));
            }
            let requested_base = requested_streaming_base(params, settings, auth)?;
            let base = service.create_base(
                &client,
                &requested_base,
                params,
                settings,
                session_token(auth),
                device_id,
            )?;
            Ok((client, base))
        })
    }

    fn create_at(
        self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
        connection: impl FnOnce() -> Result<(Client, Url), ServiceError>,
    ) -> Result<Value, ServiceError> {
        self.service
            .create_admitted(params, settings, auth, device_id, connection)
    }
}

impl CloudMatchService {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            active: Mutex::new(None),
            discovered: Mutex::new(HashMap::new()),
            discovery_summaries: Mutex::new(Vec::new()),
            conflict: Mutex::new(None),
            allocation_admission: Mutex::new(()),
            fresh: Mutex::new(None),
            unresolved: Mutex::new(None),
            verified_cleanup: Mutex::new(None),
            cleanup_path: None,
            retained_cleanup: Mutex::new(None),
            webrtc_allocation: Mutex::new(None),
            #[cfg(test)]
            test_control_base: None,
        }
    }

    pub fn with_cleanup_path(client: Client, path: PathBuf) -> Self {
        let mut service = Self::new(client);
        if let Ok(file) = std::fs::File::open(path.with_file_name("unresolved-allocation.json"))
            && let Some(record) = read_cleanup_record(file)
            && let Ok(record) = serde_json::from_value::<UnresolvedAllocation>(record)
            && record.valid()
        {
            *service
                .unresolved
                .lock()
                .expect("CloudMatch unresolved state poisoned") = Some(record);
        }
        if let Ok(file) = std::fs::File::open(path.with_file_name("webrtc-session.json"))
            && let Some(record) = read_cleanup_record(file)
            && record["sessionId"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && id.len() <= 256)
            && record["transportMode"] == "webrtc"
            && record["owner"].as_array().is_some_and(|owner| {
                owner.len() == 2
                    && owner.iter().all(|value| {
                        value
                            .as_str()
                            .is_some_and(|value| !value.is_empty() && value.len() <= 256)
                    })
            })
        {
            *service
                .webrtc_allocation
                .lock()
                .expect("WebRTC allocation state poisoned") = Some(record);
        }
        if let Ok(file) = std::fs::File::open(&path)
            && let Some(record) = read_cleanup_record(file)
            && record["sessionId"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
            && record["streamingBaseUrl"]
                .as_str()
                .is_some_and(|base| trusted_cloudmatch_base(base).is_ok())
            && record["owner"].as_array().is_some_and(|owner| {
                owner.len() == 2
                    && owner.iter().all(|part| {
                        part.as_str()
                            .is_some_and(|value| !value.is_empty() && value.len() <= 256)
                    })
            })
        {
            *service
                .retained_cleanup
                .lock()
                .expect("CloudMatch cleanup state poisoned") = Some(record);
        }
        service.cleanup_path = Some(path);
        service
    }

    #[cfg(test)]
    fn create(
        &self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
    ) -> Result<Value, ServiceError> {
        self.admit_create()?
            .create(params, settings, auth, device_id)
    }

    #[cfg(test)]
    fn create_at(
        &self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
        connection: impl FnOnce() -> Result<(Client, Url), ServiceError>,
    ) -> Result<Value, ServiceError> {
        self.admit_create()?
            .create_at(params, settings, auth, device_id, connection)
    }

    pub(crate) fn admit_create(&self) -> Result<CreateAdmission<'_>, ServiceError> {
        let guard = self
            .allocation_admission
            .try_lock()
            .map_err(|_| allocation_in_progress())?;
        crate::requests::check()?;
        if self
            .retained_cleanup
            .try_lock()
            .map_err(|_| allocation_in_progress())?
            .is_some()
        {
            return Err(ServiceError {code:"session_cleanup_pending", message:"A cancelled allocation still needs cleanup. End that session before starting another game.".to_owned()});
        }
        if let Some(allocation) = self
            .fresh
            .try_lock()
            .map_err(|_| allocation_in_progress())?
            .as_ref()
        {
            return Err(ServiceError {
                code: if allocation.info["cleanupPending"] == true { "session_cleanup_pending" } else { "session_update_busy" },
                message: "The previous allocation is awaiting confirmation or cleanup. End that session before starting another game.".to_owned(),
            });
        }
        if let Some(record) = self
            .unresolved
            .try_lock()
            .map_err(|_| allocation_in_progress())?
            .as_ref()
        {
            if self
                .active
                .try_lock()
                .map_err(|_| allocation_in_progress())?
                .as_ref()
                .is_some_and(|active| record.session_id.as_deref() == Some(&active.session_id))
            {
                return Err(allocation_in_progress());
            }
            return Err(ServiceError {
                code: "session_allocation_recovery_required",
                ..unresolved_allocation()
            });
        }
        Ok(CreateAdmission {
            service: self,
            _guard: guard,
        })
    }

    fn create_admitted(
        &self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
        connection: impl FnOnce() -> Result<(Client, Url), ServiceError>,
    ) -> Result<Value, ServiceError> {
        let settings = allocation_settings(settings, auth);
        let settings = &settings;
        let (client, base) = connection()?;
        crate::requests::check()?;
        let app_id = launch_app_id(params)?;
        *self
            .conflict
            .lock()
            .expect("CloudMatch conflict state poisoned") = None;
        let token = session_token(auth);
        let mut session_params = params.clone();
        let network_test = if requests_network_test(params, settings) {
            acquire_network_test_session(&client, &base, token, device_id, params, settings)
        } else {
            json!({"status":"not_requested"})
        };
        match network_test["status"].as_str() {
            Some("measured") => eprintln!(
                "Network test measured path datagram {} bytes in {} probes",
                network_test["measuredDatagramBytes"], network_test["probes"]
            ),
            Some("unmeasured") => eprintln!(
                "Network test confirmed no probe datagram in {} probes",
                network_test["probes"]
            ),
            Some("unavailable") => eprintln!(
                "Network test session unavailable: {}",
                network_test["error"].as_str().unwrap_or_default()
            ),
            _ => {}
        }
        crate::requests::check()?;
        session_params["networkTestSessionId"] = json!(network_test["sessionId"].as_str());
        let mut body = build_create_body(&app_id, &session_params, settings, device_id);
        let mut url = base
            .join("v2/session")
            .map_err(|_| invalid("Invalid CloudMatch session URL"))?;
        crate::language::append_session_preferences(&mut url, settings);
        let mut headers = cloudmatch_headers(token, device_id)?;
        apply_session_client_identity(auth, &mut body, &mut headers);
        let unresolved = UnresolvedAllocation {
            owner: (auth.provider.idp_id.clone(), auth.user.user_id.clone()),
            provider_code: auth.provider.code.clone(),
            provider_base: crate::gfn::effective_provider_url(&auth.provider),
            allocation_base: base.origin().ascii_serialization(),
            device_id: device_id.to_owned(),
            session_id: None,
        };
        if !unresolved.valid() {
            return Err(invalid("Invalid allocation recovery identity"));
        }
        if let Some(path) = &self.cleanup_path {
            save_record(
                &path.with_file_name("unresolved-allocation.json"),
                &unresolved,
            )
            .map_err(|_| ServiceError {
                code: "session_provenance_unavailable",
                message:
                    "The allocation recovery record could not be saved. No session was requested."
                        .into(),
            })?;
        }
        *self
            .unresolved
            .lock()
            .expect("CloudMatch unresolved state poisoned") = Some(unresolved);
        let response = client
            .post(url)
            .headers(headers.clone())
            .json(&body)
            .send()
            .map_err(|_| unresolved_allocation())?;
        let status = response.status();
        let payload = response.json::<Value>();
        if let Ok(payload) = &payload
            && let Some(error) = self.capture_session_conflict(status, payload, &base, auth)
        {
            self.clear_allocation_record(None)?;
            return Err(error);
        }
        let rejected = matches!(status.as_u16(), 400..=499)
            || (status.is_success()
                && payload.as_ref().is_ok_and(|payload| {
                    value_i64(&payload["requestStatus"]["statusCode"]).is_some_and(|code| code != 1)
                        && payload["session"].is_null()
                }));
        if rejected {
            self.clear_allocation_record(None)?;
        }
        let payload =
            validate_cloudmatch_response("Session creation failed", status, payload, false)
                .map_err(|error| {
                    if rejected {
                        error
                    } else {
                        unresolved_allocation()
                    }
                })?;
        let zone = params["zone"]
            .as_str()
            .filter(|value| !value.trim().is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| base.host_str().map(ToOwned::to_owned))
            .unwrap_or_default();
        let mut info = session_info(&payload, &base, &zone, &app_id, device_id)
            .map_err(|_| unresolved_allocation())?;
        if !info["sessionId"].as_str().is_some_and(valid_session_id) {
            return Err(unresolved_allocation());
        }
        info["hdrDowngrade"] = settings["hdrDowngrade"].clone();
        info["catalogAppId"] = json!(params["catalogAppId"].as_str());
        info["transportMode"] = json!(if settings["allianceWebrtcCompatibility"] == true {
            "webrtc"
        } else {
            "nvst"
        });
        select_webrtc_endpoint(&mut info);
        info["keyboardLayout"] = json!(crate::language::session_keyboard_layout(settings));
        if let Some(session_id) = network_test["sessionId"].as_str() {
            info["networkTestSessionId"] = json!(session_id);
        }
        info["networkTest"] = network_test;
        let control_base = info["streamingBaseUrl"]
            .as_str()
            .and_then(|raw| trusted_cloudmatch_base(raw).ok())
            .unwrap_or_else(|| base.clone());
        *self
            .fresh
            .lock()
            .expect("CloudMatch allocation state poisoned") = Some(FreshAllocation {
            info: info.clone(),
            base: control_base,
            client: client.clone(),
            headers,
            owner: (auth.provider.idp_id.clone(), auth.user.user_id.clone()),
        });
        {
            let mut unresolved = self
                .unresolved
                .lock()
                .expect("CloudMatch unresolved state poisoned");
            let record = unresolved.as_mut().ok_or_else(unresolved_allocation)?;
            record.session_id = info["sessionId"].as_str().map(ToOwned::to_owned);
            if let Some(path) = &self.cleanup_path {
                save_record(&path.with_file_name("unresolved-allocation.json"), record)
                    .map_err(|_| unresolved_allocation())?;
            }
        }
        if crate::requests::current().cancelled() {
            self.finish_create(info["sessionId"].as_str().unwrap_or_default(), false)?;
            return Err(cancelled_allocation());
        }
        let mut request_profile = negotiated_profile(
            &body["sessionRequestData"]["clientRequestMonitorSettings"][0],
            &body["sessionRequestData"]["requestedStreamingFeatures"],
        );
        // The request no longer names a codec (the official client resolves it
        // locally and announces it at RTSP time), so only claim request
        // provenance when a codec value is actually present.
        if request_profile["codec"].is_null() {
            request_profile["codecSource"] = json!("unreported");
        } else {
            request_profile["codecSource"] = json!("request");
        }
        if info["transportMode"] == "webrtc" {
            request_profile["codec"] =
                json!(setting_string(settings, "codec", "h264").to_ascii_uppercase());
            request_profile["codecSource"] = json!("request");
            request_profile["enableHdr"] = json!(false);
            request_profile["enableHdrSource"] = json!("request");
        }
        let request_codec = json!({
            "sessionId":info["sessionId"],
            "transportMode":info["transportMode"],
            "negotiatedStreamProfile":request_profile
        });
        preserve_session_profile(&mut info, &request_codec);

        if crate::requests::current().cancelled() {
            self.finish_create(info["sessionId"].as_str().unwrap_or_default(), false)?;
            return Err(cancelled_allocation());
        }
        self.store_active(&mut info, &base, &zone, &app_id, client)?;
        self.remember_webrtc_allocation(&info, auth)?;
        info["phase"] =
            Value::String(session_phase(info["status"].as_i64().unwrap_or_default()).to_owned());
        Ok(json!({"session":info}))
    }

    fn remember_webrtc_allocation(
        &self,
        info: &Value,
        auth: &AuthSession,
    ) -> Result<(), ServiceError> {
        if info["transportMode"] != "webrtc" || info["status"] == 7 {
            return Ok(());
        }
        let record = json!({"sessionId":info["sessionId"],"transportMode":"webrtc",
            "owner":[auth.provider.idp_id, auth.user.user_id],
            "negotiatedStreamProfile":info["negotiatedStreamProfile"]});
        if self
            .webrtc_allocation
            .lock()
            .expect("WebRTC allocation state poisoned")
            .as_ref()
            == Some(&record)
        {
            return Ok(());
        }
        if let Some(path) = &self.cleanup_path {
            let path = path.with_file_name("webrtc-session.json");
            let save = || -> std::io::Result<()> {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let temporary = path.with_extension("tmp");
                std::fs::write(&temporary, serde_json::to_vec(&record)?)?;
                std::fs::rename(temporary, path)
            };
            save().map_err(|_| ServiceError {
                code: "session_provenance_unavailable",
                message:
                    "The WebRTC session is retained, but its resume profile could not be saved."
                        .into(),
            })?;
        }
        *self
            .webrtc_allocation
            .lock()
            .expect("WebRTC allocation state poisoned") = Some(record);
        Ok(())
    }

    fn retained_webrtc_allocation(&self, session_id: &str, auth: &AuthSession) -> Option<Value> {
        self.webrtc_allocation
            .lock()
            .expect("WebRTC allocation state poisoned")
            .as_ref()
            .filter(|record| {
                record["sessionId"] == session_id
                    && record["owner"] == json!([auth.provider.idp_id, auth.user.user_id])
            })
            .cloned()
    }

    pub fn finish_create(
        &self,
        expected_session_id: &str,
        accepted: bool,
    ) -> Result<(), ServiceError> {
        let mut fresh = self
            .fresh
            .lock()
            .expect("CloudMatch allocation state poisoned");
        let Some(allocation) = fresh.as_mut() else {
            if self
                .unresolved
                .lock()
                .expect("CloudMatch unresolved state poisoned")
                .is_some()
            {
                return Err(unresolved_allocation());
            }
            return Ok(());
        };
        let session_id = allocation.info["sessionId"]
            .as_str()
            .ok_or_else(|| upstream("Allocated session has no ID"))?
            .to_owned();
        if session_id != expected_session_id {
            return Ok(());
        }
        if !accepted {
            let url = allocation
                .base
                .join(&format!("v2/session/{session_id}"))
                .map_err(|_| invalid("Invalid allocation cleanup URL"))?;
            #[cfg(test)]
            let url = self.fixture_url(url);
            let result = delete_session(&allocation.client, url, allocation.headers.clone());
            self.clear_active(&session_id);
            if let Err(error) = result {
                allocation.info["cleanupPending"] = json!(true);
                allocation.info["cleanupErrorCode"] = json!(error.code);
                let mut pending = allocation.info.clone();
                pending["cleanupPending"] = json!(true);
                self.discovered
                    .lock()
                    .expect("CloudMatch discovery state poisoned")
                    .insert(session_id.to_owned(), pending);
                let record = json!({"sessionId":session_id,"appId":allocation.info["appId"],
                    "status":allocation.info["status"],"phase":allocation.info["phase"],
                    "streamingBaseUrl":allocation.base.origin().ascii_serialization(),
                    "cleanupPending":true,"cleanupErrorCode":error.code,"owner":allocation.owner});
                *self
                    .retained_cleanup
                    .lock()
                    .expect("CloudMatch cleanup state poisoned") = Some(record.clone());
                if let Some(path) = &self.cleanup_path {
                    let saved = save_record(path, &record);
                    if saved.is_err() {
                        eprintln!("CloudMatch could not persist pending allocation cleanup");
                    }
                }
                return Err(ServiceError {code:"session_cleanup_pending", message:"The cancelled cloud session could not be closed. End it before starting another game.".to_owned()});
            }
            self.discovered
                .lock()
                .expect("CloudMatch discovery state poisoned")
                .remove(&session_id);
            self.clear_cleanup(&session_id)?;
            self.clear_allocation_record(Some(&session_id))?;
        }
        *fresh = None;
        Ok(())
    }

    fn clear_allocation_record(
        &self,
        expected_session_id: Option<&str>,
    ) -> Result<(), ServiceError> {
        let mut unresolved = self
            .unresolved
            .lock()
            .expect("CloudMatch unresolved state poisoned");
        if expected_session_id.is_some_and(|id| {
            unresolved
                .as_ref()
                .is_none_or(|record| record.session_id.as_deref() != Some(id))
        }) {
            return Ok(());
        }
        if let Some(path) = &self.cleanup_path {
            remove_record(&path.with_file_name("unresolved-allocation.json"))
                .map_err(|_| unresolved_allocation())?;
        }
        *unresolved = None;
        Ok(())
    }

    fn check_allocation_owner(
        &self,
        session_id: &str,
        auth: &AuthSession,
    ) -> Result<(), ServiceError> {
        if self
            .unresolved
            .lock()
            .expect("CloudMatch unresolved state poisoned")
            .as_ref()
            .is_some_and(|record| {
                record.session_id.as_deref() == Some(session_id)
                    && record.owner != (auth.provider.idp_id.clone(), auth.user.user_id.clone())
            })
        {
            return Err(unresolved_allocation());
        }
        Ok(())
    }

    fn pending_cleanup(&self, auth: &AuthSession) -> Option<Value> {
        let provider_base =
            trusted_cloudmatch_base(&crate::gfn::effective_provider_url(&auth.provider)).ok()?;
        self.retained_cleanup
            .lock()
            .expect("CloudMatch cleanup state poisoned")
            .as_ref()
            .filter(|record| record["owner"] == json!([auth.provider.idp_id, auth.user.user_id]))
            .map(|record| {
                let mut public = record.clone();
                if !record["streamingBaseUrl"]
                    .as_str()
                    .and_then(|raw| trusted_cloudmatch_base(raw).ok())
                    .is_some_and(|base| {
                        base == provider_base
                            || (auth.provider.code.eq_ignore_ascii_case("NVIDIA")
                                && base.host_str().is_some_and(|host| {
                                    host.ends_with(".cloudmatchbeta.nvidiagrid.net")
                                }))
                    })
                {
                    public["streamingBaseUrl"] = Value::Null;
                    public["cleanupEndpointUnverified"] = json!(true);
                }
                if let Some(object) = public.as_object_mut() {
                    object.remove("owner");
                }
                public
            })
    }

    fn clear_cleanup(&self, session_id: &str) -> Result<(), ServiceError> {
        let mut retained = self
            .retained_cleanup
            .lock()
            .expect("CloudMatch cleanup state poisoned");
        if retained
            .as_ref()
            .is_some_and(|record| record["sessionId"] == session_id)
        {
            if let Some(path) = &self.cleanup_path {
                remove_record(path).map_err(|_| ServiceError {
                    code: "session_cleanup_pending",
                    message: "The completed cleanup record could not be removed. Retry cleanup."
                        .into(),
                })?;
            }
            *retained = None;
        }
        Ok(())
    }

    pub fn poll(
        &self,
        params: &Value,
        auth: &AuthSession,
        device_id: &str,
    ) -> Result<Value, ServiceError> {
        let current = self
            .active
            .lock()
            .expect("CloudMatch state poisoned")
            .clone();
        let client = current
            .as_ref()
            .map(|state| state.client.clone())
            .unwrap_or_else(|| self.client.clone());
        let session_id = params["sessionId"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| current.as_ref().map(|state| state.session_id.clone()))
            .ok_or_else(|| invalid("session.poll requires sessionId"))?;
        self.check_allocation_owner(&session_id, auth)?;
        let control_base = current
            .as_ref()
            .map(|state| state.control_base.clone())
            .ok_or_else(|| invalid("No active session control endpoint"))?;
        let base = trusted_cloudmatch_base(&control_base)?;
        let token = session_token(auth);
        let headers = cloudmatch_headers(token, device_id)?;
        let payload = match self.get_session(&client, &base, &session_id, &headers) {
            Ok(payload) => payload,
            Err(error) if error.code == "session_not_found" => {
                self.complete_stop(&session_id)?;
                return Ok(json!({"session":null,"termination":{
                    "source":"cloudmatch-http","httpStatus":404,
                    "sessionId":session_id,"resumable":false
                }}));
            }
            Err(error) => return Err(error),
        };
        if payload["session"]["sessionId"] != session_id {
            return Err(upstream("CloudMatch returned a different session ID"));
        }
        let zone = current
            .as_ref()
            .map(|state| state.zone.clone())
            .unwrap_or_default();
        let app_id = current
            .as_ref()
            .map(|state| state.app_id.clone())
            .unwrap_or_default();
        let mut info = session_info(&payload, &base, &zone, &app_id, device_id)?;
        if info["status"] == 7 {
            self.clear_allocation_record(Some(&session_id))?;
        }
        if let Some(current) = &current {
            preserve_session_profile(&mut info, &current.info);
        }
        info["phase"] =
            Value::String(session_phase(info["status"].as_i64().unwrap_or_default()).to_owned());
        if current
            .as_ref()
            .is_some_and(|state| state.info["resumePending"] == true)
        {
            mark_resume_progress(&mut info);
        }
        self.store_active(&mut info, &base, &zone, &app_id, client)?;
        self.remember_webrtc_allocation(&info, auth)?;
        Ok(json!({"session":info}))
    }

    pub fn stop(
        &self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
    ) -> Result<Value, ServiceError> {
        let current = self
            .active
            .lock()
            .expect("CloudMatch state poisoned")
            .clone()
            .filter(|state| {
                params["sessionId"]
                    .as_str()
                    .is_none_or(|id| id == state.session_id)
            });
        let session_id = params["sessionId"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| current.as_ref().map(|state| state.session_id.clone()));
        let Some(session_id) = session_id else {
            return Ok(json!({"session":null,"stopped":false}));
        };
        self.check_allocation_owner(&session_id, auth)?;
        let pending_cleanup = self
            .retained_cleanup
            .lock()
            .expect("CloudMatch cleanup state poisoned")
            .as_ref()
            .filter(|record| record["sessionId"] == session_id)
            .cloned();
        if let Some(record) = pending_cleanup {
            let verified = self
                .verified_cleanup
                .lock()
                .expect("CloudMatch cleanup verification poisoned");
            let verified = verified.as_ref().filter(|verified| {
                verified.owner == (auth.provider.idp_id.clone(), auth.user.user_id.clone())
                    && record["owner"] == json!(verified.owner)
                    && verified.info["sessionId"] == session_id
                    && valid_session_id(&session_id)
            }).ok_or_else(|| ServiceError {
                code: "session_cleanup_pending",
                message: "Rediscover the pending session with its original account before retrying cleanup.".into(),
            })?;
            let mut base = claim_lookup_base(
                Some(&verified.info),
                &trusted_cloudmatch_base(
                    verified.info["streamingBaseUrl"]
                        .as_str()
                        .unwrap_or_default(),
                )?,
            );
            let headers = cloudmatch_headers(session_token(auth), device_id)?;
            let zone_base = trusted_cloudmatch_base(
                verified.info["streamingBaseUrl"]
                    .as_str()
                    .unwrap_or_default(),
            )?;
            let payload = self
                .get_session(&verified.client, &base, &session_id, &headers)
                .or_else(|error| {
                    if base == zone_base
                        || matches!(error.code, "authentication_required" | "http_unauthorized")
                    {
                        return Err(error);
                    }
                    let payload =
                        self.get_session(&verified.client, &zone_base, &session_id, &headers)?;
                    base = zone_base.clone();
                    Ok(payload)
                });
            match payload {
                Err(error) if error.code == "session_not_found" => {
                    return self.complete_stop(&session_id);
                }
                result => {
                    let payload = result?;
                    if payload["session"]["sessionId"] != session_id {
                        return Err(upstream("CloudMatch returned a different session ID"));
                    }
                    let info = session_info(&payload, &base, "", "", device_id)?;
                    let base = trusted_cloudmatch_base(
                        info["streamingBaseUrl"].as_str().unwrap_or_default(),
                    )?;
                    let url = base
                        .join(&format!("v2/session/{session_id}"))
                        .map_err(|_| invalid("Invalid CloudMatch stop URL"))?;
                    #[cfg(test)]
                    let url = self.fixture_url(url);
                    return self.stop_at(&session_id, &verified.client, url, headers);
                }
            }
        }
        let client = current
            .as_ref()
            .map(|state| state.client.clone())
            .or_else(|| {
                self.fresh
                    .lock()
                    .expect("CloudMatch allocation state poisoned")
                    .as_ref()
                    .filter(|allocation| allocation.info["sessionId"] == session_id)
                    .map(|allocation| allocation.client.clone())
            })
            .map(Ok)
            .unwrap_or_else(|| client_for_settings(&self.client, settings).map_err(invalid))?;
        let discovered = self
            .discovered
            .lock()
            .expect("CloudMatch discovery state poisoned")
            .get(&session_id)
            .cloned();
        let base_value = current
            .as_ref()
            .map(|state| state.control_base.clone())
            .or_else(|| {
                discovered
                    .as_ref()
                    .and_then(|session| session["serverIp"].as_str())
                    .and_then(|host| trusted_learned_server_base(host).ok())
                    .map(|base| base.origin().ascii_serialization())
            })
            .or_else(|| {
                discovered
                    .as_ref()
                    .and_then(|session| session["streamingBaseUrl"].as_str())
                    .map(ToOwned::to_owned)
            })
            .ok_or_else(|| invalid("No active session control endpoint"))?;
        let base = trusted_cloudmatch_base(&base_value)?;
        let url = base
            .join(&format!("v2/session/{session_id}"))
            .map_err(|_| invalid("Invalid CloudMatch stop URL"))?;
        #[cfg(test)]
        let url = self
            .test_control_base
            .as_ref()
            .map_or(Ok(url), |base| {
                base.join(&format!("v2/session/{session_id}"))
            })
            .map_err(|_| invalid("Invalid test stop URL"))?;
        self.stop_at(
            &session_id,
            &client,
            url,
            cloudmatch_headers(session_token(auth), device_id)?,
        )
    }

    fn stop_at(
        &self,
        session_id: &str,
        client: &Client,
        url: Url,
        headers: HeaderMap,
    ) -> Result<Value, ServiceError> {
        let response = client
            .delete(url)
            .headers(headers)
            .send()
            .map_err(|error| network("Session stop failed", error))?;
        validate_delete_response("Session stop failed", response)?;
        self.complete_stop(session_id)
    }

    pub(crate) fn acknowledge_native_session_end(
        &self,
        session_id: &str,
    ) -> Result<(), ServiceError> {
        self.complete_stop(session_id).map(|_| ())
    }

    fn complete_stop(&self, session_id: &str) -> Result<Value, ServiceError> {
        self.clear_cleanup(session_id)?;
        self.clear_allocation_record(Some(session_id))?;
        self.clear_active(session_id);
        let mut fresh = self
            .fresh
            .lock()
            .expect("CloudMatch allocation state poisoned");
        if fresh
            .as_ref()
            .is_some_and(|allocation| allocation.info["sessionId"] == session_id)
        {
            *fresh = None;
        }
        drop(fresh);
        self.discovered
            .lock()
            .expect("CloudMatch discovery state poisoned")
            .remove(session_id);
        if let Some(conflict) = self
            .conflict
            .lock()
            .expect("CloudMatch conflict state poisoned")
            .as_mut()
        {
            conflict
                .sessions
                .retain(|session| session["sessionId"] != session_id);
        }
        Ok(json!({"session":self.active()["session"],"stopped":true,"sessionId":session_id}))
    }

    pub fn active(&self) -> Value {
        let state = self.active.lock().expect("CloudMatch state poisoned");
        json!({"session":state.as_ref().map(|session| session.info.clone())})
    }

    pub(crate) fn discovered_session(&self, session_id: &str) -> Option<Value> {
        self.discovered
            .lock()
            .expect("CloudMatch discovery state poisoned")
            .get(session_id)
            .cloned()
    }

    pub(crate) fn cleanup_session(&self, auth: &AuthSession, session_id: &str) -> Option<Value> {
        self.pending_cleanup(auth)
            .filter(|session| session["sessionId"] == session_id)
    }

    #[cfg(test)]
    pub(crate) fn seed_owned_session(&self, mut info: Value) {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        self.store_active(&mut info, &base, "", "fixture", self.client.clone())
            .unwrap();
    }

    #[cfg(test)]
    pub(crate) fn set_test_control_base(&mut self, base: Url) {
        self.test_control_base = Some(base);
    }

    #[cfg(test)]
    pub(crate) fn seed_discovered_sessions(&self, sessions: &[Value]) {
        self.store_discovered(sessions);
    }

    #[cfg(test)]
    fn fixture_url(&self, url: Url) -> Url {
        self.test_control_base.as_ref().map_or_else(
            || url.clone(),
            |base| {
                let mut fixture = base.join(url.path()).expect("valid fixture URL");
                fixture.set_query(url.query());
                fixture
            },
        )
    }

    fn capture_session_conflict(
        &self,
        status: reqwest::StatusCode,
        payload: &Value,
        base: &Url,
        auth: &AuthSession,
    ) -> Option<ServiceError> {
        if status == reqwest::StatusCode::UNAUTHORIZED || !is_session_conflict(payload) {
            return None;
        }
        let sessions = payload["otherUserSessions"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(payload.get("session"))
            .filter_map(|session| remote_session_info(session, base))
            .filter(|session| value_i64(&session["appId"]).is_some_and(|id| id > 0))
            .filter(|session| {
                session["serverIp"]
                    .as_str()
                    .is_some_and(|host| trusted_learned_server_base(host).is_ok())
            })
            .take(32)
            .collect();
        *self
            .conflict
            .lock()
            .expect("CloudMatch conflict state poisoned") = Some(SessionConflict {
            owner: (auth.provider.idp_id.clone(), auth.user.user_id.clone()),
            received: Instant::now(),
            sessions,
        });
        Some(ServiceError {
            code: "session_conflict",
            message: "A GeForce NOW session is already active. Resume it or end it before starting another game.".to_owned(),
        })
    }

    fn take_conflict_sessions(&self, auth: &AuthSession) -> Option<Vec<Value>> {
        self.conflict
            .lock()
            .expect("CloudMatch conflict state poisoned")
            .take()
            .filter(|conflict| {
                conflict.owner == (auth.provider.idp_id.clone(), auth.user.user_id.clone())
                    && conflict.received.elapsed() < Duration::from_secs(30)
                    && !conflict.sessions.is_empty()
            })
            .map(|conflict| conflict.sessions)
    }

    pub fn remote_sessions(
        &self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
    ) -> Result<Value, ServiceError> {
        let _admission = self
            .allocation_admission
            .try_lock()
            .map_err(|_| allocation_in_progress())?;
        let client = client_for_settings(&self.client, settings).map_err(invalid)?;
        crate::requests::check()?;
        if let Some(sessions) = self.take_conflict_sessions(auth) {
            self.store_discovered(&sessions);
            return Ok(json!({"sessions":sessions}));
        }
        let deadline = Instant::now() + DISCOVERY_TIMEOUT;
        let current = self
            .active
            .lock()
            .expect("CloudMatch state poisoned")
            .clone();
        let recovery_region = current
            .as_ref()
            .filter(|state| params["sessionId"].as_str() == Some(state.session_id.as_str()))
            .and_then(|state| {
                trusted_cloudmatch_base(&state.control_base)
                    .ok()
                    .or_else(|| trusted_cloudmatch_base(&format!("https://{}", state.zone)).ok())
            });
        let requested =
            recovery_region.map_or_else(|| requested_streaming_base(params, settings, auth), Ok)?;
        let headers = cloudmatch_headers(session_token(auth), device_id)?;
        let unresolved = self
            .unresolved
            .lock()
            .expect("CloudMatch unresolved state poisoned")
            .clone()
            .filter(|record| record.matches(auth, device_id));
        // The region of an unresolved allocation is checked even when serverInfo omits it.
        let mut regions = vec![("selected".to_owned(), requested.clone())];
        if let Some(base) = unresolved
            .as_ref()
            .and_then(|record| record.verified_base(auth))
            .filter(|base| *base != requested)
        {
            regions.push(("unresolved".to_owned(), base));
        }
        let server_info_url = requested
            .join("v2/serverInfo")
            .map_err(|_| invalid("Invalid server-info URL"))?;
        #[cfg(test)]
        let server_info_url = self.fixture_url(server_info_url);
        let mut log = DiscoveryLog::default();
        let sweep = self.discover_remote_sessions(
            &client,
            &headers,
            regions,
            server_info_url,
            deadline,
            &mut log,
        );
        self.push_discovery_summary(log.summary());
        let DiscoverySweep {
            mut sessions,
            complete,
            bases,
        } = sweep?;
        let owner = (auth.provider.idp_id.clone(), auth.user.user_id.clone());
        if let Some(record) = unresolved
            && complete
            && record.session_id.as_ref().map_or_else(
                || sessions.is_empty(),
                |id| !sessions.iter().any(|session| session["sessionId"] == *id),
            )
            && bases
                .iter()
                .any(|base| base.origin().ascii_serialization() == record.allocation_base)
        {
            if let Some(id) = record.session_id.as_deref() {
                self.complete_stop(id)?;
            } else {
                self.clear_allocation_record(None)?;
            }
        }
        let pending = self
            .retained_cleanup
            .lock()
            .expect("CloudMatch cleanup state poisoned")
            .clone();
        *self
            .verified_cleanup
            .lock()
            .expect("CloudMatch cleanup verification poisoned") = None;
        if let Some(record) = pending
            && record["owner"] == json!(owner)
            && let Some(id) = record["sessionId"]
                .as_str()
                .filter(|id| valid_session_id(id))
        {
            if let Some(info) = sessions.iter().find(|info| info["sessionId"] == id) {
                *self
                    .verified_cleanup
                    .lock()
                    .expect("CloudMatch cleanup verification poisoned") = Some(VerifiedCleanup {
                    owner,
                    info: info.clone(),
                    client: client.clone(),
                });
            } else if complete {
                self.complete_stop(id)?;
            }
        }
        if let Some(pending) = self.pending_cleanup(auth)
            && !sessions
                .iter()
                .any(|session| session["sessionId"] == pending["sessionId"])
        {
            sessions.push(pending);
        }
        self.store_discovered(&sessions);
        Ok(json!({"sessions":sessions}))
    }

    fn store_discovered(&self, sessions: &[Value]) {
        let mut discovered = self
            .discovered
            .lock()
            .expect("CloudMatch discovery state poisoned");
        discovered.clear();
        for session in sessions {
            if let Some(session_id) = session["sessionId"].as_str() {
                discovered.insert(session_id.to_owned(), session.clone());
            }
        }
    }

    /// Queues one sweep's diagnostics summary. Every sweep keeps its own line, including the
    /// first sweep of a token-renewal retry; only the oldest lines beyond the bound are dropped.
    fn push_discovery_summary(&self, summary: String) {
        let mut summaries = self
            .discovery_summaries
            .lock()
            .expect("CloudMatch discovery state poisoned");
        if summaries.len() >= DISCOVERY_SUMMARY_BACKLOG {
            summaries.remove(0);
        }
        summaries.push(summary);
    }

    /// Returns the diagnostics summaries of the discovery sweeps since the last call, oldest
    /// first.
    pub(crate) fn take_discovery_summaries(&self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .discovery_summaries
                .lock()
                .expect("CloudMatch discovery state poisoned"),
        )
    }

    fn discover_remote_sessions(
        &self,
        client: &Client,
        headers: &HeaderMap,
        mut regions: Vec<(String, Url)>,
        server_info_url: Url,
        deadline: Instant,
        log: &mut DiscoveryLog,
    ) -> Result<DiscoverySweep, ServiceError> {
        let mut server_info = fetch_server_info(
            client,
            server_info_url.clone(),
            headers,
            DISCOVERY_REQUEST_TIMEOUT,
        );
        log.server_info.push(attempt_outcome(&server_info));
        if let Err((_, kind)) = &server_info
            && kind.is_transient()
            && has_retry_budget(deadline, retry_delay([*kind]))
        {
            crate::requests::current().sleep(retry_delay([*kind]))?;
            let timeout = deadline
                .saturating_duration_since(Instant::now())
                .min(DISCOVERY_RETRY_REQUEST_TIMEOUT);
            server_info = fetch_server_info(client, server_info_url, headers, timeout);
            log.server_info.push(attempt_outcome(&server_info));
        }
        let server_info = server_info.map_err(|(error, _)| error);
        if let Err(error) = &server_info
            && is_auth_failure(error)
        {
            return Err(error.clone());
        }
        if let Ok(payload) = &server_info {
            for (name, base) in regional_bases(payload) {
                match regions.iter_mut().find(|(_, known)| known == &base) {
                    Some(region) => region.0 = name,
                    None => regions.push((name, base)),
                }
            }
        }
        let incomplete = server_info.is_err() || regions.len() > MAX_DISCOVERY_REGIONS;
        regions.truncate(MAX_DISCOVERY_REGIONS);
        let (names, bases): (Vec<_>, Vec<_>) = regions.into_iter().unzip();
        log.attempts = Mutex::new(vec![Vec::new(); names.len()]);
        log.regions = names;
        let log = &*log;
        let (sessions, complete) =
            discover_sessions_with_status(&bases, deadline, incomplete, |base, timeout| {
                let url = base.join("v2/session").map_err(|_| {
                    (
                        invalid("Invalid active-session URL"),
                        FailureKind::Unchecked,
                    )
                })?;
                #[cfg(test)]
                let url = self.fixture_url(url);
                let result = fetch_region_sessions(client, url, headers, base, timeout);
                if let Some(index) = bases.iter().position(|known| known == base) {
                    log.record(index, attempt_outcome(&result));
                }
                result
            })?;
        Ok(DiscoverySweep {
            sessions,
            complete,
            bases,
        })
    }

    pub fn claim(
        &self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
    ) -> Result<Value, ServiceError> {
        self.attach(params, settings, auth, device_id, AttachMode::Claim, || {
            crate::requests::check()
        })
    }

    pub(crate) fn reconcile(
        &self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
        check: impl Fn() -> Result<(), ServiceError>,
    ) -> Result<Value, ServiceError> {
        self.attach(
            params,
            settings,
            auth,
            device_id,
            AttachMode::Reconcile,
            check,
        )
    }

    fn attach(
        &self,
        params: &Value,
        settings: &Value,
        auth: &AuthSession,
        device_id: &str,
        mode: AttachMode,
        check: impl Fn() -> Result<(), ServiceError>,
    ) -> Result<Value, ServiceError> {
        let client = client_for_settings(&self.client, settings).map_err(invalid)?;
        let session_id = params["sessionId"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| invalid("session.claim requires sessionId"))?;
        self.check_allocation_owner(session_id, auth)?;
        let requested = requested_streaming_base(params, settings, auth)?;
        let headers = cloudmatch_headers(session_token(auth), device_id)?;
        let discovered = self
            .discovered
            .lock()
            .expect("CloudMatch discovery state poisoned")
            .get(session_id)
            .cloned();
        let zone_base = discovered
            .as_ref()
            .and_then(|session| session["streamingBaseUrl"].as_str())
            .or_else(|| params["streamingBaseUrl"].as_str())
            .map(trusted_cloudmatch_base)
            .transpose()?
            .unwrap_or(requested);
        let mut initial_base = claim_lookup_base(discovered.as_ref(), &zone_base);
        let initial_payload = self
            .get_session(&client, &initial_base, session_id, &headers)
            .or_else(|error| {
                if initial_base == zone_base
                    || matches!(error.code, "authentication_required" | "http_unauthorized")
                {
                    Err(error)
                } else {
                    let payload = self.get_session(&client, &zone_base, session_id, &headers)?;
                    initial_base = zone_base.clone();
                    Ok(payload)
                }
            });
        let initial_payload = match initial_payload {
            Err(error) if mode == AttachMode::Reconcile && error.code == "session_not_found" => {
                check()?;
                return Ok(json!({"session":null,"termination":{
                    "source":"cloudmatch-http","httpStatus":404,
                    "sessionId":session_id,"resumable":false
                }}));
            }
            result => result?,
        };
        crate::requests::check()?;
        check()?;
        let session = &initial_payload["session"];
        if session["sessionId"] != session_id {
            return Err(upstream("CloudMatch returned a different session ID"));
        }
        let retained_webrtc = self.retained_webrtc_allocation(session_id, auth);
        if retained_webrtc.is_some() && reported_native_session(session) {
            return Err(ServiceError {
                code: "session_transport_mismatch",
                message: "The saved WebRTC session now reports a native allocation. The session has been retained without changing its transport.".into(),
            });
        }
        let webrtc = reported_webrtc_session(session) || retained_webrtc.is_some();
        if webrtc && retained_webrtc.is_none() && !webrtc_compatibility_enabled(settings, auth) {
            return Err(ServiceError {
                code: "session_transport_not_enabled",
                message: "This is a WebRTC session. Enable WebRTC compatibility before attaching; the cloud session has been retained.".into(),
            });
        }
        let initial_status = value_i64(&session["status"]).unwrap_or_default();
        let learned_server = first_string(&session["sessionControlInfo"]["ip"]);
        let control_base = learned_server
            .as_deref()
            .and_then(|server| trusted_learned_server_base(server).ok())
            .unwrap_or(initial_base);

        let app_id = first_string(&session["sessionRequestData"]["appId"])
            .or_else(|| first_string(&params["appId"]))
            .unwrap_or_else(|| "0".to_owned());
        if initial_status == 7 {
            check()?;
            self.complete_stop(session_id)?;
            let info = session_info(&initial_payload, &control_base, "", &app_id, device_id)?;
            return Ok(json!({"session":info}));
        }
        if mode == AttachMode::Reconcile {
            session_requires_resume(initial_status)?;
            let zone = zone_base.host_str().unwrap_or_default();
            let mut info = session_info(&initial_payload, &control_base, zone, &app_id, device_id)?;
            if let Some(retained) = &retained_webrtc {
                preserve_session_profile(&mut info, retained);
            }
            check()?;
            self.remember_webrtc_allocation(&info, auth)?;
            crate::requests::check()?;
            self.store_active(&mut info, &control_base, zone, &app_id, client)?;
            return Ok(json!({"session":info}));
        }
        let mut layout_applied = false;
        if session_requires_resume(initial_status)? {
            let mut url = control_base
                .join(&format!("v2/session/{session_id}"))
                .map_err(|_| invalid("Invalid CloudMatch claim URL"))?;
            crate::language::append_session_preferences(&mut url, settings);
            let mut resume_session = session.clone();
            if webrtc {
                resume_session["transportMode"] = json!("webrtc");
            }
            if let Some(active) = self
                .active
                .lock()
                .expect("CloudMatch state poisoned")
                .as_ref()
                && active.session_id == session_id
            {
                resume_session["transportMode"] = active.info["transportMode"].clone();
            }
            let mut body = build_resume_body(&app_id, &resume_session, settings, device_id);
            let mut resume_headers = headers.clone();
            apply_session_client_identity(auth, &mut body, &mut resume_headers);
            #[cfg(test)]
            let url = self.fixture_url(url);
            crate::requests::check()?;
            check()?;
            let response = client
                .put(url)
                .headers(resume_headers)
                .json(&body)
                .send()
                .map_err(|error| network("Session claim failed", error))?;
            let payload = read_cloudmatch_response("Session claim failed", response, true)?;
            layout_applied = !is_session_not_paused(&payload);
            eprintln!(
                "CloudMatch RESUME response received; awaiting fresh ready status and stream endpoints"
            );
        }

        let zone = zone_base.host_str().unwrap_or_default();
        // Do not treat the pre-claim status or PUT acknowledgement as readiness.
        // Qt schedules cancellable session.poll requests until the fresh GET
        // reports status 2/3 with native endpoints. No long blocking RPC loop.
        let mut info = session_info(&initial_payload, &control_base, zone, &app_id, device_id)?;
        if let Some(retained) = &retained_webrtc {
            preserve_session_profile(&mut info, retained);
        }
        if layout_applied {
            info["keyboardLayout"] = json!(crate::language::session_keyboard_layout(settings));
        }
        if webrtc && params["signalingReconnect"] == true {
            info["signalingReconnect"] = json!(true);
        }
        info["resumePending"] = json!(true);
        info["phase"] = json!("resuming");
        self.remember_webrtc_allocation(&info, auth)?;
        crate::requests::check()?;
        check()?;
        self.store_active(&mut info, &control_base, zone, &app_id, client)?;
        Ok(json!({"session":info}))
    }

    pub fn report_ad(
        &self,
        params: &Value,
        auth: &AuthSession,
        device_id: &str,
    ) -> Result<Value, ServiceError> {
        let current = self
            .active
            .lock()
            .expect("CloudMatch state poisoned")
            .clone();
        let client = current
            .as_ref()
            .map(|state| state.client.clone())
            .unwrap_or_else(|| self.client.clone());
        let session_id = params["sessionId"]
            .as_str()
            .map(ToOwned::to_owned)
            .or_else(|| current.as_ref().map(|session| session.session_id.clone()))
            .ok_or_else(|| invalid("session.ad.report requires sessionId"))?;
        let action = match params["action"].as_str() {
            Some("start") => 1,
            Some("pause") => 2,
            Some("resume") => 3,
            Some("finish") => 4,
            Some("cancel") => 5,
            _ => return Err(invalid("Unknown session ad action")),
        };
        let ad_id = params["adId"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| invalid("session.ad.report requires adId"))?;
        let base = current
            .as_ref()
            .and_then(|session| trusted_cloudmatch_base(&session.control_base).ok())
            .ok_or_else(|| invalid("No active session control endpoint"))?;
        let url = base
            .join(&format!("v2/session/{session_id}"))
            .map_err(|_| invalid("Invalid session ad update URL"))?;
        #[cfg(test)]
        let url = self.fixture_url(url);
        let mut update = json!({
            "adId": ad_id,
            "adAction": action,
            "clientTimestamp": params["clientTimestamp"].as_i64().unwrap_or_else(unix_seconds)
        });
        for key in ["watchedTimeInMs", "pausedTimeInMs"] {
            if let Some(value) = params[key].as_i64() {
                update[key] = json!(value.max(0));
            }
        }
        if let Some(reason) = params["cancelReason"].as_str() {
            update["cancelReason"] = json!(reason);
        }
        let response = client
            .put(url)
            .headers(cloudmatch_headers(session_token(auth), device_id)?)
            .json(&json!({"action":6,"adUpdates":[update]}))
            .send()
            .map_err(|error| network("Session ad update failed", error))?;
        let payload = read_cloudmatch_response("Session ad update failed", response, false)?;
        let app_id = current
            .as_ref()
            .map(|session| session.app_id.as_str())
            .unwrap_or("0");
        let zone = current
            .as_ref()
            .map(|session| session.zone.as_str())
            .unwrap_or("");
        let mut info = session_info(&payload, &base, zone, app_id, device_id)?;
        info["phase"] =
            Value::String(session_phase(info["status"].as_i64().unwrap_or_default()).to_owned());
        self.store_active(&mut info, &base, zone, app_id, client)?;
        Ok(json!({"session":info}))
    }

    fn store_active(
        &self,
        info: &mut Value,
        fallback_base: &Url,
        zone: &str,
        app_id: &str,
        client: Client,
    ) -> Result<(), ServiceError> {
        let session_id = info["sessionId"]
            .as_str()
            .ok_or_else(|| upstream("Session result did not include an ID"))?
            .to_owned();
        let mut active = self.active.lock().expect("CloudMatch state poisoned");
        if info["status"] == 7 {
            if active
                .as_ref()
                .is_some_and(|state| state.session_id == session_id)
            {
                *active = None;
            }
            return Ok(());
        }
        let mut lowest_queue_position = None;
        if let Some(previous) = active.as_ref() {
            preserve_session_profile(info, &previous.info);
            if previous.session_id == session_id {
                if info["keyboardLayout"].is_null() {
                    info["keyboardLayout"] = previous.info["keyboardLayout"].clone();
                }
                lowest_queue_position = previous.lowest_queue_position;
            }
        }
        if let Some(position) = info["queuePosition"].as_i64() {
            let shown = lowest_queue_position.map_or(position, |lowest| lowest.min(position));
            info["queuePosition"] = json!(shown);
            lowest_queue_position = Some(shown);
        }
        *active = Some(ActiveSession {
            session_id,
            control_base: info["streamingBaseUrl"]
                .as_str()
                .unwrap_or_else(|| fallback_base.as_str())
                .to_owned(),
            zone: zone.to_owned(),
            app_id: app_id.to_owned(),
            info: info.clone(),
            lowest_queue_position,
            client,
        });
        Ok(())
    }

    pub(crate) fn clear_active(&self, session_id: &str) {
        let mut active = self.active.lock().expect("CloudMatch state poisoned");
        if active
            .as_ref()
            .is_some_and(|state| state.session_id == session_id)
        {
            *active = None;
        }
    }

    fn get_session(
        &self,
        client: &Client,
        base: &Url,
        session_id: &str,
        headers: &HeaderMap,
    ) -> Result<Value, ServiceError> {
        let url = base
            .join(&format!("v2/session/{session_id}"))
            .map_err(|_| invalid("Invalid CloudMatch polling URL"))?;
        #[cfg(test)]
        let url = self.fixture_url(url);
        let mut last_error = None;
        for attempt in 0..=2 {
            match client.get(url.clone()).headers(headers.clone()).send() {
                Ok(response) if attempt < 2 && is_transient_status(response.status().as_u16()) => {
                    thread::sleep(Duration::from_millis(if attempt == 0 { 250 } else { 750 }));
                }
                Ok(response) => {
                    if response.status() == reqwest::StatusCode::NOT_FOUND {
                        return Err(ServiceError {
                            code: "session_not_found",
                            message: "The requested GeForce NOW session no longer exists."
                                .to_owned(),
                        });
                    }
                    return read_cloudmatch_response("Session polling failed", response, false);
                }
                Err(error) => {
                    last_error = Some(error);
                    if attempt < 2 {
                        thread::sleep(Duration::from_millis(if attempt == 0 { 250 } else { 750 }));
                    }
                }
            }
        }
        Err(network(
            "Session polling failed",
            last_error.expect("polling loop records its final error"),
        ))
    }

    fn create_base(
        &self,
        client: &Client,
        requested: &Url,
        params: &Value,
        settings: &Value,
        token: &str,
        device_id: &str,
    ) -> Result<Url, ServiceError> {
        if explicit_create_base(params, settings) {
            return Ok(requested.clone());
        }
        self.resolve_create_base(client, requested, token, device_id, true)
    }

    fn resolve_create_base(
        &self,
        client: &Client,
        requested: &Url,
        token: &str,
        device_id: &str,
        prefer_regional: bool,
    ) -> Result<Url, ServiceError> {
        let Ok(url) = requested.join("v2/serverInfo") else {
            return Ok(requested.clone());
        };
        let headers = cloudmatch_headers(token, device_id)?;
        let Ok(response) = client.get(url).headers(headers).send() else {
            return Ok(requested.clone());
        };
        if matches!(response.status().as_u16(), 401 | 403) {
            return Err(response_error("Session region discovery failed", response));
        }
        if !response.status().is_success() {
            return Ok(requested.clone());
        }
        let Ok(payload) = response.json::<Value>() else {
            return Ok(requested.clone());
        };
        Ok(regional_bases(&payload)
            .into_iter()
            .map(|(_, base)| base)
            .find(|base| {
                !prefer_regional || !base.host_str().unwrap_or_default().starts_with("np-")
            })
            .unwrap_or_else(|| requested.clone()))
    }
}

fn launch_app_id(params: &Value) -> Result<String, ServiceError> {
    let value = params["appId"]
        .as_str()
        .or_else(|| params["launchAppId"].as_str())
        .or_else(|| params["variantId"].as_str())
        .ok_or_else(|| invalid("The selected game does not have a launch app ID"))?;
    if value.is_empty() || !value.bytes().all(|character| character.is_ascii_digit()) {
        return Err(invalid("The selected game launch app ID must be numeric"));
    }
    Ok(value.to_owned())
}

fn requested_streaming_base(
    params: &Value,
    settings: &Value,
    auth: &AuthSession,
) -> Result<Url, ServiceError> {
    let raw: String = params["streamingBaseUrl"]
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            settings["region"]
                .as_str()
                .filter(|value| value.starts_with("https://"))
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| {
            let effective = crate::gfn::effective_provider_url(&auth.provider);
            if effective.trim().is_empty() {
                DEFAULT_STREAMING_BASE.to_owned()
            } else {
                effective
            }
        });
    trusted_cloudmatch_base(&raw)
}

fn explicit_create_base(params: &Value, settings: &Value) -> bool {
    params["streamingBaseUrl"]
        .as_str()
        .is_some_and(|value| !value.trim().is_empty())
        || settings["region"]
            .as_str()
            .is_some_and(|value| value.starts_with("https://"))
}

fn claim_lookup_base(discovered: Option<&Value>, zone_base: &Url) -> Url {
    discovered
        .and_then(|session| session["serverIp"].as_str())
        .and_then(|server| trusted_learned_server_base(server).ok())
        .unwrap_or_else(|| zone_base.clone())
}

fn session_requires_resume(status: i64) -> Result<bool, ServiceError> {
    match status {
        2..=5 => Ok(true),
        1 | 6 => Ok(false),
        _ => Err(upstream(
            "This GeForce NOW session is no longer resumable. End it and launch again.",
        )),
    }
}

fn mark_resume_progress(info: &mut Value) {
    if !matches!(info["status"].as_i64(), Some(1..=6)) {
        info["resumePending"] = json!(false);
        info["phase"] = json!(if info["status"] == 7 {
            "finished"
        } else {
            "failed"
        });
        return;
    }
    let ready = matches!(info["status"].as_i64(), Some(2 | 3))
        && if info["transportMode"] == "webrtc" {
            has_webrtc_endpoint(info)
        } else {
            info["rtspsEndpoints"]
                .as_array()
                .is_some_and(|endpoints| !endpoints.is_empty())
        };
    info["resumePending"] = json!(!ready);
    if !ready {
        info["phase"] = json!("resuming");
    }
}

fn build_resume_body(app_id: &str, session: &Value, settings: &Value, device_id: &str) -> Value {
    let mut settings = settings.clone();
    let webrtc = reported_webrtc_session(session) || session["transportMode"] == "webrtc";
    settings["allianceWebrtcCompatibility"] = json!(webrtc);
    let created = build_create_body(app_id, &json!({}), &settings, device_id);
    let source = &created["sessionRequestData"];
    let mut request = serde_json::Map::new();
    // Resume must not renegotiate codec, monitor geometry, FPS or bitrate.
    for key in [
        "appId",
        "audioMode",
        "remoteControllersBitmap",
        "sdrHdrMode",
        "networkTestSessionId",
        "availableSupportedControllers",
        "preferredController",
        "clientVersion",
        "deviceHashId",
        "internalTitle",
        "clientPlatformName",
        "surroundAudioInfo",
        "clientTimezoneOffset",
        "clientIdentification",
        "parentSessionId",
        "streamerVersion",
        "secureRTSPSupported",
    ] {
        request.insert(key.to_owned(), source[key].clone());
    }
    request.insert(
        "sdrHdrMode".to_owned(),
        json!(accepted_hdr_mode(session).unwrap_or(0)),
    );
    if webrtc {
        request.insert("sdkVersion".to_owned(), json!("1.0"));
        request.insert("enhancedStreamMode".to_owned(), json!(1));
    }
    request.insert(
        "metaData".to_owned(),
        json!(
            source["metaData"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|entry| entry["key"] != "clientPhysicalResolution")
                .cloned()
                .collect::<Vec<_>>()
        ),
    );
    for key in [
        "appLaunchMode",
        "enablePersistingInGameSettings",
        "clientPlatformName",
    ] {
        if !session["sessionRequestData"][key].is_null() {
            request.insert(key.to_owned(), session["sessionRequestData"][key].clone());
        }
    }
    json!({"action":2, "data":"RESUME", "sessionRequestData":request,
        "metaData":null, "adUpdates":null})
}

fn monitor_display_data(hdr: bool, settings: &Value) -> Value {
    if !hdr {
        return Value::Null;
    }
    let mut data = json!({
        "desiredContentMaxLuminance":1000,
        "desiredContentMinLuminance":0,
        "desiredContentMaxFrameAverageLuminance":400
    });
    if let Some(display) =
        crate::streamer::validated_native_hdr_display(&settings["nativeHdrDisplay"])
    {
        data["desiredContentMaxLuminance"] = json!(display.maximum_nits);
        data["desiredContentMinLuminance"] =
            json!((display.minimum_nits * 10_000.0).round() as u64);
        if let Some(object) = data.as_object_mut() {
            object.remove("desiredContentMaxFrameAverageLuminance");
        }
        if let Some(metadata) = display.metadata {
            data["desiredContentMaxFrameAverageLuminance"] =
                json!(metadata.maximum_full_frame_nits);
            for (key, coordinate) in [
                "displayPrimaryX0",
                "displayPrimaryY0",
                "displayPrimaryX1",
                "displayPrimaryY1",
                "displayPrimaryX2",
                "displayPrimaryY2",
                "displayWhitePointX",
                "displayWhitePointY",
            ]
            .iter()
            .zip(metadata.coordinates)
            {
                data[*key] = json!((coordinate * 50_000.0).round() as u64);
            }
        }
    }
    data
}

/// DPI for `clientRequestMonitorSettings` (remote Windows UI scale).
/// Prefer the client-reported physical screen DPI; fall back to 96×DPR.
fn monitor_request_dpi(params: &Value, settings: &Value) -> i64 {
    for key in ["screenDpi", "displayDpi"] {
        for source in [params, settings] {
            if let Some(dpi) = source
                .get(key)
                .and_then(Value::as_i64)
                .or_else(|| {
                    source
                        .get(key)
                        .and_then(Value::as_f64)
                        .map(|v| v.round() as i64)
                })
                .filter(|dpi| (72..=480).contains(dpi))
            {
                return dpi;
            }
        }
    }
    let dpr = params
        .get("devicePixelRatio")
        .or_else(|| settings.get("devicePixelRatio"))
        .and_then(Value::as_f64)
        .filter(|ratio| *ratio >= 1.0)
        .unwrap_or(1.0);
    ((96.0 * dpr).round() as i64).clamp(96, 288)
}

fn build_create_body(app_id: &str, params: &Value, settings: &Value, device_id: &str) -> Value {
    let (width, height) = parse_resolution(&setting_string(settings, "resolution", "1920x1080"));
    let fps = crate::frame_rate::request_frame_rate(settings, params, width, height);
    let dpi = monitor_request_dpi(params, settings);
    // The codec stays client-selected: the official Bifrost client resolves it from local
    // preferences ("Selected %s codec from client preferences") and announces the choice
    // at RTSP time (x-nv-vqos bitStreamFormat). It is only read here to constrain the
    // requested color envelope, never sent to CloudMatch.
    let codec = codec_wire(&setting_string(settings, "codec", "auto"));
    let hdr = setting_bool(settings, "enableHdr", false)
        && setting_bool(settings, "nativeHdrSupported", false)
        && matches!(codec, 2 | 3)
        && setting_string(settings, "decoderPreference", "auto") != "software"
        && !matches!(
            setting_string(settings, "nativeVideoBackend", "auto").as_str(),
            "software" | "ffmpeg"
        );
    let requested_color = color_quality_wire(&setting_string(settings, "colorQuality", "8bit_420"));
    // Keep a manually selected codec fixed. H.264 supports only 8-bit 4:2:0,
    // while the official Windows client exposes AV1 at 4:2:0 only. Constrain
    // color instead of silently switching an explicit codec back to Auto/HEVC.
    let (bit_depth, chroma) = match codec {
        2 if hdr => (1, requested_color.1),
        3 if hdr => (1, 0),
        1 => (0, 0),
        3 => (requested_color.0, 0),
        _ => requested_color,
    };
    let cloud_gsync = resolved_cloud_gsync(settings);
    let reflex = cloud_gsync || fps >= 120;
    // Honor the user toggle only, matching the official Bifrost client. The
    // catalog support gate dropped persistence for titles whose variants do
    // not advertise IN_GAME_SETTINGS_PERSISTENCE_ENABLED (Diablo IV), sending
    // enablePersistingInGameSettings: false and resetting settings each session
    // while the official app persisted them.
    let persistence = setting_bool(settings, "enablePersistingInGameSettings", true);
    let metadata = vec![
        json!({"key":"wssignaling","value":"1"}),
        json!({"key":"SubSessionId","value":random_uuid()}),
        json!({"key":"surroundAudioInfo","value":"2"}),
    ];
    // requestedStreamingFeatures, field-for-field with the official Bifrost request
    // builder: reflex, bitDepth, cloudGsync, enabledL4S, mouseMovementFlags, trueHdr,
    // supportedHidDevices, profile, fallbackToLogicalResolution, hidDevices,
    // chromaFormat, prefilterMode/Sharpness/NoiseReduction, hudStreamingMode, dlssOverrides.
    // Codec, bitrate ceiling, vsync, channel count, QoS policy, touch support, and the
    // dynamic quality policy are deliberately absent: the official client resolves the
    // codec locally and carries bitrate/policy purely in the RTSP ANNOUNCE.
    let mut features = json!({
        "reflex":reflex,
        "bitDepth":bit_depth,
        "cloudGsync":cloud_gsync,
        "enabledL4S":setting_bool(settings, "enableL4S", false),
        "supportedHidDevices":0,
        "profile":0,
        "fallbackToLogicalResolution":false,
        "chromaFormat":chroma,
        "prefilterMode":0,
        "prefilterSharpness":0,
        "prefilterNoiseReduction":0,
        "hudStreamingMode":0,
        "dlssOverrides":crate::dlss::session_request(settings)
    });
    features["mouseMovementFlags"] = json!(0);
    features["trueHdr"] = json!(false);
    features["hidDevices"] = Value::Null;
    let mut body = json!({"sessionRequestData":{
        "appId":app_id.parse::<i64>().unwrap_or_default(),
        "internalTitle":params["title"].as_str(),
        "availableSupportedControllers":[2],
        "preferredController":2,
        "networkTestSessionId":params["networkTestSessionId"].as_str(),
        "parentSessionId":null,
        "clientIdentification":"GFN-PC",
        "deviceHashId":device_id,
        "clientVersion":"30.0",
        "sdkVersion":"2.0",
        "streamerVersion":"14",
        "clientPlatformName":platform_name(settings),
        "clientRequestMonitorSettings":[{
            "monitorId":0,"positionX":0,"positionY":0,
            "widthInPixels":width,"heightInPixels":height,"framesPerSecond":fps,
            "sdrHdrMode":if hdr { 1 } else { 0 },
            "displayData":monitor_display_data(hdr, settings),
            "hdr10PlusGamingData":null,
            "dpi":dpi
        }],
        "useOps":true,
        "audioMode":2,
        "metaData":metadata,
        "sdrHdrMode":if hdr { 1 } else { 0 },
        "clientDisplayHdrCapabilities":null,
        "surroundAudioInfo":0,
        "remoteControllersBitmap":0,
        "clientTimezoneOffset":client_timezone_offset_ms(*chrono::Local::now().offset()),
        "enhancedStreamMode":0,
        "appLaunchMode":app_launch_mode(params),
        "secureRTSPSupported":true,
        "partnerCustomData":null,
        "accountLinked":params["accountLinked"].as_bool().unwrap_or(false),
        "enablePersistingInGameSettings":persistence,
        "requestedAudioFormat":0,
        "userAge":25,
        "requestedStreamingFeatures":features,
        "transport":null
    }});
    if settings["allianceWebrtcCompatibility"] == true {
        let request = &mut body["sessionRequestData"];
        request["sdkVersion"] = json!("1.0");
        request["streamerVersion"] = json!(1);
        request["enhancedStreamMode"] = json!(1);
        request["secureRTSPSupported"] = json!(false);
        request["remoteControllersBitmap"] = json!(1);
        request["metaData"]
            .as_array_mut()
            .unwrap()
            .push(json!({"key":"GSStreamerType","value":"WebRTC"}));
        request
            .as_object_mut()
            .unwrap()
            .remove("requestedAudioFormat");
        request.as_object_mut().unwrap().remove("transport");
    }
    body
}

fn valid_webrtc_endpoint(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|raw| Url::parse(raw).ok())
        .is_some_and(|url| {
            url.scheme() == "wss"
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
        })
}

pub(crate) fn has_webrtc_endpoint(session: &Value) -> bool {
    session["connectionInfo"]
        .as_array()
        .is_some_and(|connections| {
            connections
                .iter()
                .filter_map(webrtc_signaling_endpoint)
                .any(|url| session["signalingUrl"] == url.as_str())
        })
}

fn select_webrtc_endpoint(session: &mut Value) {
    if session["transportMode"] != "webrtc" {
        return;
    }
    let endpoint = session["connectionInfo"]
        .as_array()
        .and_then(|connections| {
            connections
                .iter()
                .filter(|connection| {
                    let resource = connection["resourcePath"].as_str().unwrap_or_default();
                    resource.starts_with("wss://")
                        || resource.starts_with("https://")
                        || (value_i64(&connection["usage"]) == Some(14)
                            && !matches!(value_i64(&connection["appLevelProtocol"]), Some(1 | 6))
                            && !resource.starts_with("rtsp://")
                            && !resource.starts_with("rtsps://"))
                })
                .chain(
                    connections
                        .iter()
                        .filter(|connection| value_i64(&connection["usage"]) == Some(14)),
                )
                .chain(
                    connections
                        .iter()
                        .filter(|connection| value_i64(&connection["usage"]) == Some(16)),
                )
                .find_map(|connection| {
                    webrtc_signaling_endpoint(connection)
                        .map(|url| (url, first_string(&connection["ip"])))
                })
        });
    let media = session["connectionInfo"]
        .as_array()
        .and_then(|connections| {
            [2, 17]
                .into_iter()
                .find_map(|usage| {
                    connections
                        .iter()
                        .filter(|connection| value_i64(&connection["usage"]) == Some(usage))
                        .find_map(media_connection_info)
                })
                .or_else(|| {
                    connections
                        .iter()
                        .filter(|connection| {
                            value_i64(&connection["usage"]) == Some(14)
                                && !matches!(
                                    value_i64(&connection["appLevelProtocol"]),
                                    Some(1 | 6)
                                )
                                && !connection["resourcePath"].as_str().is_some_and(|resource| {
                                    resource.starts_with("rtsp://")
                                        || resource.starts_with("rtsps://")
                                })
                        })
                        .filter_map(media_connection_info)
                        .max_by_key(|media| media["port"].as_i64())
                })
        });
    session["mediaConnectionInfo"] = json!(media);
    session["signalingUrl"] = json!(endpoint.as_ref().map(|(url, _)| url.as_str()));
    if let Some((endpoint, server_ip)) = endpoint {
        session["serverIp"] = json!(server_ip.or_else(|| {
            endpoint
                .host_str()
                .map(|host| host.trim_matches(['[', ']']).to_owned())
        }));
        session["signalingServer"] = json!(format!(
            "{}:{}",
            endpoint.host_str().unwrap_or_default(),
            endpoint.port_or_known_default().unwrap_or(443)
        ));
    }
}

fn media_connection_info(connection: &Value) -> Option<Value> {
    let ip = first_string(&connection["ip"]).or_else(|| {
        connection["resourcePath"]
            .as_str()
            .and_then(host_from_resource)
    })?;
    let port = value_i64(&connection["port"]).or_else(|| {
        Url::parse(connection["resourcePath"].as_str()?)
            .ok()?
            .port()
            .map(i64::from)
    })?;
    (1..=65535)
        .contains(&port)
        .then(|| json!({"ip":ip,"port":port,"usage":connection["usage"]}))
}

fn webrtc_signaling_endpoint(connection: &Value) -> Option<Url> {
    if !matches!(value_i64(&connection["usage"]), Some(14 | 16)) {
        return None;
    }
    let resource = connection["resourcePath"]
        .as_str()
        .filter(|path| !path.is_empty())
        .unwrap_or("/nvst/");
    let rtsp = resource.starts_with("rtsp://") || resource.starts_with("rtsps://");
    let native_descriptor = value_i64(&connection["usage"]) == Some(16)
        || matches!(value_i64(&connection["appLevelProtocol"]), Some(1 | 6));
    let absolute = resource.starts_with("wss://") || resource.starts_with("https://") || rtsp;
    let mut url = if absolute {
        let mut url = if rtsp {
            Url::parse(&format!("wss://{}", resource.split_once("://")?.1)).ok()?
        } else {
            Url::parse(resource).ok()?
        };
        url.set_scheme("wss").ok()?;
        if rtsp {
            url.set_port(None).ok()?;
            url.set_path("/nvst/");
            url.set_query(None);
        }
        url
    } else {
        if resource.contains("://") || !resource.starts_with('/') {
            return None;
        }
        let host = connection["ip"].as_str()?;
        let mut url = Url::parse("wss://endpoint.invalid/").ok()?;
        if let Ok(ip) = host.parse::<IpAddr>() {
            url.set_ip_host(ip).ok()?;
        } else {
            url.set_host(Some(host)).ok()?;
        }
        url.set_path(resource);
        url
    };
    if !absolute && let Some(host) = connection["ip"].as_str().filter(|host| !host.is_empty()) {
        if let Ok(ip) = host.parse::<IpAddr>() {
            if ip.is_unspecified() {
                return None;
            }
            url.set_ip_host(ip).ok()?;
        } else {
            url.set_host(Some(host)).ok()?;
        }
    }
    if !absolute
        && !native_descriptor
        && let Some(port) = value_i64(&connection["port"])
    {
        if !(1..=65535).contains(&port) {
            return None;
        }
        url.set_port(Some(port as u16)).ok()?;
    }
    valid_webrtc_endpoint(&json!(url.as_str())).then_some(url)
}

fn session_info(
    payload: &Value,
    fallback_base: &Url,
    zone: &str,
    fallback_app_id: &str,
    device_id: &str,
) -> Result<Value, ServiceError> {
    let session = &payload["session"];
    let session_id = session["sessionId"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| upstream("CloudMatch response did not include a session ID"))?;
    let status = value_i64(&session["status"]).unwrap_or_default();
    let connections = session["connectionInfo"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let signaling_connection = connections.iter().find(|connection| {
        matches!(value_i64(&connection["usage"]), Some(16))
            || (value_i64(&connection["usage"]) == Some(14)
                && matches!(value_i64(&connection["appLevelProtocol"]), Some(1 | 6)))
    });
    let control_host = first_string(&session["sessionControlInfo"]["ip"]);
    let server_ip = signaling_connection
        .and_then(|connection| first_string(&connection["ip"]))
        .or_else(|| {
            signaling_connection
                .and_then(|connection| connection["resourcePath"].as_str())
                .and_then(host_from_resource)
        })
        .or_else(|| control_host.clone())
        .or_else(|| fallback_base.host_str().map(ToOwned::to_owned))
        .unwrap_or_default();
    let control_base = control_host
        .as_deref()
        .filter(|_| {
            value_i64(&session["sessionControlInfo"]["port"]).is_none_or(|port| port == 443)
        })
        .and_then(|host| trusted_learned_server_base(host).ok())
        .map(|base| base.origin().ascii_serialization())
        .unwrap_or_else(|| fallback_base.origin().ascii_serialization());
    let queue_position = queue_position(session);
    let seat_setup_step = value_i64(&session["seatSetupInfo"]["seatSetupStep"]);
    let app_id = first_string(&session["sessionRequestData"]["appId"])
        .unwrap_or_else(|| fallback_app_id.to_owned());
    let rtsps_endpoints = connections
        .iter()
        .filter(|connection| {
            value_i64(&connection["usage"]) == Some(16)
                || (value_i64(&connection["usage"]) == Some(14)
                    && matches!(value_i64(&connection["appLevelProtocol"]), Some(1 | 6)))
        })
        .filter_map(|connection| {
            let address = first_string(&connection["ip"])
                .or_else(|| first_string(&connection["resourcePath"]))?;
            if value_i64(&connection["port"]).is_some_and(|port| !(1..=65535).contains(&port)) {
                return None;
            }
            if address.starts_with("rtsps://") {
                let url = Url::parse(&address).ok()?;
                return (url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.port().is_some())
                .then_some(address);
            }
            if address.contains(&['/', '@', '?', '#'][..]) {
                return None;
            }
            let port = value_i64(&connection["port"])?;
            let host = if address.parse::<IpAddr>().is_ok_and(|ip| ip.is_ipv6()) {
                format!("[{address}]")
            } else {
                address
            };
            let endpoint = format!("rtsps://{host}:{port}");
            Url::parse(&endpoint).ok()?.host_str().map(|_| endpoint)
        })
        .collect::<Vec<_>>();
    let signaling_url = rtsps_endpoints
        .first()
        .map(|endpoint| endpoint.replacen("rtsps://", "wss://", 1));
    let ice_servers = normalize_ice_servers(session);
    let media = connections
        .iter()
        .find(|connection| matches!(value_i64(&connection["usage"]), Some(2 | 17)))
        .and_then(media_connection_info);
    let monitor = &session["sessionRequestData"]["clientRequestMonitorSettings"][0];
    let mut features = session["sessionRequestData"]["requestedStreamingFeatures"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let Some(finalized) = session["finalizedStreamingFeatures"].as_object() {
        features.extend(finalized.clone());
    }
    let codec_reported =
        session["negotiatedStreamProfile"].get("codec").is_some() || features.contains_key("codec");
    let mut negotiated = negotiated_profile(monitor, &Value::Object(features));
    for key in ["bitDepth", "chromaFormat"] {
        if session["finalizedStreamingFeatures"].get(key).is_some() {
            negotiated[format!("{key}Source")] = json!("finalized");
        }
    }
    if let Some(codec) = session["negotiatedStreamProfile"].get("codec") {
        negotiated["codec"] = json!(codec.as_str().and_then(|value| {
            match value.trim().to_ascii_uppercase().as_str() {
                "H264" | "AVC" => Some("H264"),
                "H265" | "HEVC" => Some("H265"),
                "AV1" => Some("AV1"),
                _ => None,
            }
        }));
    }
    negotiated["codecSource"] = json!(if codec_reported {
        "server"
    } else {
        "unreported"
    });
    let hdr = accepted_hdr_mode(session);
    negotiated["enableHdr"] = json!(hdr.map(|mode| mode == 1));
    negotiated["enableHdrSource"] = json!(if hdr_mode_value(session).is_some() {
        "server"
    } else {
        "unreported"
    });
    let ad_state = normalize_ad_state(session);
    let mut info = json!({
        "sessionId":session_id,
        "transportMode":if reported_webrtc_session(session) { "webrtc" } else { "nvst" },
        "reportedNativeTransport":reported_native_session(session),
        "subSessionId":session["subSessionId"],
        "appId":app_id,
        "status":status,
        "phase":session_phase(status),
        "termination":if status == 7 { json!({"source":"cloudmatch-session-status","status":7,"sessionId":session_id,"resumable":false}) } else { Value::Null },
        "queuePosition":queue_position,
        "seatSetupStep":seat_setup_step,
        "adState":ad_state,
        "zone":zone,
        "streamingBaseUrl":control_base,
        "serverIp":server_ip,
        "signalingServer":if server_ip.contains(':') { server_ip.clone() } else { format!("{server_ip}:443") },
        "signalingUrl":signaling_url,
        "serverLocation":session["serverLocation"],
        "gpuType":session["gpuType"],
        "appLaunchMode":session["sessionRequestData"]["appLaunchMode"],
        "enablePersistingInGameSettings":session["sessionRequestData"]["enablePersistingInGameSettings"],
        "connectionInfo":connections,
        "rtspsEndpoints":rtsps_endpoints,
        "iceServers":ice_servers,
        "mediaConnectionInfo":media,
        "negotiatedStreamProfile":negotiated,
        "hdrDowngrade":null,
        "catalogAppId":null,
        "requestedStreamingFeatures":session["sessionRequestData"]["requestedStreamingFeatures"],
        "finalizedStreamingFeatures":session["finalizedStreamingFeatures"],
        "clientId":LCARS_CLIENT_ID,
        "deviceId":device_id
    });
    select_webrtc_endpoint(&mut info);
    Ok(info)
}

fn normalize_ad_state(session: &Value) -> Value {
    let ads = session["sessionAds"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let required = session["sessionAdsRequired"]
        .as_bool()
        .or_else(|| session["isAdsRequired"].as_bool())
        .or_else(|| session["sessionProgress"]["isAdsRequired"].as_bool())
        .unwrap_or(!ads.is_empty());
    let opportunity = session["opportunity"].clone();
    if !required && ads.is_empty() && opportunity.is_null() {
        Value::Null
    } else {
        json!({
            "isAdsRequired":required,
            "sessionAdsRequired":required,
            "isQueuePaused":opportunity["queuePaused"].as_bool().unwrap_or(false),
            "gracePeriodSeconds":opportunity["gracePeriodSeconds"],
            "message":opportunity["message"],
            "sessionAds":ads,
            "ads":ads,
            "opportunity":opportunity
        })
    }
}

fn accepted_hdr_mode(session: &Value) -> Option<i64> {
    hdr_mode_value(session)
        .and_then(value_i64)
        .map(|mode| i64::from(mode == 1))
}

fn hdr_mode_value(session: &Value) -> Option<&Value> {
    session
        .get("sdrHdrMode")
        .or_else(|| {
            session["sessionRequestData"]["clientRequestMonitorSettings"][0].get("sdrHdrMode")
        })
        .or_else(|| session["sessionRequestData"].get("sdrHdrMode"))
}

fn preserve_session_profile(info: &mut Value, previous: &Value) {
    let Some(session_id) = info["sessionId"].as_str().filter(|id| !id.is_empty()) else {
        return;
    };
    let profile = &previous["negotiatedStreamProfile"];
    if previous["sessionId"].as_str() != Some(session_id) {
        return;
    }
    for key in ["hdrDowngrade", "catalogAppId"] {
        if info[key].is_null() {
            info[key] = previous[key].clone();
        }
    }
    if previous["transportMode"] == "webrtc" {
        info["transportMode"] = json!("webrtc");
        if previous["signalingReconnect"] == true {
            info["signalingReconnect"] = json!(true);
        }
        select_webrtc_endpoint(info);
        for key in ["resolution", "width", "height", "fps"] {
            if info["negotiatedStreamProfile"][key].is_null() && !profile[key].is_null() {
                info["negotiatedStreamProfile"][key] = profile[key].clone();
            }
        }
    }
    if (info["negotiatedStreamProfile"]["codecSource"] == "unreported"
        || (info["negotiatedStreamProfile"]["codecSource"] == "request"
            && profile["codecSource"] == "server"))
        && matches!(profile["codec"].as_str(), Some("H264" | "H265" | "AV1"))
        && matches!(profile["codecSource"].as_str(), Some("request" | "server"))
    {
        info["negotiatedStreamProfile"]["codec"] = profile["codec"].clone();
        info["negotiatedStreamProfile"]["codecSource"] = profile["codecSource"].clone();
    }
    for key in ["bitDepth", "chromaFormat", "enableHdr"] {
        let source = format!("{key}Source");
        let current = &info["negotiatedStreamProfile"][&source];
        if (current == "unreported" || (current == "request" && profile[&source] == "finalized"))
            && matches!(
                profile[&source].as_str(),
                Some("request" | "server" | "finalized")
            )
        {
            info["negotiatedStreamProfile"][key] = profile[key].clone();
            info["negotiatedStreamProfile"][&source] = profile[&source].clone();
        }
    }
    let updated = &mut info["negotiatedStreamProfile"];
    if updated.get("bitDepthSource").is_some() || updated.get("chromaFormatSource").is_some() {
        updated["colorQuality"] = json!(profile_color(
            &updated["bitDepth"],
            &updated["chromaFormat"]
        ));
    }
}

fn profile_color(depth: &Value, chroma: &Value) -> Option<&'static str> {
    match (depth.as_i64(), chroma.as_i64()) {
        (Some(8), Some(0)) => Some("8bit_420"),
        (Some(8), Some(1)) => Some("8bit_444"),
        (Some(10), Some(0)) => Some("10bit_420"),
        (Some(10), Some(1)) => Some("10bit_444"),
        _ => None,
    }
}

fn codec_from_wire(value: &Value) -> Option<&'static str> {
    match value_i64(value) {
        Some(1) => Some("H264"),
        Some(2) => Some("H265"),
        Some(3) => Some("AV1"),
        _ => None,
    }
}

fn negotiated_profile(monitor: &Value, features: &Value) -> Value {
    let width = value_i64(&monitor["widthInPixels"]);
    let height = value_i64(&monitor["heightInPixels"]);
    let resolution = width
        .zip(height)
        .map(|(width, height)| format!("{width}x{height}"));
    let codec = codec_from_wire(&features["codec"]);
    let bit_depth = value_i64(&features["bitDepth"]).and_then(|value| match value {
        0 | 8 => Some(8),
        1 | 10 => Some(10),
        _ => None,
    });
    let chroma = value_i64(&features["chromaFormat"]).and_then(|value| match value {
        0 => Some(0),
        1 => Some(1),
        _ => None,
    });
    let color = profile_color(&json!(bit_depth), &json!(chroma));
    let dynamic_streaming_mode =
        value_i64(&features["dynamicStreamingMode"]).filter(|value| (0..=3).contains(value));
    json!({
        "resolution":resolution,
        // Carried alongside `resolution` so consumers do not have to re-parse
        // the string. The stream view sizes its video item from these, and a
        // missing size makes it stretch the picture to the window instead of
        // preserving the aspect ratio.
        "width":width,
        "height":height,
        "fps":value_i64(&monitor["framesPerSecond"]),
        "codec":codec,
        "colorQuality":color,
        "bitDepth":bit_depth,
        "chromaFormat":chroma,
        "bitDepthSource":if features.get("bitDepth").is_some() { "request" } else { "unreported" },
        "chromaFormatSource":if features.get("chromaFormat").is_some() { "request" } else { "unreported" },
        "dynamicStreamingMode":dynamic_streaming_mode,
        "enableL4S":features["enabledL4S"],
        "enableCloudGsync":features["cloudGsync"],
        "enableReflex":features["reflex"]
    })
}

fn cloudmatch_headers(token: &str, device_id: &str) -> Result<HeaderMap, ServiceError> {
    let mut headers = HeaderMap::new();
    let user_agent = bifrost_user_agent();
    insert_header(&mut headers, USER_AGENT, &user_agent)?;
    insert_header(&mut headers, AUTHORIZATION, &format!("GFNJWT {token}"))?;
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    headers.insert("nv-client-id", HeaderValue::from_static(LCARS_CLIENT_ID));
    headers.insert(
        "nv-client-streamer",
        HeaderValue::from_static("NVIDIA-CLASSIC"),
    );
    headers.insert("nv-client-type", HeaderValue::from_static("NATIVE"));
    headers.insert(
        "nv-client-version",
        HeaderValue::from_static(GFN_CLIENT_VERSION),
    );
    headers.insert("nv-device-os", HeaderValue::from_static(device_os()));
    headers.insert("nv-device-type", HeaderValue::from_static(device_type()));
    headers.insert("nv-device-make", HeaderValue::from_static(device_make()));
    headers.insert("nv-device-model", HeaderValue::from_static(device_model()));
    insert_header(&mut headers, "x-device-id", device_id)?;
    insert_header(&mut headers, "x-nv-client-identity", &user_agent)?;
    Ok(headers)
}

fn apply_session_client_identity(auth: &AuthSession, body: &mut Value, headers: &mut HeaderMap) {
    if !auth.provider.code.trim().eq_ignore_ascii_case("NVIDIA") || !reported_webrtc_session(body) {
        return;
    }

    // A native client identity can provision an RTSPS-only seat even when the
    // request body asks for WebRTC. Match the desktop browser profile used by
    // Android for NVIDIA WebRTC CREATE and RESUME.
    const DESKTOP_BROWSER_USER_AGENT: HeaderValue = HeaderValue::from_static(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/150.0.0.0 Safari/537.36",
    );
    body["sessionRequestData"]["clientPlatformName"] = json!("browser");
    headers.insert(USER_AGENT, DESKTOP_BROWSER_USER_AGENT);
    headers.insert("x-nv-client-identity", DESKTOP_BROWSER_USER_AGENT);
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert("nv-browser-type", HeaderValue::from_static("CHROME"));
    headers.insert("nv-client-streamer", HeaderValue::from_static("WEBRTC"));
    headers.insert("nv-client-type", HeaderValue::from_static("BROWSER"));
    headers.insert("nv-device-os", HeaderValue::from_static("WINDOWS"));
    headers.insert("nv-device-make", HeaderValue::from_static("UNKNOWN"));
}

fn insert_header(
    headers: &mut HeaderMap,
    name: impl reqwest::header::IntoHeaderName,
    value: &str,
) -> Result<(), ServiceError> {
    headers.insert(
        name,
        HeaderValue::from_str(value).map_err(|_| invalid("Invalid CloudMatch header value"))?,
    );
    Ok(())
}

fn read_cloudmatch_response(
    context: &str,
    response: Response,
    allow_not_paused: bool,
) -> Result<Value, ServiceError> {
    let status = response.status();
    let payload = response.json::<Value>();
    validate_cloudmatch_response(context, status, payload, allow_not_paused)
}

fn is_session_not_paused(payload: &Value) -> bool {
    value_i64(&payload["requestStatus"]["statusCode"]) == Some(34)
        || payload["requestStatus"]["statusDescription"]
            .as_str()
            .is_some_and(|description| description.contains("SESSION_NOT_PAUSED"))
}

fn validate_cloudmatch_response(
    context: &str,
    status: reqwest::StatusCode,
    payload: Result<Value, reqwest::Error>,
    allow_not_paused: bool,
) -> Result<Value, ServiceError> {
    if allow_not_paused
        && status != reqwest::StatusCode::UNAUTHORIZED
        && status != reqwest::StatusCode::FORBIDDEN
        && payload.as_ref().is_ok_and(is_session_not_paused)
    {
        return payload.map_err(|error| network("CloudMatch returned invalid JSON", error));
    }
    if !status.is_success() {
        return Err(cloudmatch_http_error(
            context,
            status,
            payload.ok().as_ref(),
        ));
    }
    let payload = payload.map_err(|error| network("CloudMatch returned invalid JSON", error))?;
    if value_i64(&payload["requestStatus"]["statusCode"]) != Some(1) {
        let description = payload["requestStatus"]["statusDescription"]
            .as_str()
            .unwrap_or("CloudMatch rejected the request");
        return Err(ServiceError {
            code: "session_error",
            message: with_gfn_error_code(description.to_owned(), &payload),
        });
    }
    Ok(payload)
}

fn is_session_conflict(payload: &Value) -> bool {
    value_i64(&payload["requestStatus"]["statusCode"]) == Some(11)
        || payload["requestStatus"]["statusDescription"]
            .as_str()
            .is_some_and(|description| description.to_ascii_uppercase().contains("SESSION_LIMIT"))
        || [
            &payload["requestStatus"]["unifiedErrorCode"],
            &payload["session"]["errorCode"],
        ]
        .iter()
        .any(|code| gfn_error_code(code) == Some(0x4AF1201E))
}

fn gfn_error_code(value: &Value) -> Option<u32> {
    let code = match value {
        Value::Number(number) => number
            .as_u64()
            .and_then(|code| u32::try_from(code).ok())
            .or_else(|| {
                number
                    .as_i64()
                    .and_then(|code| i32::try_from(code).ok())
                    .map(|code| code as u32)
            }),
        Value::String(text) => {
            let text = text.trim();
            match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None if text.starts_with('-') => text.parse::<i32>().ok().map(|code| code as u32),
                None if text.bytes().all(|byte| byte.is_ascii_digit()) => text.parse().ok(),
                None => u32::from_str_radix(text, 16).ok(),
            }
        }
        _ => None,
    }?;
    (code != 0).then_some(code)
}

fn with_gfn_error_code(message: String, payload: &Value) -> String {
    match gfn_error_code(&payload["requestStatus"]["unifiedErrorCode"])
        .or_else(|| gfn_error_code(&payload["session"]["errorCode"]))
    {
        Some(code) => format!("{message} (Error code: 0x{code:08X})"),
        None => message,
    }
}

fn response_error(context: &str, response: Response) -> ServiceError {
    let status = response.status();
    cloudmatch_http_error(context, status, response.json::<Value>().ok().as_ref())
}

fn cloudmatch_http_error(
    context: &str,
    status: reqwest::StatusCode,
    payload: Option<&Value>,
) -> ServiceError {
    let detail = payload.and_then(|payload| payload["requestStatus"]["statusDescription"].as_str());
    let message = detail.map_or_else(
        || format!("{context} ({status})"),
        |detail| format!("{context} ({status}): {detail}"),
    );
    ServiceError {
        code: if status.as_u16() == 401 {
            "http_unauthorized"
        } else if status.as_u16() == 403 {
            "authentication_required"
        } else {
            "upstream_error"
        },
        message: match payload {
            Some(payload) => with_gfn_error_code(message, payload),
            None => message,
        },
    }
}

pub(crate) fn trusted_cloudmatch_base(raw: &str) -> Result<Url, ServiceError> {
    let mut url = Url::parse(raw.trim()).map_err(|_| invalid("Invalid CloudMatch endpoint"))?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some_and(|port| port != 443)
        || !url.host().is_some_and(public_session_host)
    {
        return Err(invalid("Untrusted CloudMatch endpoint"));
    }
    url.set_path("/");
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn trusted_learned_server_base(server: &str) -> Result<Url, ServiceError> {
    let raw = if server.starts_with("https://") {
        server.to_owned()
    } else if server.contains(':') && server.parse::<IpAddr>().is_ok() {
        format!("https://[{server}]")
    } else {
        format!("https://{server}")
    };
    trusted_cloudmatch_base(&raw)
}

fn public_session_host(host: url::Host<&str>) -> bool {
    match host {
        url::Host::Domain(name) => name.contains('.') && !name.ends_with(".local"),
        url::Host::Ipv4(address) => public_session_ipv4(address),
        url::Host::Ipv6(address) => address.to_ipv4_mapped().map_or_else(
            || {
                !address.is_loopback()
                    && !address.is_unicast_link_local()
                    && !address.is_unspecified()
                    && !address.is_unique_local()
                    && !address.is_multicast()
            },
            public_session_ipv4,
        ),
    }
}

fn public_session_ipv4(address: std::net::Ipv4Addr) -> bool {
    let octets = address.octets();
    !address.is_private()
        && !address.is_loopback()
        && !address.is_link_local()
        && !address.is_unspecified()
        && !address.is_broadcast()
        && !address.is_multicast()
        && octets[0] != 0
        && octets[0] < 240
        && !(octets[0] == 100 && (64..=127).contains(&octets[1]))
}

fn session_server_ip(session: &Value) -> Option<String> {
    first_string(&session["sessionControlInfo"]["ip"]).or_else(|| {
        session["connectionInfo"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|connection| {
                value_i64(&connection["usage"]) == Some(14)
                    && first_string(&connection["ip"]).is_some()
            })
            .and_then(|connection| first_string(&connection["ip"]))
    })
}

fn remote_session_info(session: &Value, base: &Url) -> Option<Value> {
    let session_id = session["sessionId"]
        .as_str()
        .filter(|id| !id.trim().is_empty())?
        .to_owned();
    let status = value_i64(&session["status"])?;
    if !matches!(status, 1..=6) {
        return None;
    }
    let app_id = value_i64(&session["sessionRequestData"]["appId"]).unwrap_or_default();
    let server_ip = first_string(&session["sessionControlInfo"]["ip"])
        .or_else(|| session_server_ip(session))
        .or_else(|| {
            session["connectionInfo"]
                .as_array()?
                .iter()
                .filter(|connection| value_i64(&connection["usage"]) == Some(14))
                .find_map(|connection| {
                    let url = Url::parse(connection["resourcePath"].as_str()?).ok()?;
                    url.host_str().map(ToOwned::to_owned)
                })
        });
    let monitor = session["monitorSettings"]
        .as_array()
        .and_then(|values| values.first())
        .unwrap_or(&session["sessionRequestData"]["clientRequestMonitorSettings"][0]);
    let resolution = value_i64(&monitor["widthInPixels"])
        .zip(value_i64(&monitor["heightInPixels"]))
        .map(|(width, height)| format!("{width}x{height}"));
    Some(json!({
        "sessionId":session_id,
        "subSessionId":session["subSessionId"],
        "appId":app_id,
        "appLaunchMode":session["sessionRequestData"]["appLaunchMode"],
        "enablePersistingInGameSettings":session["sessionRequestData"]["enablePersistingInGameSettings"],
        "gpuType":session["gpuType"],
        "status":status,
        "phase":session_phase(status),
        "queuePosition":queue_position(session),
        "seatSetupStep":value_i64(&session["seatSetupInfo"]["seatSetupStep"]),
        "streamingBaseUrl":base.origin().ascii_serialization(),
        "serverIp":server_ip,
        "signalingUrl":null,
        "resolution":resolution,
        "fps":value_i64(&monitor["framesPerSecond"])
    }))
}

fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
fn discover_sessions(
    bases: &[Url],
    deadline: Instant,
    incomplete: bool,
    fetch: impl Fn(&Url, Duration) -> Result<Vec<Value>, RegionFailure> + Sync,
) -> Result<Vec<Value>, ServiceError> {
    discover_sessions_with_status(bases, deadline, incomplete, fetch).map(|(sessions, _)| sessions)
}

fn discover_sessions_with_status(
    bases: &[Url],
    deadline: Instant,
    mut incomplete: bool,
    fetch: impl Fn(&Url, Duration) -> Result<Vec<Value>, RegionFailure> + Sync,
) -> Result<(Vec<Value>, bool), ServiceError> {
    let cancellation = crate::requests::current();
    let all = (0..bases.len()).collect::<Vec<_>>();
    let mut results = fetch_regions(
        bases,
        &all,
        deadline,
        DISCOVERY_REQUEST_TIMEOUT,
        &cancellation,
        &fetch,
    );
    cancellation.check()?;
    // A single transient regional failure must not fail discovery on its own. While nothing was
    // found and no region rejected the credentials, retry the transiently failed regions once,
    // if the budget still leaves room for a useful attempt. Fast failures wait a short delay
    // first; timeouts are retried at once. The retry has a shorter timeout, so a region that
    // keeps timing out adds at most DISCOVERY_RETRY_REQUEST_TIMEOUT. Other failures stay final,
    // so an incomplete sweep still fails closed below.
    let transient = all
        .into_iter()
        .filter(|index| {
            results[*index]
                .as_ref()
                .is_err_and(|(_, kind)| kind.is_transient())
        })
        .collect::<Vec<_>>();
    let delay = retry_delay(
        transient
            .iter()
            .filter_map(|index| results[*index].as_ref().err().map(|(_, kind)| *kind)),
    );
    if !transient.is_empty()
        && !results
            .iter()
            .any(|result| result.as_ref().is_ok_and(|found| !found.is_empty()))
        && !results.iter().any(|result| {
            result
                .as_ref()
                .is_err_and(|(error, _)| is_auth_failure(error))
        })
        && has_retry_budget(deadline, delay)
    {
        cancellation.sleep(delay)?;
        let retried = fetch_regions(
            bases,
            &transient,
            deadline,
            DISCOVERY_RETRY_REQUEST_TIMEOUT,
            &cancellation,
            &fetch,
        );
        cancellation.check()?;
        for (index, result) in transient.into_iter().zip(retried) {
            results[index] = result;
        }
    }
    let mut sessions = Vec::new();
    for result in results {
        match result {
            Ok(found) => {
                for session in found {
                    if !sessions
                        .iter()
                        .any(|known: &Value| known["sessionId"] == session["sessionId"])
                    {
                        sessions.push(session);
                    }
                }
            }
            Err((error, _)) if is_auth_failure(&error) => return Err(error),
            Err(_) => incomplete = true,
        }
    }
    if sessions.is_empty() && (incomplete || bases.is_empty()) {
        return Err(discovery_failed());
    }
    Ok((sessions, !incomplete && !bases.is_empty()))
}

/// Fetches `bases[index]` for each of `indices` with bounded concurrency, each request limited
/// to `request_timeout` and the deadline. Results are returned in the order of `indices`.
fn fetch_regions(
    bases: &[Url],
    indices: &[usize],
    deadline: Instant,
    request_timeout: Duration,
    cancellation: &crate::requests::Cancellation,
    fetch: &(impl Fn(&Url, Duration) -> Result<Vec<Value>, RegionFailure> + Sync),
) -> Vec<Result<Vec<Value>, RegionFailure>> {
    let mut results = thread::scope(|scope| {
        let workers = (0..DISCOVERY_CONCURRENCY.min(indices.len()))
            .map(|worker| {
                scope.spawn(move || {
                    indices
                        .iter()
                        .enumerate()
                        .skip(worker)
                        .step_by(DISCOVERY_CONCURRENCY)
                        .map(|(position, index)| {
                            let remaining = deadline.saturating_duration_since(Instant::now());
                            let result = match cancellation.check() {
                                Err(error) => Err((error, FailureKind::Unchecked)),
                                Ok(()) if remaining.is_zero() => {
                                    Err((discovery_failed(), FailureKind::Unchecked))
                                }
                                Ok(()) => fetch(&bases[*index], remaining.min(request_timeout)),
                            };
                            (position, result)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("CloudMatch discovery worker panicked"))
            .collect::<Vec<_>>()
    });
    results.sort_by_key(|(position, _)| *position);
    results.into_iter().map(|(_, result)| result).collect()
}

/// One discovery sweep: the sessions found, whether every region was checked, and the regional
/// endpoints it covered.
struct DiscoverySweep {
    sessions: Vec<Value>,
    complete: bool,
    bases: Vec<Url>,
}

/// A failed regional request: the error for the caller and its URL-free classification.
type RegionFailure = (ServiceError, FailureKind);

fn is_auth_failure(error: &ServiceError) -> bool {
    matches!(error.code, "authentication_required" | "http_unauthorized")
}

fn has_retry_budget(deadline: Instant, delay: Duration) -> bool {
    deadline.saturating_duration_since(Instant::now()) > delay + DISCOVERY_RETRY_REQUEST_TIMEOUT
}

/// The pause before a retry: none when every failure being retried was a timeout, which already
/// waited out its request, otherwise `DISCOVERY_RETRY_DELAY`.
fn retry_delay(kinds: impl IntoIterator<Item = FailureKind>) -> Duration {
    if kinds.into_iter().all(|kind| kind == FailureKind::Timeout) {
        Duration::ZERO
    } else {
        DISCOVERY_RETRY_DELAY
    }
}

/// HTTP statuses after which one more CloudMatch read can succeed. Session polling and
/// discovery retry the same set.
fn is_transient_status(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500 | 502 | 503 | 504)
}

fn fetch_server_info(
    client: &Client,
    url: Url,
    headers: &HeaderMap,
    timeout: Duration,
) -> Result<Value, (ServiceError, FailureKind)> {
    let response = client
        .get(url)
        .headers(headers.clone())
        .timeout(timeout)
        .send()
        .map_err(|error| request_failure("Region discovery failed", error))?;
    let status = response.status();
    if !status.is_success() {
        return Err((
            response_error("Region discovery failed", response),
            FailureKind::Http(status.as_u16()),
        ));
    }
    let payload = response
        .json::<Value>()
        .map_err(|error| request_failure("Invalid region response", error))?;
    if payload["metaData"].as_array().is_none() {
        return Err((upstream("Invalid region response"), FailureKind::Body));
    }
    if payload.get("requestStatus").is_some()
        && value_i64(&payload["requestStatus"]["statusCode"]) != Some(1)
    {
        return Err((upstream("Invalid region response"), FailureKind::Rejected));
    }
    Ok(payload)
}

fn fetch_region_sessions(
    client: &Client,
    url: Url,
    headers: &HeaderMap,
    base: &Url,
    timeout: Duration,
) -> Result<Vec<Value>, (ServiceError, FailureKind)> {
    const CONTEXT: &str = "Active-session discovery failed";
    let response = client
        .get(url)
        .headers(headers.clone())
        .timeout(timeout)
        .send()
        .map_err(|error| request_failure(CONTEXT, error))?;
    let status = response.status();
    let payload = response.json::<Value>();
    let kind = match &payload {
        _ if !status.is_success() => FailureKind::Http(status.as_u16()),
        Err(error) => FailureKind::of(error),
        Ok(_) => FailureKind::Rejected,
    };
    let payload = validate_cloudmatch_response(CONTEXT, status, payload, false)
        .map_err(|error| (error, kind))?;
    let sessions = payload["sessions"].as_array().ok_or_else(|| {
        (
            upstream("Invalid active-session response"),
            FailureKind::Body,
        )
    })?;
    sessions
        .iter()
        .filter(|session| value_i64(&session["status"]) != Some(7))
        .map(|session| {
            remote_session_info(session, base)
                .ok_or_else(|| (upstream("Invalid active-session entry"), FailureKind::Body))
        })
        .collect()
}

fn request_failure(context: &str, error: reqwest::Error) -> (ServiceError, FailureKind) {
    (network(context, &error), FailureKind::of(&error))
}

fn attempt_outcome<T>(result: &Result<T, (ServiceError, FailureKind)>) -> Result<(), FailureKind> {
    result.as_ref().map(|_| ()).map_err(|(_, kind)| *kind)
}

/// URL-free classification of one failed discovery request, for diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FailureKind {
    Http(u16),
    Timeout,
    Dns,
    Tls,
    Connect,
    /// The connection was closed or reset under the request, as with a stale keep-alive
    /// connection.
    Closed,
    /// Invalid JSON or a payload without the expected fields.
    Body,
    /// CloudMatch answered with a non-success `requestStatus`.
    Rejected,
    /// Another transport failure.
    Network,
    /// Never sent: the deadline or the request cancellation ended the sweep first.
    Unchecked,
}

impl FailureKind {
    /// Whether one more attempt can plausibly succeed. As in session polling, that is the
    /// transient HTTP statuses and any transport failure. Other statuses, malformed bodies,
    /// rejected requests and unsent requests are final.
    fn is_transient(self) -> bool {
        match self {
            Self::Http(status) => is_transient_status(status),
            Self::Timeout
            | Self::Dns
            | Self::Tls
            | Self::Connect
            | Self::Closed
            | Self::Network => true,
            Self::Body | Self::Rejected | Self::Unchecked => false,
        }
    }

    /// Classifies a failed send or body read. The `timeout`, `dns`, `tls` and `connect` stages
    /// come from the shared GFN transport classifier; discovery adds closed connections and
    /// invalid bodies.
    fn of(error: &reqwest::Error) -> Self {
        match crate::gfn::transport_failure(error) {
            Some("timeout") => Self::Timeout,
            Some("dns") => Self::Dns,
            Some("tls") => Self::Tls,
            Some(_) => Self::Connect,
            None if connection_closed(error) => Self::Closed,
            None if error.is_decode() => Self::Body,
            None => Self::Network,
        }
    }
}

/// Whether the connection was closed or reset under the request. hyper reports a pooled
/// keep-alive connection that the server closed first as "connection closed before message
/// completed".
fn connection_closed(error: &reqwest::Error) -> bool {
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        if cause.to_string().starts_with("connection closed") {
            return true;
        }
        source = match cause.downcast_ref::<std::io::Error>() {
            Some(io)
                if matches!(
                    io.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                ) =>
            {
                return true;
            }
            Some(io) => io.get_ref().map(|inner| inner as _),
            None => cause.source(),
        };
    }
    false
}

impl std::fmt::Display for FailureKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(status) => write!(formatter, "http={status}"),
            Self::Timeout => formatter.write_str("timeout"),
            Self::Dns => formatter.write_str("dns"),
            Self::Tls => formatter.write_str("tls"),
            Self::Connect => formatter.write_str("connect"),
            Self::Closed => formatter.write_str("closed"),
            Self::Body => formatter.write_str("body"),
            Self::Rejected => formatter.write_str("rejected"),
            Self::Network => formatter.write_str("network"),
            Self::Unchecked => formatter.write_str("unchecked"),
        }
    }
}

type Attempts = Vec<Result<(), FailureKind>>;

/// Bounded record of one discovery sweep for `current.log`. It names regions by their
/// CloudMatch metadata key and never holds URLs, tokens or error messages.
#[derive(Default)]
struct DiscoveryLog {
    server_info: Attempts,
    regions: Vec<String>,
    attempts: Mutex<Vec<Attempts>>,
}

impl DiscoveryLog {
    fn record(&self, region: usize, outcome: Result<(), FailureKind>) {
        if let Some(attempts) = self
            .attempts
            .lock()
            .expect("CloudMatch discovery log poisoned")
            .get_mut(region)
        {
            attempts.push(outcome);
        }
    }

    /// For example `serverInfo=ok regions=17 failed=1 retried=1 recovered=1
    /// failures=NP-AMS-03:closed#1`. Attempts are numbered from 1; a region that was never
    /// requested (deadline or cancellation) is reported as `unchecked`.
    fn summary(self) -> String {
        let attempts = self
            .attempts
            .into_inner()
            .expect("CloudMatch discovery log poisoned");
        let failures_of = |name: &str, attempts: &Attempts| {
            attempts
                .iter()
                .enumerate()
                .filter_map(|(attempt, outcome)| {
                    outcome
                        .err()
                        .map(|kind| format!("{name}:{kind}#{}", attempt + 1))
                })
                .collect::<Vec<_>>()
        };
        let mut failures = failures_of("serverInfo", &self.server_info);
        let (mut failed, mut retried, mut recovered) = (0, 0, 0);
        for (index, (name, attempts)) in self.regions.iter().zip(&attempts).enumerate() {
            let name = region_label(index, name);
            failed += usize::from(attempts.first().is_none_or(Result::is_err));
            retried += usize::from(attempts.len() > 1);
            recovered +=
                usize::from(attempts.len() > 1 && attempts.last().is_some_and(Result::is_ok));
            if attempts.is_empty() {
                failures.push(format!("{name}:unchecked#1"));
            }
            failures.extend(failures_of(&name, attempts));
        }
        let server_info = match self.server_info.as_slice() {
            [Ok(())] => "ok",
            [Err(_), Ok(())] => "recovered",
            _ => "failed",
        };
        let mut summary = format!(
            "serverInfo={server_info} regions={} failed={failed} retried={retried} recovered={recovered}",
            self.regions.len()
        );
        if !failures.is_empty() {
            let omitted = failures.len().saturating_sub(MAX_DISCOVERY_LOG_FAILURES);
            failures.truncate(MAX_DISCOVERY_LOG_FAILURES);
            if omitted > 0 {
                failures.push(format!("+{omitted}"));
            }
            summary.push_str(" failures=");
            summary.push_str(&failures.join(","));
        }
        summary
    }
}

/// Logs a region by its metadata key only when that key looks like a region identifier.
fn region_label(index: usize, name: &str) -> String {
    if (1..=24).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        name.to_owned()
    } else {
        format!("region{index}")
    }
}

fn discovery_failed() -> ServiceError {
    ServiceError {
        code: "session_discovery_failed",
        message: "Could not check all GeForce NOW regions for an existing session. Try again."
            .to_owned(),
    }
}

/// Returns the advertised regional endpoints with their metadata names, local region first.
fn regional_bases(payload: &Value) -> Vec<(String, Url)> {
    let metadata = payload["metaData"].as_array().cloned().unwrap_or_default();
    let value_for = |key: &str| {
        metadata.iter().find_map(|entry| {
            (entry["key"].as_str() == Some(key))
                .then(|| entry["value"].as_str().map(ToOwned::to_owned))
                .flatten()
        })
    };
    let mut names = Vec::new();
    if let Some(local) = value_for("local-region") {
        names.push(local);
    }
    names.extend(
        value_for("gfn-regions")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned),
    );
    let mut result = Vec::new();
    for name in names {
        if let Some(raw) = value_for(&name)
            && let Ok(base) = trusted_cloudmatch_base(&raw)
            && !result
                .iter()
                .any(|(_, existing): &(String, Url)| existing == &base)
        {
            result.push((name, base));
        }
    }
    result
}

fn normalize_ice_servers(session: &Value) -> Vec<Value> {
    let mut servers = session["iceServerConfiguration"]["iceServers"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| {
            let urls = if let Some(values) = entry["urls"].as_array() {
                values.clone()
            } else {
                entry["urls"].as_str().map(|value| vec![json!(value)])?
            };
            (!urls.is_empty()).then(|| {
                json!({"urls":urls,"username":entry["username"],"credential":entry["credential"]})
            })
        })
        .collect::<Vec<_>>();
    if servers.is_empty() {
        servers.push(json!({"urls":[DEFAULT_STUN_SERVER]}));
        servers.push(json!({"urls":["stun:stun.l.google.com:19302"]}));
        servers.push(json!({"urls":["stun:stun1.l.google.com:19302"]}));
    }
    servers
}

fn queue_position(session: &Value) -> Option<i64> {
    [
        &session["seatSetupInfo"]["queuePosition"],
        &session["queuePosition"],
        &session["sessionProgress"]["queuePosition"],
        &session["progressInfo"]["queuePosition"],
    ]
    .into_iter()
    .filter_map(value_i64)
    .find(|value| *value > 0)
}

fn first_string(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(ToOwned::to_owned)
        .or_else(|| value.as_i64().map(|value| value.to_string()))
        .or_else(|| {
            value
                .as_array()
                .and_then(|values| values.first())
                .and_then(first_string)
        })
        .filter(|value| !value.trim().is_empty())
}

fn value_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|value| i64::try_from(value).ok()))
        .or_else(|| value.as_str()?.parse().ok())
}

fn host_from_resource(resource: &str) -> Option<String> {
    let translated = resource
        .replacen("rtsps://", "https://", 1)
        .replacen("rtsp://", "http://", 1);
    Url::parse(&translated)
        .ok()?
        .host_str()
        .map(ToOwned::to_owned)
}

fn session_phase(status: i64) -> &'static str {
    match status {
        1 => "preparing",
        2 => "ready",
        3 => "streaming",
        4 | 5 => "paused",
        6 => "resuming",
        7 => "finished",
        status if status > 3 => "failed",
        _ => "requesting",
    }
}

fn cancelled_allocation() -> ServiceError {
    ServiceError {
        code: "cancelled",
        message: "Fresh allocation cancelled and cleaned up".to_owned(),
    }
}

fn delete_session(client: &Client, url: Url, headers: HeaderMap) -> Result<(), ServiceError> {
    let response = client
        .delete(url)
        .headers(headers)
        .timeout(Duration::from_secs(8))
        .send()
        .map_err(|error| network("Allocation cleanup failed", error))?;
    validate_delete_response("Allocation cleanup failed", response)
}

fn validate_delete_response(context: &str, response: Response) -> Result<(), ServiceError> {
    let status = response.status();
    if matches!(
        status,
        reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::NO_CONTENT
    ) {
        return Ok(());
    }
    if !status.is_success() {
        return Err(response_error(context, response));
    }
    let bytes = response.bytes().map_err(|error| network(context, error))?;
    if bytes.is_empty() {
        return Ok(());
    }
    let payload: Value = serde_json::from_slice(&bytes)
        .map_err(|_| upstream("Invalid session deletion response"))?;
    if payload.get("requestStatus").is_some() {
        validate_cloudmatch_response(context, status, Ok(payload), false)?;
    }
    Ok(())
}

fn requests_network_test(params: &Value, settings: &Value) -> bool {
    params["networkTest"]
        .as_bool()
        .or_else(|| settings["networkTest"].as_bool())
        .unwrap_or(false)
}

fn network_test_key_unavailable() -> ServiceError {
    ServiceError {
        code: "network-test-key-unavailable",
        message: "The session did not provision a network test HMAC key; refusing to probe without verified key material".to_owned(),
    }
}

fn acquire_network_test_session(
    client: &Client,
    base: &Url,
    token: &str,
    device_id: &str,
    params: &Value,
    settings: &Value,
) -> Value {
    match try_network_test_session(client, base, token, device_id, params, settings) {
        Ok(value) => value,
        Err(error) => json!({
            "status":"unavailable",
            "code":error.code,
            "error":error.message,
        }),
    }
}

fn network_test_display_profile(
    settings: &Value,
    params: &Value,
) -> crate::network_test::DisplayProfile {
    let (width, height) = parse_resolution(&setting_string(settings, "resolution", "1920x1080"));
    crate::network_test::DisplayProfile {
        width: u32::try_from(width).unwrap_or(1920),
        height: u32::try_from(height).unwrap_or(1080),
        fps: u32::try_from(crate::frame_rate::request_frame_rate(
            settings, params, width, height,
        ))
        .unwrap_or(60),
    }
}

fn try_network_test_session(
    client: &Client,
    base: &Url,
    token: &str,
    device_id: &str,
    params: &Value,
    settings: &Value,
) -> Result<Value, ServiceError> {
    let profile = network_test_display_profile(settings, params);
    let url = crate::network_test::nettest_url(base)?;
    let body = crate::network_test::allocation_body("GFN-PC", profile);
    let mut headers = cloudmatch_headers(token, device_id)?;
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    crate::requests::check()?;
    let response = client
        .post(url)
        .headers(headers)
        .timeout(NETWORK_TEST_REQUEST_TIMEOUT)
        .json(&body)
        .send()
        .map_err(|error| network("Network test session failed", error))?;
    let status = response.status();
    if response.content_length().unwrap_or(0) > MAXIMUM_NETWORK_TEST_RESPONSE_BYTES {
        return Err(ServiceError {
            code: "network-test-rejected",
            message: "Network test session response exceeded the size limit".to_owned(),
        });
    }
    let mut response = response;
    let mut body_bytes = Vec::new();
    response
        .by_ref()
        .take(MAXIMUM_NETWORK_TEST_RESPONSE_BYTES + 1)
        .read_to_end(&mut body_bytes)
        .map_err(|error| network("Network test session failed", error))?;
    if body_bytes.len() as u64 > MAXIMUM_NETWORK_TEST_RESPONSE_BYTES {
        return Err(ServiceError {
            code: "network-test-rejected",
            message: "Network test session response exceeded the size limit".to_owned(),
        });
    }
    let payload = serde_json::from_slice::<Value>(&body_bytes);
    if !status.is_success() {
        let detail = payload
            .ok()
            .and_then(|payload| {
                payload["requestStatus"]["statusDescription"]
                    .as_str()
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_default();
        return Err(ServiceError {
            code: if matches!(status.as_u16(), 401 | 403) {
                "network-test-unauthorized"
            } else {
                "network-test-rejected"
            },
            message: format!(
                "Network test session returned HTTP {} {detail}",
                status.as_u16()
            ),
        });
    }
    let payload = payload.map_err(|_| invalid("Network test session returned invalid JSON"))?;
    let session = crate::network_test::parse_allocation(&payload)?;
    let Some(key) = session.hmac_key.as_deref() else {
        return Err(network_test_key_unavailable());
    };
    crate::requests::check()?;
    let outcome = probe_network_test_path(&session, key)?;
    crate::requests::check()?;
    let Some(measured_datagram_bytes) = outcome.measured_datagram_bytes else {
        return Ok(json!({
            "status":"unmeasured",
            "probes":outcome.probes,
            "error":"No probe datagram was confirmed on the measured path",
        }));
    };
    Ok(json!({
        "status":"measured",
        "sessionId":session.session_id,
        "serverId":session.server_id,
        "zone":base.host_str().unwrap_or_default(),
        "address":session.address,
        "port":session.port,
        "secure":session.secure,
        "measuredDatagramBytes":measured_datagram_bytes,
        "probes":outcome.probes,
        "thresholds":{
            "bandwidthRecommendedMbps":session.thresholds.bandwidth_recommended_mbps,
            "bandwidthLimitMbps":session.thresholds.bandwidth_limit_mbps,
            "latencyRecommendedMs":session.thresholds.latency_recommended_ms,
            "latencyLimitMs":session.thresholds.latency_limit_ms,
            "packetLossRecommendedPct":session.thresholds.packet_loss_recommended_pct,
            "packetLossLimitPct":session.thresholds.packet_loss_limit_pct,
        },
    }))
}

fn probe_network_test_path(
    session: &crate::network_test::NetworkTestSession,
    key: &[u8],
) -> Result<crate::network_test::ProbeOutcome, ServiceError> {
    let peer = std::net::SocketAddr::new(session.address, session.port);
    let socket = UdpSocket::bind(if peer.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })
    .map_err(|_| invalid("Network test probe could not bind a UDP socket"))?;
    crate::network_test::probe_mtu(
        &socket,
        peer,
        key,
        session.session_id.as_bytes(),
        crate::network_test::PROBE_FLOOR_BYTES,
        crate::network_test::PROBE_CEILING_BYTES,
    )
}

fn session_token(auth: &AuthSession) -> &str {
    auth.tokens
        .id_token
        .as_deref()
        .unwrap_or(&auth.tokens.access_token)
}

fn parse_resolution(value: &str) -> (i64, i64) {
    value
        .split_once('x')
        .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)))
        .filter(|(width, height)| *width > 0 && *height > 0)
        .unwrap_or((1920, 1080))
}

fn setting_string(settings: &Value, key: &str, fallback: &str) -> String {
    settings[key]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}

fn setting_bool(settings: &Value, key: &str, fallback: bool) -> bool {
    settings[key].as_bool().unwrap_or(fallback)
}

fn resolved_cloud_gsync(settings: &Value) -> bool {
    match settings["nativeCloudGsyncMode"].as_str().unwrap_or("auto") {
        "disabled" => false,
        "forced" => true,
        _ => setting_bool(settings, "enableCloudGsync", false),
    }
}

fn codec_wire(value: &str) -> i64 {
    match value.to_ascii_lowercase().as_str() {
        "h264" => 1,
        "h265" | "hevc" => 2,
        "av1" => 3,
        // Zero delegates the final choice to CloudMatch, matching the
        // official native client. Explicit user choices remain pinned.
        _ => 0,
    }
}

fn color_quality_wire(value: &str) -> (i64, i64) {
    match value {
        "10bit_420" => (1, 0),
        "8bit_444" => (0, 1),
        "10bit_444" => (1, 1),
        _ => (0, 0),
    }
}

/// CloudMatch applies `clientTimezoneOffset` as local minus UTC in milliseconds, so
/// UTC-5 is sent as -18,000,000. The opposite sign puts the VM clock at UTC+5.
fn client_timezone_offset_ms(offset: chrono::FixedOffset) -> i64 {
    i64::from(offset.local_minus_utc()) * 1000
}

fn app_launch_mode(params: &Value) -> i64 {
    match params["appLaunchMode"].as_str() {
        Some("gamepadFriendly") => 2,
        Some("touchFriendly") => 3,
        _ => 1,
    }
}

fn platform_name(settings: &Value) -> &'static str {
    if setting_bool(settings, "identifyAsSteamDeck", false) {
        "SteamOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "MacOSX"
    } else {
        "Linux"
    }
}

fn device_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "WINDOWS"
    } else if cfg!(target_os = "macos") {
        "MACOS"
    } else {
        "LINUX"
    }
}

fn device_type() -> &'static str {
    "DESKTOP"
}

fn device_make() -> &'static str {
    if cfg!(target_os = "macos") {
        "Apple"
    } else {
        "UNKNOWN"
    }
}

fn device_model() -> &'static str {
    "UNKNOWN"
}

fn bifrost_user_agent() -> String {
    let platform = if cfg!(target_os = "windows") {
        "Windows NT 10.0"
    } else if cfg!(target_os = "macos") {
        "MacOSX"
    } else {
        "Linux"
    };
    format!("GFN-PC/30.0 ({platform}) BifrostClientSDK/4.9 (38495286)")
}

fn random_uuid() -> String {
    let mut bytes = [0_u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

fn read_cleanup_record(reader: impl Read) -> Option<Value> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_CLEANUP_RECORD_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CLEANUP_RECORD_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn save_record(path: &std::path::Path, record: &impl serde::Serialize) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(&serde_json::to_vec(record)?)?;
    file.sync_all()?;
    std::fs::rename(temporary, path)?;
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

fn remove_record(path: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

fn unresolved_allocation() -> ServiceError {
    ServiceError {
        code: "session_allocation_unresolved",
        message: "The cloud allocation outcome is unknown. Rediscover sessions with the original account before starting another game.".into(),
    }
}

fn allocation_in_progress() -> ServiceError {
    ServiceError {
        code: "session_update_busy",
        message: "A fresh allocation is already in progress. Wait for it to finish before starting another game.".to_owned(),
    }
}

fn invalid(message: impl Into<String>) -> ServiceError {
    ServiceError {
        code: "invalid_params",
        message: message.into(),
    }
}

fn upstream(message: impl Into<String>) -> ServiceError {
    ServiceError {
        code: "upstream_error",
        message: message.into(),
    }
}

fn network(context: &str, error: impl std::fmt::Display) -> ServiceError {
    ServiceError {
        code: "network_error",
        message: format!("{context}: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_create_retains_unresolved_ownership_across_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pending-session-cleanup.json");
        let (base, server) = session_server(
            vec![(200, json!({"requestStatus":{"statusCode":1},"session":{}}))],
            |_| {},
        );
        let client = Client::new();
        let service = CloudMatchService::with_cleanup_path(client.clone(), path.clone());
        let result = service.create_at(
            &json!({"appId":"123"}),
            &json!({}),
            &conflict_auth(),
            "device",
            || Ok((client, base)),
        );
        server.join().unwrap();
        assert_eq!(result.unwrap_err().code, "session_allocation_unresolved");
        assert_eq!(
            service.finish_create("", false).unwrap_err().code,
            "session_allocation_unresolved"
        );
        assert_eq!(
            service.admit_create().err().unwrap().code,
            "session_allocation_recovery_required"
        );
        drop(service);
        let restarted = CloudMatchService::with_cleanup_path(Client::new(), path);
        assert_eq!(
            restarted.admit_create().err().unwrap().code,
            "session_allocation_recovery_required"
        );
        assert_eq!(
            restarted.finish_create("unrelated", true).unwrap_err().code,
            "session_allocation_unresolved"
        );
    }

    #[test]
    fn lost_create_responses_never_release_a_remotely_allocated_seat_obligation() {
        use std::io::{BufRead, BufReader, Write};
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        for mode in [
            "dropped",
            "truncated",
            "invalid-json",
            "cancelled-truncated",
        ] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("pending-session-cleanup.json");
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
            let allocated = Arc::new(AtomicBool::new(false));
            let remote = allocated.clone();
            let requests = Arc::new(crate::requests::Requests::default());
            let permit = requests.admit("create", "session.create").unwrap();
            let remote_requests = requests.clone();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("POST /v2/session?"));
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                reader.read_exact(&mut vec![0; length]).unwrap();
                remote.store(true, Ordering::Release);
                if mode == "cancelled-truncated" {
                    remote_requests.cancel("create");
                }
                if mode == "dropped" {
                    return;
                }
                let body = if mode == "invalid-json" {
                    "not JSON"
                } else {
                    "{\"requestStatus\":{\"statusCode\":1},\"session\":{\"sessionId\":\"allocated-seat\""
                };
                let length = body.len() + if mode == "invalid-json" { 0 } else { 100 };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
                )
                .unwrap();
            });
            let client = Client::builder()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap();
            let service = CloudMatchService::with_cleanup_path(client.clone(), path.clone());
            let result = crate::requests::scope(permit.token.clone(), || {
                service.create_at(
                    &json!({"appId":"123"}),
                    &json!({}),
                    &conflict_auth(),
                    "device",
                    || Ok((client, base)),
                )
            });
            server.join().unwrap();
            assert!(allocated.load(Ordering::Acquire));
            assert_eq!(
                result.unwrap_err().code,
                "session_allocation_unresolved",
                "{mode}"
            );
            assert_eq!(
                service
                    .finish_create("allocated-seat", false)
                    .unwrap_err()
                    .code,
                "session_allocation_unresolved"
            );
            assert!(service.active()["session"].is_null());
            assert_eq!(
                service.admit_create().err().unwrap().code,
                "session_allocation_recovery_required"
            );
            let restarted = CloudMatchService::with_cleanup_path(Client::new(), path);
            assert_eq!(
                restarted.admit_create().err().unwrap().code,
                "session_allocation_recovery_required"
            );
        }
    }

    #[test]
    fn unresolved_recovery_requires_matching_identity_live_route_and_complete_absence() {
        for scenario in [
            "absent",
            "known-absent-among-other-seats",
            "known-present",
            "known-wrong-account",
            "other-seat",
            "wrong-account",
            "wrong-device",
            "wrong-provider",
            "forged-route",
            "queue-absent",
            "queue-present",
            "queue-unreachable",
            "queue-non-nvidia",
            "partial",
            "malformed",
        ] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("pending-session-cleanup.json");
            let mut auth = conflict_auth();
            if scenario.starts_with("queue-") && scenario != "queue-non-nvidia" {
                auth.provider.idp_id = crate::gfn::DEFAULT_IDP_ID.into();
            }
            let record = UnresolvedAllocation {
                owner: (auth.provider.idp_id.clone(), auth.user.user_id.clone()),
                provider_code: auth.provider.code.clone(),
                provider_base: crate::gfn::effective_provider_url(&auth.provider),
                allocation_base: match scenario {
                    "forged-route" => "https://attacker.example".into(),
                    scenario if scenario.starts_with("queue-") => {
                        "https://np-usw-01.cloudmatchbeta.nvidiagrid.net".into()
                    }
                    _ => DEFAULT_STREAMING_BASE.trim_end_matches('/').into(),
                },
                device_id: "device".into(),
                session_id: scenario.starts_with("known-").then(|| "seat".into()),
            };
            save_record(&path.with_file_name("unresolved-allocation.json"), &record).unwrap();
            let sessions = match scenario {
                "other-seat" | "known-absent-among-other-seats" => {
                    json!([{"sessionId":"unrelated-seat","status":3}])
                }
                "known-present" | "queue-present" => json!([{"sessionId":"seat","status":3}]),
                "malformed" => json!([{"sessionId":"missing-status"}]),
                _ => json!([]),
            };
            let mut replies = vec![
                (
                    if scenario == "partial" { 503 } else { 200 },
                    json!({"metaData":[]}),
                ),
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"sessions":sessions}),
                ),
            ];
            if scenario.starts_with("queue-") && scenario != "queue-non-nvidia" {
                replies.push((
                    if scenario == "queue-unreachable" {
                        503
                    } else {
                        200
                    },
                    json!({"requestStatus":{"statusCode":1},"sessions":[]}),
                ));
            }
            let expected_requests = replies.len();
            let request_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let server_count = request_count.clone();
            let (base, server) = session_server(replies, move |_| {
                server_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            });
            let mut service = CloudMatchService::with_cleanup_path(Client::new(), path.clone());
            service.set_test_control_base(base);
            let mut current = auth.clone();
            if matches!(scenario, "wrong-account" | "known-wrong-account") {
                current.user.user_id = "other".into();
            }
            if scenario == "wrong-provider" {
                current.provider.idp_id = "other".into();
            }
            let result = service.remote_sessions(
                &json!({}),
                &json!({}),
                &current,
                if scenario == "wrong-device" {
                    "other-device"
                } else {
                    "device"
                },
            );
            if matches!(scenario, "partial" | "malformed" | "queue-unreachable") {
                assert_eq!(result.unwrap_err().code, "session_discovery_failed");
            } else {
                result.unwrap();
            }
            assert_eq!(
                request_count.load(std::sync::atomic::Ordering::Relaxed),
                expected_requests,
                "{scenario}"
            );
            let received = server.join().unwrap();
            assert!(received.iter().all(|request| request.starts_with("GET ")));
            let resolved = matches!(
                scenario,
                "absent" | "known-absent-among-other-seats" | "queue-absent"
            );
            assert_eq!(service.admit_create().is_ok(), resolved, "{scenario}");
            assert_eq!(
                !path.with_file_name("unresolved-allocation.json").exists(),
                resolved
            );
        }
    }

    #[test]
    fn allocation_recovery_record_must_be_saved_before_post() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir(directory.path().join("unresolved-allocation.json")).unwrap();
        let client = Client::new();
        let service = CloudMatchService::with_cleanup_path(
            client.clone(),
            directory.path().join("cleanup.json"),
        );
        let result = service.create_at(
            &json!({"appId":"123"}),
            &json!({}),
            &conflict_auth(),
            "device",
            || Ok((client, Url::parse("http://127.0.0.1:1/").unwrap())),
        );
        assert_eq!(result.unwrap_err().code, "session_provenance_unavailable");
        assert!(service.unresolved.lock().unwrap().is_none());
    }

    #[test]
    fn cleanup_absence_requires_complete_discovery_and_durable_record_removal() {
        for scenario in ["partial", "remove-failure"] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("pending-session-cleanup.json");
            let auth = conflict_auth();
            let record = json!({"sessionId":"seat","streamingBaseUrl":"https://attacker.example/",
                "owner":[auth.provider.idp_id,auth.user.user_id],"cleanupPending":true});
            save_record(&path, &record).unwrap();
            let mut replies = if scenario == "partial" {
                vec![
                    (
                        200,
                        json!({"metaData":[{"key":"gfn-regions","value":"other"},
                    {"key":"other","value":"https://other.nvidiagrid.net/"}]}),
                    ),
                    (
                        200,
                        json!({"requestStatus":{"statusCode":1},"sessions":[{"sessionId":"unrelated","status":3}]}),
                    ),
                    (503, json!({})),
                ]
            } else {
                vec![
                    (200, json!({"metaData":[]})),
                    (200, json!({"requestStatus":{"statusCode":1},"sessions":[]})),
                ]
            };
            replies.extend(vec![
                (200, json!({"metaData":[]})),
                (200, json!({"requestStatus":{"statusCode":1},"sessions":[]})),
            ]);
            let (base, server) = session_server(replies, |_| {});
            let mut service = CloudMatchService::with_cleanup_path(Client::new(), path.clone());
            service.set_test_control_base(base);
            if scenario == "remove-failure" {
                std::fs::remove_file(&path).unwrap();
                std::fs::create_dir(&path).unwrap();
            }
            let result = service.remote_sessions(&json!({}), &json!({}), &auth, "device");
            if scenario == "remove-failure" {
                assert_eq!(result.unwrap_err().code, "session_cleanup_pending");
                std::fs::remove_dir(&path).unwrap();
                save_record(&path, &record).unwrap();
            } else {
                let result = result.unwrap();
                assert!(
                    result["sessions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|session| session["sessionId"] == "seat"
                            && session["cleanupPending"] == true)
                );
            }
            assert!(path.exists());
            assert_eq!(
                service.admit_create().err().unwrap().code,
                "session_cleanup_pending"
            );
            service
                .remote_sessions(&json!({}), &json!({}), &auth, "device")
                .unwrap();
            assert!(!path.exists());
            assert!(service.admit_create().is_ok());
            assert!(
                server
                    .join()
                    .unwrap()
                    .iter()
                    .all(|request| request.starts_with("GET "))
            );
        }
    }

    #[test]
    fn cancelled_claim_get_never_hands_over_or_publishes() {
        let requests = std::sync::Arc::new(crate::requests::Requests::default());
        let permit = requests.admit("claim", "session.claim").unwrap();
        let cancellation = requests.clone();
        let (base, server) = session_server(
            vec![(
                200,
                json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"seat","status":3}}),
            )],
            move |index| {
                if index == 0 {
                    cancellation.cancel("claim");
                }
            },
        );
        let mut service = CloudMatchService::new(Client::new());
        service.set_test_control_base(base);
        let result = crate::requests::scope(permit.token.clone(), || {
            service.claim(
                &json!({"sessionId":"seat"}),
                &json!({}),
                &conflict_auth(),
                "device",
            )
        });
        assert_eq!(result.unwrap_err().code, "cancelled");
        assert!(service.active()["session"].is_null());
        assert_eq!(server.join().unwrap().len(), 1);
    }

    #[test]
    fn failed_attach_provenance_does_not_install_an_ownerless_active_seat() {
        for mode in [AttachMode::Claim, AttachMode::Reconcile] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("pending-session-cleanup.json");
            std::fs::create_dir(directory.path().join("webrtc-session.json")).unwrap();
            let payload = json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"seat","status":2,
                "sessionRequestData":{"metaData":[{"key":"GSStreamerType","value":"WebRTC"}]}}});
            let mut replies = vec![(200, payload)];
            if mode == AttachMode::Claim {
                replies.push((200, json!({"requestStatus":{"statusCode":1}})));
            }
            let (base, server) = session_server(replies, |_| {});
            let mut service = CloudMatchService::with_cleanup_path(Client::new(), path);
            service.set_test_control_base(base);
            let result = service.attach(
                &json!({"sessionId":"seat"}),
                &json!({"webrtcCompatibilityMode":"on"}),
                &conflict_auth(),
                "device",
                mode,
                || Ok(()),
            );
            assert_eq!(result.unwrap_err().code, "session_provenance_unavailable");
            assert!(service.active()["session"].is_null());
            server.join().unwrap();
        }
    }

    fn session_server(
        replies: Vec<(u16, Value)>,
        on_request: impl Fn(usize) + Send + 'static,
    ) -> (Url, thread::JoinHandle<Vec<String>>) {
        session_server_with_capture(replies, on_request, false)
    }

    fn session_server_with_capture(
        replies: Vec<(u16, Value)>,
        on_request: impl Fn(usize) + Send + 'static,
        capture_details: bool,
    ) -> (Url, thread::JoinHandle<Vec<String>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let worker = thread::spawn(move || {
            let mut requests = Vec::new();
            for (index, (status, body)) in replies.into_iter().enumerate() {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut request = line;
                let mut line = String::new();
                let mut length = 0;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if capture_details {
                        request.push_str(&line);
                    }
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut payload = vec![0; length];
                reader.read_exact(&mut payload).unwrap();
                if capture_details {
                    request.push_str(std::str::from_utf8(&payload).unwrap());
                    requests.push(request);
                } else {
                    requests.push(request.trim().to_owned());
                }
                on_request(index);
                let body = body.to_string();
                write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            requests
        });
        (base, worker)
    }

    #[test]
    fn create_and_claim_use_exact_independent_language_query_pairs() {
        for (game, keyboard, expected_game, expected_keyboard) in [
            ("de_DE", "de-DE", "de_DE", "de-DE"),
            ("es_419", "de-DE", "es_419", "de-DE"),
            ("zh_Hant_TW", "ja-JP", "zh_Hant_TW", "ja-106"),
            ("system", "es-ES", "en_US", "es-ES_tradnl"),
            ("uk_UA", "uk-UA", "uk_UA", "uk-UA"),
        ] {
            let settings =
                json!({"appLanguage":"fr", "gameLanguage":game, "keyboardLayout":keyboard});
            let (base, server) = session_server(
                vec![
                    (
                        200,
                        json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"A","status":1}}),
                    ),
                    (204, json!({})),
                    (
                        200,
                        json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"B","status":2}}),
                    ),
                    (200, json!({"requestStatus":{"statusCode":1}})),
                ],
                |_| {},
            );
            let client = Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap();
            let mut service = CloudMatchService::new(client.clone());
            let created = service
                .create_at(
                    &json!({"appId":"123"}),
                    &settings,
                    &conflict_auth(),
                    "device",
                    || Ok((client, base.clone())),
                )
                .unwrap();
            assert_eq!(created["session"]["keyboardLayout"], expected_keyboard);
            service.finish_create("A", false).unwrap();
            service.set_test_control_base(base);
            let claimed = service
                .claim(
                    &json!({"sessionId":"B"}),
                    &settings,
                    &conflict_auth(),
                    "device",
                )
                .unwrap();
            assert_eq!(claimed["session"]["keyboardLayout"], expected_keyboard);
            let received = server.join().unwrap();
            assert_eq!(received.len(), 4);
            for index in [0, 3] {
                let target = received[index].split_whitespace().nth(1).unwrap();
                let url = Url::parse(&format!("https://fixture.invalid{target}")).unwrap();
                let pairs: std::collections::HashMap<_, _> = url.query_pairs().collect();
                assert_eq!(pairs["languageCode"], expected_game);
                assert_eq!(pairs["keyboardLayout"], expected_keyboard);
                assert_eq!(pairs.len(), 2);
            }
            assert!(received[0].starts_with("POST "));
            assert!(received[1].starts_with("DELETE /v2/session/A"));
            assert!(received[3].starts_with("PUT /v2/session/B?"));
        }
    }

    #[test]
    fn claim_changes_keyboard_layout_only_after_an_accepted_resume() {
        for (status, request_status, accepted) in [
            (200, json!({"statusCode":1}), true),
            (200, json!({"statusCode":"1"}), true),
            (200, json!({"statusCode":34}), false),
            (400, json!({"statusCode":34}), false),
            (409, json!({"statusCode":"34"}), false),
            (
                500,
                json!({"statusCode":0,"statusDescription":"SESSION_NOT_PAUSED"}),
                false,
            ),
        ] {
            for previous_layout in [Some("en-US"), None] {
                let ready = json!({"requestStatus":{"statusCode":1},"session":{
                    "sessionId":"A","status":3,
                    "connectionInfo":[{"usage":16,"ip":"127.0.0.1","port":47999}]
                }});
                let (fixture, server) = session_server(
                    vec![
                        (200, ready.clone()),
                        (status, json!({"requestStatus":request_status})),
                        (200, ready),
                    ],
                    |_| {},
                );
                let client = Client::builder()
                    .timeout(Duration::from_secs(5))
                    .build()
                    .unwrap();
                let mut service = CloudMatchService::new(client.clone());
                service.set_test_control_base(fixture);
                let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
                let mut previous = json!({"sessionId":"A","status":3,
                    "keyboardLayout":previous_layout});
                service
                    .store_active(&mut previous, &base, "auto", "123", client)
                    .unwrap();
                let settings = json!({"gameLanguage":"de_DE","keyboardLayout":"de-DE"});
                let claimed = service
                    .claim(
                        &json!({"sessionId":"A"}),
                        &settings,
                        &conflict_auth(),
                        "device",
                    )
                    .unwrap();
                let polled = service
                    .poll(&json!({"sessionId":"A"}), &conflict_auth(), "device")
                    .unwrap();
                let received = server.join().unwrap();
                let expected = if accepted {
                    json!("de-DE")
                } else {
                    json!(previous_layout)
                };
                assert_eq!(claimed["session"]["keyboardLayout"], expected);
                assert_eq!(polled["session"]["keyboardLayout"], expected);
                assert_eq!(claimed["session"]["resumePending"], true);
                assert_eq!(polled["session"]["resumePending"], false);
                assert!(
                    received[1]
                        .starts_with("PUT /v2/session/A?keyboardLayout=de-DE&languageCode=de_DE ")
                );
            }
        }
    }

    #[test]
    fn concurrent_create_is_rejected_before_network_and_cannot_replace_handoff_owner() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc,
        };
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (base, server) = session_server(
            vec![
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"A","status":1}}),
                ),
                (204, json!({})),
            ],
            move |index| {
                if index == 0 {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
            },
        );
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let service = CloudMatchService::new(client.clone());
        let connection_calls = AtomicUsize::new(0);
        let (result_tx, result_rx) = mpsc::channel();
        thread::scope(|scope| {
            let first = scope.spawn(|| {
                service.create_at(
                    &json!({"appId":"123"}),
                    &json!({}),
                    &conflict_auth(),
                    "device",
                    || {
                        connection_calls.fetch_add(1, Ordering::SeqCst);
                        Ok((client.clone(), base.clone()))
                    },
                )
            });
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            scope.spawn(|| {
                result_tx
                    .send(service.create_at(
                        &json!({"appId":"456"}),
                        &json!({}),
                        &conflict_auth(),
                        "device",
                        || {
                            connection_calls.fetch_add(1, Ordering::SeqCst);
                            Ok((client.clone(), base.clone()))
                        },
                    ))
                    .unwrap();
            });
            let second = result_rx.recv_timeout(Duration::from_secs(2));
            release_tx.send(()).unwrap();
            assert_eq!(
                second
                    .expect("another create must not wait for the delayed POST")
                    .unwrap_err()
                    .code,
                "session_update_busy"
            );
            assert_eq!(first.join().unwrap().unwrap()["session"]["sessionId"], "A");
        });
        assert_eq!(connection_calls.load(Ordering::SeqCst), 1);
        let second = service.create_at(
            &json!({"appId":"456"}),
            &json!({}),
            &conflict_auth(),
            "device",
            || panic!("an unaccepted allocation must keep its reservation"),
        );
        assert_eq!(second.unwrap_err().code, "session_update_busy");
        service.finish_create("B", false).unwrap();
        assert_eq!(
            service.fresh.lock().unwrap().as_ref().unwrap().info["sessionId"],
            "A"
        );
        {
            let _cleanup = service.fresh.lock().unwrap();
            assert_eq!(
                service
                    .create_at(
                        &json!({"appId":"456"}),
                        &json!({}),
                        &conflict_auth(),
                        "device",
                        || { panic!("allocation admission must not wait for a cleanup lock") }
                    )
                    .unwrap_err()
                    .code,
                "session_update_busy"
            );
        }
        service.finish_create("A", false).unwrap();
        assert!(service.fresh.lock().unwrap().is_none());
        let received = server.join().unwrap();
        assert_eq!(received.len(), 2);
        assert!(received[0].starts_with("POST /v2/session?"));
        assert_eq!(received[1], "DELETE /v2/session/A HTTP/1.1");
    }

    #[test]
    fn pre_id_failures_release_allocation_admission_for_the_next_attempt() {
        let (base, server) = session_server(
            vec![
                (503, json!({})),
                (200, json!({"requestStatus":{"statusCode":4}})),
                (200, json!({"requestStatus":{"statusCode":1},"session":{}})),
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"A","status":1}}),
                ),
            ],
            |_| {},
        );
        let client = Client::new();
        let service = CloudMatchService::new(client.clone());
        let requests = std::sync::Arc::new(crate::requests::Requests::default());
        let permit = requests.admit("cancelled", "session.create").unwrap();
        requests.cancel("cancelled");
        let cancelled = crate::requests::scope(permit.token.clone(), || {
            service.create_at(
                &json!({"appId":"123"}),
                &json!({}),
                &conflict_auth(),
                "device",
                || panic!("cancelled admission cannot resolve an endpoint"),
            )
        });
        assert_eq!(cancelled.unwrap_err().code, "cancelled");
        assert!(service.allocation_admission.try_lock().is_ok());
        let preparing = requests.admit("preparing", "session.create").unwrap();
        let cancelled = crate::requests::scope(preparing.token.clone(), || {
            service.create_at(
                &json!({"appId":"123"}),
                &json!({}),
                &conflict_auth(),
                "device",
                || {
                    requests.cancel("preparing");
                    Ok((client.clone(), base.clone()))
                },
            )
        });
        assert_eq!(cancelled.unwrap_err().code, "cancelled");
        assert!(service.allocation_admission.try_lock().is_ok());
        let unavailable = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let unavailable_base =
            Url::parse(&format!("http://{}/", unavailable.local_addr().unwrap())).unwrap();
        let timed_client = Client::builder()
            .timeout(Duration::from_millis(20))
            .build()
            .unwrap();
        assert_eq!(
            service
                .create_at(
                    &json!({"appId":"123"}),
                    &json!({}),
                    &conflict_auth(),
                    "device",
                    || { Ok((timed_client, unavailable_base)) }
                )
                .unwrap_err()
                .code,
            "session_allocation_unresolved"
        );
        assert!(service.allocation_admission.try_lock().is_ok());
        assert!(service.fresh.lock().unwrap().is_none());
        assert_eq!(
            service.admit_create().err().unwrap().code,
            "session_allocation_recovery_required"
        );
        let mut service = CloudMatchService::new(client.clone());
        assert!(
            service
                .create_at(
                    &json!({"appId":"123"}),
                    &json!({}),
                    &conflict_auth(),
                    "device",
                    || { Err(invalid("fixture connection preparation failure")) }
                )
                .is_err()
        );
        assert!(
            service
                .create_at(&json!({}), &json!({}), &conflict_auth(), "device", || {
                    Ok((client.clone(), base.clone()))
                })
                .is_err()
        );
        for code in [
            "session_allocation_unresolved",
            "session_error",
            "session_allocation_unresolved",
        ] {
            assert_eq!(
                service
                    .create_at(
                        &json!({"appId":"123"}),
                        &json!({}),
                        &conflict_auth(),
                        "device",
                        || { Ok((client.clone(), base.clone())) }
                    )
                    .unwrap_err()
                    .code,
                code
            );
            assert!(service.allocation_admission.try_lock().is_ok());
            assert!(service.fresh.lock().unwrap().is_none());
            if code == "session_allocation_unresolved" {
                assert_eq!(
                    service.admit_create().err().unwrap().code,
                    "session_allocation_recovery_required"
                );
                assert_eq!(service.finish_create("", false).unwrap_err().code, code);
                service = CloudMatchService::new(client.clone());
            } else {
                assert!(service.admit_create().is_ok());
            }
        }
        let result = service
            .create_at(
                &json!({"appId":"123"}),
                &json!({}),
                &conflict_auth(),
                "device",
                || Ok((client.clone(), base.clone())),
            )
            .unwrap();
        assert_eq!(result["session"]["sessionId"], "A");
        service.finish_create("A", true).unwrap();
        let received = server.join().unwrap();
        assert_eq!(received.len(), 4);
        assert!(
            received[..4]
                .iter()
                .all(|request| request.starts_with("POST /v2/session?"))
        );
    }

    #[test]
    fn cleanup_record_reader_bounds_consumption_before_parsing() {
        struct EndlessReader(usize);
        impl Read for EndlessReader {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                self.0 += buffer.len();
                buffer.fill(b' ');
                Ok(buffer.len())
            }
        }
        let mut endless = EndlessReader(0);
        assert!(read_cleanup_record(&mut endless).is_none());
        assert_eq!(endless.0, MAX_CLEANUP_RECORD_BYTES + 1);
        let mut boundary = vec![b' '; MAX_CLEANUP_RECORD_BYTES];
        boundary[..2].copy_from_slice(b"{}");
        assert_eq!(read_cleanup_record(boundary.as_slice()), Some(json!({})));
        assert!(read_cleanup_record(b"not JSON".as_slice()).is_none());
    }

    #[test]
    fn fresh_allocation_uses_validated_response_control_host() {
        for (control, expected) in [
            (
                json!({"ip":"control.partner.example","port":443}),
                "https://control.partner.example/",
            ),
            (
                json!({"ip":"forwarded.partner.example"}),
                "https://forwarded.partner.example/",
            ),
            (json!({"ip":"localhost","port":443}), ""),
            (json!({"ip":"control.partner.example","port":8443}), ""),
            (json!({"ip":"https://user@control.partner.example"}), ""),
            (Value::Null, ""),
        ] {
            let (base, server) = session_server(
                vec![(
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{
                        "sessionId":"fresh-seat","status":1,"sessionControlInfo":control
                    }}),
                )],
                |_| {},
            );
            let client = Client::new();
            let service = CloudMatchService::new(client.clone());
            let result = service
                .create_at(
                    &json!({"appId":"123"}),
                    &json!({}),
                    &conflict_auth(),
                    "device",
                    || Ok((client, base.clone())),
                )
                .unwrap();
            assert_eq!(
                result["session"]["streamingBaseUrl"],
                if expected.is_empty() {
                    base.origin().ascii_serialization()
                } else {
                    expected.trim_end_matches('/').to_owned()
                }
            );
            assert_eq!(
                service
                    .fresh
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .base
                    .as_str(),
                if expected.is_empty() {
                    base.as_str()
                } else {
                    expected
                }
            );
            service.finish_create("fresh-seat", true).unwrap();
            assert_eq!(server.join().unwrap().len(), 1);
        }
    }

    #[test]
    fn cancelled_allocation_retries_response_control_host_and_persists_guarded_cleanup() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pending-session-cleanup.json");
        let requests = std::sync::Arc::new(crate::requests::Requests::default());
        let permit = requests.admit("create", "session.create").unwrap();
        let (base, post_server) = session_server(
            vec![(
                200,
                json!({"requestStatus":{"statusCode":1},"session":{
                    "sessionId":"fresh-seat","status":1,
                    "sessionControlInfo":{"ip":"203.0.113.20","port":443}
                }}),
            )],
            move |_| requests.cancel("create"),
        );
        let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_base = format!("http://{}", proxy.local_addr().unwrap());
        let proxy_server = thread::spawn(move || {
            use std::io::{BufRead, BufReader, Write};
            let mut targets = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = proxy.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                targets.push(line.trim().to_owned());
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    assert!(!line.to_ascii_lowercase().starts_with("authorization:"));
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
            targets
        });
        let client = Client::builder()
            .proxy(reqwest::Proxy::https(&proxy_base).unwrap())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let service = CloudMatchService::with_cleanup_path(client.clone(), path.clone());
        let result = crate::requests::scope(permit.token.clone(), || {
            service.create_at(
                &json!({"appId":"123"}),
                &json!({}),
                &conflict_auth(),
                "device",
                || Ok((client, base)),
            )
        });
        assert_eq!(result.unwrap_err().code, "session_cleanup_pending");
        assert_eq!(
            service
                .fresh
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .base
                .as_str(),
            "https://203.0.113.20/"
        );
        assert!(service.active()["session"].is_null());
        assert_eq!(
            service.discovered.lock().unwrap()["fresh-seat"]["cleanupPending"],
            true
        );
        assert_eq!(
            service.finish_create("fresh-seat", false).unwrap_err().code,
            "session_cleanup_pending"
        );
        assert_eq!(
            service.retained_cleanup.lock().unwrap().as_ref().unwrap()["streamingBaseUrl"],
            "https://203.0.113.20"
        );
        let persisted: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(persisted["streamingBaseUrl"], "https://203.0.113.20");
        let restarted = CloudMatchService::with_cleanup_path(Client::new(), path);
        let pending = restarted.pending_cleanup(&conflict_auth()).unwrap();
        assert_eq!(pending["sessionId"], "fresh-seat");
        assert!(pending["streamingBaseUrl"].is_null());
        assert_eq!(pending["cleanupEndpointUnverified"], true);
        assert_eq!(
            restarted.admit_create().err().unwrap().code,
            "session_cleanup_pending"
        );
        assert_eq!(post_server.join().unwrap().len(), 1);
        assert_eq!(
            proxy_server.join().unwrap(),
            [
                "CONNECT 203.0.113.20:443 HTTP/1.1",
                "CONNECT 203.0.113.20:443 HTTP/1.1",
            ]
        );
    }

    #[test]
    fn cancelled_fresh_post_is_compensated_without_resume() {
        let requests = std::sync::Arc::new(crate::requests::Requests::default());
        let permit = requests.admit("create", "session.create").unwrap();
        let mut replies = vec![(
            200,
            json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"fresh-seat","status":1}}),
        )];
        replies.push((204, json!({})));
        let (base, server) = session_server(replies, move |index| {
            if index == 0 {
                requests.cancel("create");
            }
        });
        let client = Client::new();
        let service = CloudMatchService::new(client.clone());
        let result = crate::requests::scope(permit.token.clone(), || {
            service.create_at(
                &json!({"appId":"123"}),
                &json!({}),
                &conflict_auth(),
                "device",
                || Ok((client, base)),
            )
        });
        assert_eq!(result.unwrap_err().code, "cancelled");
        let received = server.join().unwrap();
        assert!(received[0].starts_with("POST /v2/session?"));
        assert_eq!(received.len(), 2);
        assert_eq!(
            received.last().unwrap(),
            "DELETE /v2/session/fresh-seat HTTP/1.1"
        );
        assert!(service.active()["session"].is_null());
        assert!(service.fresh.lock().unwrap().is_none());
    }

    #[test]
    fn unaccepted_allocation_retains_failed_cleanup_and_retries_exact_seat() {
        let directory = tempfile::tempdir().unwrap();
        let cleanup_path = directory.path().join("pending-session-cleanup.json");
        let (base, server) = session_server(
            vec![
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"fresh-seat","status":1}}),
                ),
                (503, json!({})),
                (404, json!({})),
            ],
            |_| {},
        );
        let client = Client::new();
        let service = CloudMatchService::with_cleanup_path(client.clone(), cleanup_path.clone());
        let result = service
            .create_at(
                &json!({"appId":"123"}),
                &json!({}),
                &conflict_auth(),
                "device",
                || Ok((client.clone(), base.clone())),
            )
            .unwrap();
        assert_eq!(result["session"]["sessionId"], "fresh-seat");
        assert_eq!(
            service.finish_create("fresh-seat", false).unwrap_err().code,
            "session_cleanup_pending"
        );
        assert!(service.active()["session"].is_null());
        assert_eq!(
            service.discovered.lock().unwrap()["fresh-seat"]["cleanupPending"],
            true
        );
        assert!(cleanup_path.exists());
        assert_eq!(
            service
                .stop(
                    &json!({"sessionId":"fresh-seat"}),
                    &json!({}),
                    &conflict_auth(),
                    "device"
                )
                .unwrap_err()
                .code,
            "session_cleanup_pending"
        );
        assert_eq!(
            service
                .create_at(
                    &json!({"appId":"456"}),
                    &json!({}),
                    &conflict_auth(),
                    "device",
                    || Ok((client, base))
                )
                .unwrap_err()
                .code,
            "session_cleanup_pending"
        );
        service.finish_create("other-seat", false).unwrap();
        assert!(service.fresh.lock().unwrap().is_some());
        service.finish_create("fresh-seat", false).unwrap();
        assert!(!cleanup_path.exists());
        assert!(service.fresh.lock().unwrap().is_none());
        assert!(service.discovered.lock().unwrap().is_empty());
        let received = server.join().unwrap();
        assert_eq!(received.len(), 3);
        assert_eq!(received[1], received[2]);
    }

    #[test]
    fn accepted_allocation_is_not_deleted_and_unrelated_terminal_keeps_active_slot() {
        let (base, server) = session_server(
            vec![(
                200,
                json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"A","status":1}}),
            )],
            |_| {},
        );
        let client = Client::new();
        let service = CloudMatchService::new(client.clone());
        service
            .create_at(
                &json!({"appId":"123"}),
                &json!({}),
                &conflict_auth(),
                "device",
                || Ok((client.clone(), base.clone())),
            )
            .unwrap();
        service.finish_create("A", true).unwrap();
        assert!(service.fresh.lock().unwrap().is_none());
        assert_eq!(server.join().unwrap().len(), 1);
        service.clear_active("B");
        assert_eq!(service.active()["session"]["sessionId"], "A");
        let mut finished = session_info(
            &json!({"session":{"sessionId":"B","status":7}}),
            &base,
            "",
            "",
            "device",
        )
        .unwrap();
        assert_eq!(finished["phase"], "finished");
        assert_eq!(
            finished["termination"]["source"],
            "cloudmatch-session-status"
        );
        service
            .store_active(&mut finished, &base, "", "", client)
            .unwrap();
        assert_eq!(service.active()["session"]["sessionId"], "A");
        service.clear_active("A");
        assert!(service.active()["session"].is_null());
    }

    #[test]
    fn stopping_discovered_b_keeps_active_a_and_other_discovered_sessions() {
        let (base, server) = session_server(vec![(204, json!({}))], |_| {});
        let client = Client::new();
        let service = CloudMatchService::new(client.clone());
        let mut active = json!({"sessionId":"A","status":3});
        service
            .store_active(&mut active, &base, "", "123", client.clone())
            .unwrap();
        service.store_discovered(&[json!({"sessionId":"B"}), json!({"sessionId":"C"})]);
        let result = service
            .stop_at(
                "B",
                &client,
                base.join("v2/session/B").unwrap(),
                HeaderMap::new(),
            )
            .unwrap();
        assert_eq!(result["session"]["sessionId"], "A");
        assert_eq!(service.active()["session"]["sessionId"], "A");
        assert!(!service.discovered.lock().unwrap().contains_key("B"));
        assert!(service.discovered.lock().unwrap().contains_key("C"));
        assert_eq!(server.join().unwrap(), ["DELETE /v2/session/B HTTP/1.1"]);
    }

    #[test]
    fn deletion_rejection_does_not_forget_the_active_seat() {
        let (base, server) = session_server(
            vec![(200, json!({"requestStatus":{"statusCode":4}}))],
            |_| {},
        );
        let client = Client::new();
        let service = CloudMatchService::new(client.clone());
        let mut active = json!({"sessionId":"A","status":3});
        service
            .store_active(&mut active, &base, "", "123", client.clone())
            .unwrap();
        assert_eq!(
            service
                .stop_at(
                    "A",
                    &client,
                    base.join("v2/session/A").unwrap(),
                    HeaderMap::new()
                )
                .unwrap_err()
                .code,
            "session_error"
        );
        assert_eq!(service.active()["session"]["sessionId"], "A");
        assert_eq!(server.join().unwrap(), ["DELETE /v2/session/A HTTP/1.1"]);
    }

    #[test]
    fn pending_cleanup_survives_restart_and_is_scoped_to_original_account() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pending-session-cleanup.json");
        let auth = conflict_auth();
        let record = json!({"sessionId":"cancelled","appId":"123","status":1,"phase":"preparing",
            "streamingBaseUrl":DEFAULT_STREAMING_BASE,"cleanupPending":true,
            "owner":[auth.provider.idp_id,auth.user.user_id]});
        std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        let service = CloudMatchService::with_cleanup_path(Client::new(), path.clone());
        let pending = service.pending_cleanup(&auth).unwrap();
        assert_eq!(pending["sessionId"], "cancelled");
        assert!(pending.get("owner").is_none());
        let mut other = auth.clone();
        other.user.user_id = "other".to_owned();
        assert!(service.pending_cleanup(&other).is_none());
        assert_eq!(
            service
                .create(&json!({"appId":"123"}), &json!({}), &auth, "device")
                .unwrap_err()
                .code,
            "session_cleanup_pending"
        );
        service.clear_cleanup("other-seat").unwrap();
        assert!(path.exists());
        service.clear_cleanup("cancelled").unwrap();
        assert!(!path.exists());
        assert!(service.pending_cleanup(&auth).is_none());
    }

    #[test]
    fn persisted_cleanup_cannot_redirect_token_to_unverified_partner_host() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pending-session-cleanup.json");
        let auth = conflict_auth();
        let record = json!({"sessionId":"seat","streamingBaseUrl":"https://attacker.example/",
            "owner":[auth.provider.idp_id,auth.user.user_id]});
        std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        let service = CloudMatchService::with_cleanup_path(Client::new(), path);
        let pending = service.pending_cleanup(&auth).unwrap();
        assert!(pending["streamingBaseUrl"].is_null());
        assert_eq!(pending["cleanupEndpointUnverified"], true);
        assert_eq!(
            service.admit_create().err().unwrap().code,
            "session_cleanup_pending"
        );
    }

    #[test]
    fn persisted_cleanup_stop_never_uses_marker_or_synthetic_endpoint() {
        let auth = conflict_auth();
        for (id, marker_url) in [
            ("seat", DEFAULT_STREAMING_BASE),
            ("seat/other?forged=1", "https://attacker.example/"),
        ] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("pending-session-cleanup.json");
            let record = json!({"sessionId":id,"streamingBaseUrl":marker_url,
                "owner":[auth.provider.idp_id,auth.user.user_id]});
            std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
            let service = CloudMatchService::with_cleanup_path(Client::new(), path.clone());
            service.store_discovered(&[json!({"sessionId":id,
                "serverIp":"seat.nvidiagrid.net","streamingBaseUrl":marker_url})]);
            assert_eq!(
                service
                    .stop(&json!({"sessionId":id}), &json!({}), &auth, "device")
                    .unwrap_err()
                    .code,
                "session_cleanup_pending"
            );
            assert!(path.exists());
            assert_eq!(
                service.admit_create().err().unwrap().code,
                "session_cleanup_pending"
            );
        }
    }

    #[test]
    fn targeted_not_found_is_distinct_from_authentication_and_invalid_payloads() {
        for (status, body, code) in [
            (404, json!({}), "session_not_found"),
            (401, json!({}), "http_unauthorized"),
            (403, json!({}), "authentication_required"),
            (
                200,
                json!({"requestStatus":{"statusCode":32}}),
                "session_error",
            ),
        ] {
            let (base, server) = session_server(vec![(status, body)], |_| {});
            let client = Client::new();
            let service = CloudMatchService::new(client.clone());
            assert_eq!(
                service
                    .get_session(&client, &base, "seat", &HeaderMap::new())
                    .unwrap_err()
                    .code,
                code
            );
            assert_eq!(server.join().unwrap(), ["GET /v2/session/seat HTTP/1.1"]);
        }
    }

    #[test]
    fn same_seat_partial_finalized_color_preserves_components_not_preferences() {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        let parse = |session| {
            session_info(&json!({"session":session}), &base, "", "123", "device").unwrap()
        };
        for (color, depth, chroma) in [("8bit_420", 0, 0), ("10bit_420", 1, 0), ("10bit_444", 1, 1)]
        {
            let body = build_create_body(
                "123",
                &json!({}),
                &json!({"codec":"h265", "colorQuality":color}),
                "device",
            );
            assert_eq!(
                body["sessionRequestData"]["requestedStreamingFeatures"]["bitDepth"],
                depth
            );
            assert_eq!(
                body["sessionRequestData"]["requestedStreamingFeatures"]["chromaFormat"],
                chroma
            );
            let previous = parse(json!({"sessionId":"seat","status":2,"sdrHdrMode":1,
                "finalizedStreamingFeatures":{"codec":2,"bitDepth":depth,"chromaFormat":chroma}}));
            let mut partial = parse(json!({"sessionId":"seat","status":2}));
            preserve_session_profile(&mut partial, &previous);
            assert_eq!(partial["negotiatedStreamProfile"]["colorQuality"], color);
            assert_eq!(partial["negotiatedStreamProfile"]["enableHdr"], true);
            let mut sdr = partial.clone();
            sdr["negotiatedStreamProfile"]["enableHdr"] = json!(false);
            let prepared = crate::streamer::StreamerService::new().prepare_embedded(
                &json!({"session":sdr,"runtimeCapabilities":{"protocolVersion":8,"videoBackends":[{
                    "backend":"vaapi","platform":"linux","available":true,"codecs":[{
                        "codec":"h265","available":true,"colorQualities":["8bit_420","10bit_420","10bit_444"]
                    }]
                }]}}), &json!({"codec":"h265","colorQuality":"8bit_420"}),
            ).unwrap();
            assert_eq!(prepared["context"]["settings"]["colorQuality"], color);
            assert_eq!(
                prepared["context"]["session"]["negotiatedStreamProfile"]["colorQuality"],
                color
            );
            let mut downgrade = parse(json!({"sessionId":"seat","status":2,"sdrHdrMode":0,
                "finalizedStreamingFeatures":{"bitDepth":0}}));
            preserve_session_profile(&mut downgrade, &previous);
            assert_eq!(downgrade["negotiatedStreamProfile"]["bitDepth"], 8);
            assert_eq!(downgrade["negotiatedStreamProfile"]["chromaFormat"], chroma);
            assert_eq!(downgrade["negotiatedStreamProfile"]["enableHdr"], false);
            let mut chroma_only = parse(json!({"sessionId":"seat","status":2,
                "finalizedStreamingFeatures":{"chromaFormat":0}}));
            preserve_session_profile(&mut chroma_only, &previous);
            assert_eq!(chroma_only["negotiatedStreamProfile"]["chromaFormat"], 0);
            assert_eq!(
                chroma_only["negotiatedStreamProfile"]["bitDepth"],
                if depth == 1 { 10 } else { 8 }
            );
            let mut invalid = parse(json!({"sessionId":"seat","status":2,
                "finalizedStreamingFeatures":{"bitDepth":99}}));
            preserve_session_profile(&mut invalid, &previous);
            assert!(invalid["negotiatedStreamProfile"]["colorQuality"].is_null());
            let mut other = parse(json!({"sessionId":"other","status":2}));
            preserve_session_profile(&mut other, &previous);
            assert!(other["negotiatedStreamProfile"]["colorQuality"].is_null());
        }
    }

    fn conflict_auth() -> AuthSession {
        serde_json::from_value(json!({
            "provider":{"idpId":"provider", "code":"NVIDIA", "displayName":"NVIDIA", "streamingServiceUrl":DEFAULT_STREAMING_BASE, "priority":0},
            "tokens":{"accessToken":"test-token", "expiresAt":0, "authClientId":"test"},
            "user":{"userId":"test-user", "displayName":"Test", "membershipTier":""}
        })).unwrap()
    }

    #[test]
    fn allocation_uses_cloudmatch_bit_depth_enum_for_both_transports() {
        let mut auth = conflict_auth();
        auth.provider.code = "YES".into();
        for mode in ["auto", "on", "off"] {
            for (color, bit_depth) in [("8bit_420", 0), ("10bit_420", 1)] {
                let requested = json!({"webrtcCompatibilityMode":mode,"codec":"h265",
                    "colorQuality":color,"resolution":"1920x1200","fps":60});
                let settings = allocation_settings(&requested, &auth);
                let body = build_create_body("123", &json!({}), &settings, "device");
                assert_eq!(
                    body["sessionRequestData"]["requestedStreamingFeatures"]["bitDepth"], bit_depth,
                    "{mode} {color}"
                );
                assert_eq!(settings["colorQuality"], color);
            }
        }
    }

    #[test]
    fn webrtc_hevc_allocation_preserves_requested_output() {
        let mut auth = conflict_auth();
        auth.provider.code = "YES".into();
        for codec in ["h265", "HEVC"] {
            for color in ["8bit_420", "10bit_420"] {
                let requested = json!({"webrtcCompatibilityMode":"auto", "codec":codec,
                    "colorQuality":color,"resolution":"1920x1200","fps":60,
                    "maxBitrateMbps":200,"enableHdr":false});
                let settings = allocation_settings(&requested, &auth);
                assert_eq!(settings["codec"], "h265");
                assert_eq!(settings["colorQuality"], color);
                assert_eq!(settings["resolution"], "1920x1200");
                assert_eq!(settings["fps"], 60);
                assert_eq!(settings["maxBitrateMbps"], 200);
                assert_eq!(requested["codec"], codec);
                let body = build_create_body("123", &json!({}), &settings, "device");
                let request = &body["sessionRequestData"];
                assert!(reported_webrtc_session(&body));
                assert_eq!(
                    request["clientRequestMonitorSettings"][0]["heightInPixels"],
                    1200
                );
                assert_eq!(
                    request["requestedStreamingFeatures"]["bitDepth"],
                    if color == "10bit_420" { 1 } else { 0 }
                );
                assert_eq!(request["requestedStreamingFeatures"]["chromaFormat"], 0);
                assert_eq!(request["requestedStreamingFeatures"]["trueHdr"], false);
                assert_eq!(request["sdrHdrMode"], 0);
            }
        }
    }

    #[test]
    fn webrtc_hevc_profile_survives_allocation_poll_and_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("pending-session-cleanup.json");
        let ready = json!({"sessionId":"hevc-seat","status":3,"connectionInfo":[
            {"usage":14,"appLevelProtocol":4,"ip":"seat.partner.example","port":443,"resourcePath":"/nvst/"}]});
        let (base, server) = session_server(
            vec![
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"hevc-seat","status":1,
                "sessionControlInfo":{"ip":"seat.nvidiagrid.net","port":443}}}),
                ),
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":ready}),
                ),
            ],
            |_| {},
        );
        let mut auth = conflict_auth();
        auth.provider.code = "YES".into();
        let client = Client::new();
        let mut service = CloudMatchService::with_cleanup_path(client.clone(), path.clone());
        service.set_test_control_base(base.clone());
        let settings = json!({"webrtcCompatibilityMode":"auto","codec":"h265",
            "colorQuality":"10bit_420","resolution":"1920x1200","fps":60});
        let created = service
            .create_at(&json!({"appId":"123"}), &settings, &auth, "device", || {
                Ok((client, base))
            })
            .unwrap();
        service.finish_create("hevc-seat", true).unwrap();
        let polled = service
            .poll(&json!({"sessionId":"hevc-seat"}), &auth, "device")
            .unwrap();
        assert_eq!(server.join().unwrap().len(), 2);
        drop(service);
        let restored = CloudMatchService::with_cleanup_path(Client::new(), path);
        let retained = restored
            .retained_webrtc_allocation("hevc-seat", &auth)
            .unwrap();
        for session in [&created["session"], &polled["session"], &retained] {
            assert_eq!(session["transportMode"], "webrtc");
            let profile = &session["negotiatedStreamProfile"];
            assert_eq!(profile["codec"], "H265");
            assert_eq!(profile["codecSource"], "request");
            assert_eq!(profile["colorQuality"], "10bit_420");
            assert_eq!(profile["bitDepth"], 10);
            assert_eq!(profile["resolution"], "1920x1200");
            assert_eq!(profile["fps"], 60);
        }
    }

    #[test]
    fn webrtc_profile_requires_explicit_opt_in() {
        let requested = json!({"allianceWebrtcCompatibility":true,"transportMode":"webrtc",
            "codec":"av1","colorQuality":"10bit_444","enableHdr":true,"nativeHdrSupported":true,
            "resolution":"3840x2160","fps":240,"microphoneMode":"open"});
        let compatible = allocation_settings(&requested, &conflict_auth());
        assert_eq!(compatible["codec"], "h264");
        assert_eq!(compatible["colorQuality"], "8bit_420");
        assert_eq!(compatible["enableHdr"], false);
        assert_eq!(compatible["microphoneMode"], "disabled");
        assert_eq!(compatible["resolution"], "1920x1080");
        assert_eq!(compatible["fps"], 60);
        assert_eq!(requested["codec"], "av1");
        for (requested_fps, expected) in [(0, 60), (30, 30), (60, 60), (120, 60)] {
            let mut settings = requested.clone();
            settings["fps"] = json!(requested_fps);
            assert_eq!(
                allocation_settings(&settings, &conflict_auth())["fps"],
                expected
            );
        }
        for enabled in [json!(false), json!("true"), Value::Null] {
            let mut settings = requested.clone();
            settings["allianceWebrtcCompatibility"] = enabled;
            assert_eq!(
                allocation_settings(&settings, &conflict_auth())["codec"],
                "av1"
            );
            assert_eq!(
                allocation_settings(&settings, &conflict_auth())["allianceWebrtcCompatibility"],
                false
            );
        }
    }

    #[test]
    fn create_request_carries_dlss_overrides_like_the_official_client() {
        let default_body = build_create_body("123", &json!({}), &json!({}), "device");
        assert_eq!(
            default_body["sessionRequestData"]["requestedStreamingFeatures"]["dlssOverrides"],
            json!({"srMode":0,"srModel":0,"srScale":100,"rrModel":0,"fgMode":0,"fgModel":0})
        );
        let settings = json!({"dlssOverrides":{"srMode":2,"srModel":1,"srScale":58,"rrModel":1,"fgMode":1,"fgModel":1,"fgMultiplier":4}});
        let body = build_create_body("123", &json!({}), &settings, "device");
        assert_eq!(
            body["sessionRequestData"]["requestedStreamingFeatures"]["dlssOverrides"],
            json!({"srMode":2,"srModel":1,"srScale":58,"rrModel":1,"fgMode":1,"fgModel":1,"fgMultiplier":4})
        );
    }

    #[test]
    fn alliance_webrtc_request_changes_allocation_without_changing_native_headers() {
        let settings = allocation_settings(
            &json!({"allianceWebrtcCompatibility":true,
            "codec":"h265","enableHdr":true,"nativeHdrSupported":true}),
            &conflict_auth(),
        );
        let body = build_create_body("123", &json!({}), &settings, "device");
        let request = &body["sessionRequestData"];
        assert_eq!(request["streamerVersion"], 1);
        assert_eq!(request["sdkVersion"], "1.0");
        assert_eq!(request["enhancedStreamMode"], 1);
        assert_eq!(request["secureRTSPSupported"], false);
        assert_eq!(request["sdrHdrMode"], 0);
        assert_eq!(request["requestedStreamingFeatures"]["trueHdr"], false);
        assert_eq!(request["requestedStreamingFeatures"]["bitDepth"], 0);
        assert_eq!(request["requestedStreamingFeatures"]["chromaFormat"], 0);
        assert_eq!(request["remoteControllersBitmap"], 1);
        assert!(reported_webrtc_session(&body));
        let headers = cloudmatch_headers("test", "device").unwrap();
        assert_eq!(headers["nv-client-streamer"], "NVIDIA-CLASSIC");
        assert_eq!(headers["nv-client-type"], "NATIVE");
        assert!(request.get("requestedAudioFormat").is_none());
        assert!(request.get("transport").is_none());
    }

    #[test]
    fn alliance_webrtc_endpoints_preserve_authoritative_address_port_and_path() {
        for (connection, expected) in [
            (
                json!({"usage":14,"appLevelProtocol":4,"ip":"203.0.113.8","port":8443,"resourcePath":"wss://signaling.example:9443/nvst/custom/"}),
                "wss://signaling.example:9443/nvst/custom/",
            ),
            (
                json!({"usage":14,"appLevelProtocol":4,"ip":"seat.partner.example","resourcePath":"/nvst/"}),
                "wss://seat.partner.example/nvst/",
            ),
            (
                json!({"usage":14,"resourcePath":"wss://seat.partner.example:9443/custom/"}),
                "wss://seat.partner.example:9443/custom/",
            ),
            (
                json!({"usage":14,"appLevelProtocol":4,"ip":"2001:db8::1","port":8443}),
                "wss://[2001:db8::1]:8443/nvst/",
            ),
        ] {
            assert_eq!(
                webrtc_signaling_endpoint(&connection).unwrap().as_str(),
                expected
            );
        }
        for connection in [
            json!({"usage":2,"ip":"seat.example","port":322}),
            json!({"usage":15,"ip":"seat.example","port":322}),
            json!({"usage":14,"resourcePath":"rtsps://user:password@seat.example:322"}),
            json!({"usage":14,"resourcePath":"wss://user:password@seat.example/nvst/"}),
            json!({"usage":14,"ip":"seat.example","port":65536}),
            json!({"usage":14,"ip":"0.0.0.0","port":443}),
        ] {
            assert!(
                webrtc_signaling_endpoint(&connection).is_none(),
                "{connection}"
            );
        }
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        let mut native = session_info(&json!({"session":{"sessionId":"A","status":3,"connectionInfo":[
            {"usage":14,"appLevelProtocol":4,"ip":"webrtc.example","port":8443,"resourcePath":"/nvst/"},
            {"usage":16,"ip":"native.example","port":322},
            {"usage":15,"ip":"203.0.113.15","port":49015},
            {"usage":17,"ip":"203.0.113.17","port":49017}]}}), &base, "", "123", "device").unwrap();
        assert_eq!(native["serverIp"], "native.example");
        assert_eq!(native["signalingUrl"], "wss://native.example:322");
        assert_eq!(native["mediaConnectionInfo"]["port"], 49017);
        native["transportMode"] = json!("webrtc");
        select_webrtc_endpoint(&mut native);
        assert_eq!(native["serverIp"], "webrtc.example");
        assert_eq!(native["signalingUrl"], "wss://webrtc.example:8443/nvst/");
        assert_eq!(native["mediaConnectionInfo"]["port"], 49017);
        native["connectionInfo"]
            .as_array_mut()
            .unwrap()
            .retain(|connection| connection["usage"] != 17);
        select_webrtc_endpoint(&mut native);
        assert_eq!(native["mediaConnectionInfo"]["port"], 8443);
        native["connectionInfo"][0]["appLevelProtocol"] = json!(6);
        select_webrtc_endpoint(&mut native);
        assert!(native["mediaConnectionInfo"].is_null());
    }

    #[test]
    fn owned_webrtc_sessions_accept_legacy_rtsp_connection_descriptors() {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        for connection in [
            json!({"usage":14,"appLevelProtocol":6,"resourcePath":"rtsps://seat.nvidiagrid.net:48322"}),
            json!({"usage":14,"appLevelProtocol":1,"ip":"seat.nvidiagrid.net","port":48010}),
            json!({"usage":16,"ip":"seat.nvidiagrid.net","port":322}),
        ] {
            let mut session = session_info(
                &json!({"session":{"sessionId":"owned","status":3,
                "connectionInfo":[connection]}}),
                &base,
                "",
                "123",
                "device",
            )
            .unwrap();
            session["transportMode"] = json!("webrtc");
            select_webrtc_endpoint(&mut session);
            assert_eq!(session["signalingUrl"], "wss://seat.nvidiagrid.net/nvst/");
            assert!(has_webrtc_endpoint(&session));
            assert!(session["mediaConnectionInfo"].is_null());
            session["signalingUrl"] = json!("wss://forged.invalid/nvst/");
            assert!(!has_webrtc_endpoint(&session));
        }
    }

    #[test]
    fn explicit_webrtc_endpoint_wins_over_legacy_descriptors() {
        let mut session = json!({"transportMode":"webrtc", "connectionInfo":[
            {"usage":16,"ip":"legacy.nvidiagrid.net","port":48322},
            {"usage":14,"appLevelProtocol":6,"resourcePath":"rtsps://legacy.nvidiagrid.net:322"},
            {"usage":14,"appLevelProtocol":6,"resourcePath":"wss://browser.nvidiagrid.net:9443/custom/"}
        ]});
        select_webrtc_endpoint(&mut session);
        assert_eq!(
            session["signalingUrl"],
            "wss://browser.nvidiagrid.net:9443/custom/"
        );
        assert!(has_webrtc_endpoint(&session));
        session["connectionInfo"].as_array_mut().unwrap().pop();
        session["connectionInfo"][1]["resourcePath"] =
            json!("rtsps://browser-alias.nvidiagrid.net:322");
        select_webrtc_endpoint(&mut session);
        assert_eq!(
            session["signalingUrl"],
            "wss://browser-alias.nvidiagrid.net/nvst/"
        );
    }

    fn assert_browser_identity(request: &str, browser: bool) {
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        let headers = headers.to_ascii_lowercase();
        assert!(headers.contains(if browser {
            "\r\nnv-client-type: browser"
        } else {
            "\r\nnv-client-type: native"
        }));
        assert!(headers.contains(if browser {
            "\r\nnv-client-streamer: webrtc"
        } else {
            "\r\nnv-client-streamer: nvidia-classic"
        }));
        if browser {
            assert!(headers.contains("\r\nnv-device-os: windows"));
            assert!(headers.contains("\r\nx-device-id: device"));
            assert!(headers.contains("\r\nuser-agent: mozilla/5.0 (windows"));
            let body: Value = serde_json::from_str(body).unwrap();
            assert_eq!(body["sessionRequestData"]["clientPlatformName"], "browser");
        }
    }

    #[test]
    fn automatic_alliance_transport_and_manual_overrides_select_the_allocation() {
        for (provider, mode, webrtc) in [
            ("ALLIANCE", "auto", true),
            ("NVIDIA", "auto", false),
            ("nvidia", "auto", false),
            ("", "auto", false),
            ("ALLIANCE", "off", false),
            ("NVIDIA", "on", true),
            ("ALLIANCE", "on", true),
            ("NVIDIA", "off", false),
        ] {
            let (base, server) = session_server_with_capture(
                vec![(
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{
                        "sessionId":"A","status":1,
                        "sessionControlInfo":{"ip":"seat.nvidiagrid.net","port":443}
                    }}),
                )],
                |_| {},
                true,
            );
            let client = Client::new();
            let mut service = CloudMatchService::new(client.clone());
            service.set_test_control_base(base.clone());
            let mut auth = conflict_auth();
            auth.provider.code = provider.into();
            let settings = json!({"webrtcCompatibilityMode":mode,
                "codec":"av1","resolution":"2560x1440","fps":120});
            let created = service
                .create_at(&json!({"appId":"123"}), &settings, &auth, "device", || {
                    Ok((client, base))
                })
                .unwrap();
            let requests = server.join().unwrap();
            assert_eq!(requests.len(), 1);
            assert!(requests[0].starts_with("POST "));
            assert_browser_identity(&requests[0], webrtc && provider == "NVIDIA");
            assert_eq!(
                created["session"]["transportMode"],
                if webrtc { "webrtc" } else { "nvst" },
                "{provider} {mode}"
            );
            if webrtc {
                assert_eq!(
                    created["session"]["negotiatedStreamProfile"]["codec"],
                    "H264"
                );
                assert_eq!(
                    created["session"]["negotiatedStreamProfile"]["resolution"],
                    "1920x1080"
                );
                assert_eq!(created["session"]["negotiatedStreamProfile"]["fps"], 60);
            }
            assert_eq!(settings["codec"], "av1");
        }
    }

    #[test]
    fn alliance_webrtc_allocation_and_poll_keep_owned_transport_and_requested_profile() {
        for provider in ["NVIDIA", "ALLIANCE"] {
            let ready = json!({"sessionId":"A","status":3,"connectionInfo":[
            {"usage":14,"appLevelProtocol":4,"ip":"seat.partner.example","port":8443,"resourcePath":"/nvst/"},
            {"usage":2,"ip":"203.0.113.9","port":49000}]});
            let (base, server) = session_server(
                vec![
                    (
                        200,
                        json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"A","status":1,
                "sessionControlInfo":{"ip":"seat.nvidiagrid.net","port":443}}}),
                    ),
                    (
                        200,
                        json!({"requestStatus":{"statusCode":1},"session":ready}),
                    ),
                ],
                |_| {},
            );
            let client = Client::new();
            let mut service = CloudMatchService::new(client.clone());
            service.set_test_control_base(base.clone());
            let mut auth = conflict_auth();
            auth.provider.code = provider.into();
            let created = service.create_at(&json!({"appId":"123"}),
            &json!({"allianceWebrtcCompatibility":true,"codec":"av1","resolution":"2560x1440","fps":120}),
            &auth, "device", || Ok((client, base))).unwrap();
            assert_eq!(created["session"]["transportMode"], "webrtc");
            assert_eq!(
                created["session"]["negotiatedStreamProfile"]["codec"],
                "H264"
            );
            assert_eq!(
                created["session"]["negotiatedStreamProfile"]["codecSource"],
                "request"
            );
            service.finish_create("A", true).unwrap();
            let polled = service
                .poll(
                    &json!({"sessionId":"A","transportMode":"nvst"}),
                    &auth,
                    "device",
                )
                .unwrap();
            assert_eq!(polled["session"]["transportMode"], "webrtc");
            assert_eq!(
                polled["session"]["signalingUrl"],
                "wss://seat.partner.example:8443/nvst/"
            );
            assert_eq!(polled["session"]["mediaConnectionInfo"]["port"], 49000);
            assert_eq!(
                polled["session"]["negotiatedStreamProfile"]["resolution"],
                "1920x1080"
            );
            assert_eq!(polled["session"]["negotiatedStreamProfile"]["fps"], 60);
            assert_eq!(
                polled["session"]["negotiatedStreamProfile"]["codec"],
                "H264"
            );
            assert!(has_webrtc_endpoint(&polled["session"]));
            assert_eq!(server.join().unwrap().len(), 2);
        }
    }

    #[test]
    fn automatic_and_explicit_modes_never_convert_an_existing_session() {
        for mode in ["auto", "on", "off"] {
            for webrtc in [true, false] {
                let session = json!({"sessionRequestData":{
                    "secureRTSPSupported":!webrtc,
                    "metaData":[{"key":"GSStreamerType","value":if webrtc {"WebRTC"} else {"native"}}]
                }});
                let settings =
                    json!({"webrtcCompatibilityMode":mode,"codec":"av1","enableHdr":true});
                let resumed = build_resume_body("123", &session, &settings, "device");
                assert_eq!(reported_webrtc_session(&resumed), webrtc, "{mode}");
                assert_eq!(
                    resumed["sessionRequestData"]["secureRTSPSupported"],
                    !webrtc
                );
            }
        }
    }

    #[test]
    fn alliance_webrtc_resume_uses_existing_allocation_not_current_preference() {
        let native = json!({"sessionRequestData":{"secureRTSPSupported":true}});
        let native_resume = build_resume_body(
            "123",
            &native,
            &json!({"allianceWebrtcCompatibility":true,"transportMode":"webrtc"}),
            "device",
        );
        assert_eq!(
            native_resume["sessionRequestData"]["secureRTSPSupported"],
            true
        );
        assert!(!reported_webrtc_session(&native_resume));
        let webrtc = json!({"sessionRequestData":{"secureRTSPSupported":false,
            "metaData":[{"key":"GSStreamerType","value":"WebRTC"}]}});
        let resumed = build_resume_body(
            "123",
            &webrtc,
            &json!({"allianceWebrtcCompatibility":false,"codec":"av1","enableHdr":true}),
            "device",
        );
        assert!(reported_webrtc_session(&resumed));
        assert_eq!(resumed["sessionRequestData"]["sdkVersion"], "1.0");
        assert_eq!(resumed["sessionRequestData"]["enhancedStreamMode"], 1);
        for key in ["clientRequestMonitorSettings", "requestedStreamingFeatures"] {
            assert!(resumed["sessionRequestData"].get(key).is_none());
        }
    }

    #[test]
    fn alliance_webrtc_profile_preservation_never_overwrites_server_acceptance() {
        let previous = json!({"sessionId":"A","transportMode":"webrtc","negotiatedStreamProfile":{
            "codec":"H264","codecSource":"request","resolution":"1920x1080","fps":60,
            "enableHdr":false,"enableHdrSource":"request"}});
        let mut next = json!({"sessionId":"A","transportMode":"nvst","negotiatedStreamProfile":{
            "codec":"AV1","codecSource":"server","resolution":"1280x720","fps":30,
            "enableHdr":true,"enableHdrSource":"server"}});
        preserve_session_profile(&mut next, &previous);
        assert_eq!(next["transportMode"], "webrtc");
        assert_eq!(next["negotiatedStreamProfile"]["codec"], "AV1");
        assert_eq!(next["negotiatedStreamProfile"]["resolution"], "1280x720");
        assert_eq!(next["negotiatedStreamProfile"]["fps"], 30);
        assert_eq!(next["negotiatedStreamProfile"]["enableHdr"], true);
        next["sessionId"] = json!("B");
        next["transportMode"] = json!("nvst");
        preserve_session_profile(&mut next, &previous);
        assert_eq!(next["transportMode"], "nvst");
    }

    #[test]
    fn alliance_webrtc_restart_retains_owned_transport_when_toggle_and_metadata_are_absent() {
        for provider in ["NVIDIA", "ALLIANCE"] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("pending-session-cleanup.json");
            let mut auth = conflict_auth();
            auth.provider.code = provider.into();
            let original = CloudMatchService::with_cleanup_path(Client::new(), path.clone());
            original.remember_webrtc_allocation(&json!({"sessionId":"A","status":3,"transportMode":"webrtc",
            "negotiatedStreamProfile":{"codec":"H264","codecSource":"request","colorQuality":"8bit_420",
                "bitDepth":8,"bitDepthSource":"request","chromaFormat":0,"chromaFormatSource":"request",
                "enableHdr":false,"enableHdrSource":"request","resolution":"1280x720","fps":30}}), &auth).unwrap();
            drop(original);
            let ready = json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"A","status":3,
            "connectionInfo":[{"usage":14,"appLevelProtocol":4,"ip":"seat.partner.example","port":443,"resourcePath":"/nvst/"}]}});
            let (base, server) = session_server_with_capture(
                vec![
                    (200, ready.clone()),
                    (200, json!({"requestStatus":{"statusCode":1}})),
                    (200, ready),
                ],
                |_| {},
                true,
            );
            let mut restored = CloudMatchService::with_cleanup_path(Client::new(), path);
            restored.set_test_control_base(base);
            let claimed = restored
                .claim(
                    &json!({"sessionId":"A","signalingReconnect":true}),
                    &json!({"allianceWebrtcCompatibility":false,"codec":"av1"}),
                    &auth,
                    "device",
                )
                .unwrap();
            assert_eq!(claimed["session"]["transportMode"], "webrtc");
            assert_eq!(claimed["session"]["signalingReconnect"], true);
            assert_eq!(
                claimed["session"]["negotiatedStreamProfile"]["codec"],
                "H264"
            );
            let polled = restored
                .poll(&json!({"sessionId":"A"}), &auth, "device")
                .unwrap();
            assert_eq!(polled["session"]["resumePending"], false);
            assert_eq!(polled["session"]["transportMode"], "webrtc");
            assert_eq!(polled["session"]["signalingReconnect"], true);
            assert_eq!(
                polled["session"]["negotiatedStreamProfile"]["resolution"],
                "1280x720"
            );
            let mut other = auth.clone();
            other.user.user_id = "someone-else".into();
            assert!(restored.retained_webrtc_allocation("A", &other).is_none());
            other = auth.clone();
            other.provider.idp_id = "other-partner".into();
            assert!(restored.retained_webrtc_allocation("A", &other).is_none());
            assert!(restored.retained_webrtc_allocation("B", &auth).is_none());
            let requests = server.join().unwrap();
            assert_eq!(requests.len(), 3);
            assert!(requests[1].starts_with("PUT "));
            assert_browser_identity(&requests[0], false);
            assert_browser_identity(&requests[1], provider == "NVIDIA");
            assert_browser_identity(&requests[2], false);
        }
    }

    #[test]
    fn claiming_webrtc_uses_the_authenticated_provider_and_explicit_override() {
        for (provider, mode, allowed) in [
            ("ALLIANCE", "auto", true),
            ("NVIDIA", "auto", false),
            ("ALLIANCE", "off", false),
            ("NVIDIA", "on", true),
        ] {
            let mut replies = vec![(
                200,
                json!({"requestStatus":{"statusCode":1},"session":{
                    "sessionId":"existing","status":3,
                    "sessionRequestData":{"appId":"123","secureRTSPSupported":false,
                        "metaData":[{"key":"GSStreamerType","value":"WebRTC"}]},
                    "connectionInfo":[{"usage":14,"appLevelProtocol":4,"ip":"seat.partner.example",
                        "port":443,"resourcePath":"/nvst/"}]
                }}),
            )];
            if allowed {
                replies.push((200, json!({"requestStatus":{"statusCode":1}})));
            }
            let (base, server) = session_server(replies, |_| {});
            let mut service = CloudMatchService::new(Client::new());
            service.set_test_control_base(base);
            let mut auth = conflict_auth();
            auth.provider.code = provider.into();
            let result = service.claim(
                &json!({"sessionId":"existing"}),
                &json!({"webrtcCompatibilityMode":mode}),
                &auth,
                "device",
            );
            if allowed {
                let claimed = result.unwrap();
                assert_eq!(claimed["session"]["transportMode"], "webrtc");
                assert_eq!(claimed["session"]["resumePending"], true);
                assert!(claimed["session"]["signalingReconnect"].is_null());
                let requests = server.join().unwrap();
                assert_eq!(requests.len(), 2);
                assert!(requests[1].starts_with("PUT "));
            } else {
                assert_eq!(result.unwrap_err().code, "session_transport_not_enabled");
                assert!(service.active()["session"].is_null());
                let requests = server.join().unwrap();
                assert_eq!(requests.len(), 1);
            }
        }
    }

    #[test]
    fn alliance_webrtc_foreign_session_without_opt_in_is_retained_without_resume() {
        for provider in ["NVIDIA", "ALLIANCE"] {
            let (base, server) = session_server(
                vec![(
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{
            "sessionId":"foreign","status":3,"sessionRequestData":{"secureRTSPSupported":false,
                "metaData":[{"key":"GSStreamerType","value":"WebRTC"}]}}}),
                )],
                |_| {},
            );
            let mut service = CloudMatchService::new(Client::new());
            service.set_test_control_base(base);
            let mut auth = conflict_auth();
            auth.provider.code = provider.into();
            let failure = service
                .claim(
                    &json!({"sessionId":"foreign","transportMode":"webrtc"}),
                    &json!({"allianceWebrtcCompatibility":false}),
                    &auth,
                    "device",
                )
                .unwrap_err();
            assert_eq!(failure.code, "session_transport_not_enabled");
            assert!(service.active()["session"].is_null());
            let requests = server.join().unwrap();
            assert_eq!(requests.len(), 1);
            assert!(requests[0].starts_with("GET "));
        }
    }

    #[test]
    fn alliance_webrtc_saved_seat_never_converts_a_reported_native_allocation() {
        let (base, server) = session_server(
            vec![(
                200,
                json!({"requestStatus":{"statusCode":1},"session":{
            "sessionId":"A","status":3,"sessionRequestData":{"secureRTSPSupported":true,"streamerVersion":"14"}}}),
            )],
            |_| {},
        );
        let mut service = CloudMatchService::new(Client::new());
        service.set_test_control_base(base);
        let mut auth = conflict_auth();
        auth.provider.code = "ALLIANCE".into();
        service
            .remember_webrtc_allocation(
                &json!({"sessionId":"A","status":3,"transportMode":"webrtc"}),
                &auth,
            )
            .unwrap();
        let failure = service
            .claim(
                &json!({"sessionId":"A"}),
                &json!({"allianceWebrtcCompatibility":true}),
                &auth,
                "device",
            )
            .unwrap_err();
        assert_eq!(failure.code, "session_transport_mismatch");
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].starts_with("GET "));
    }

    fn conflict_payload() -> Value {
        json!({
            "requestStatus":{"statusCode":11,"statusDescription":"SESSION_LIMIT_PER_DEVICE_EXCEEDED_STATUS 4AF1201E"},
            "otherUserSessions":[{
                "sessionId":"existing-seat", "status":5,
                "sessionRequestData":{"appId":456},
                "sessionControlInfo":{"ip":"seat.nvidiagrid.net"}
            }]
        })
    }

    #[test]
    fn create_conflicts_preserve_resumable_details_for_one_discovery() {
        for status in [200, 400, 403, 409, 500] {
            let service = CloudMatchService::new(Client::new());
            let auth = conflict_auth();
            let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
            let error = service
                .capture_session_conflict(
                    reqwest::StatusCode::from_u16(status).unwrap(),
                    &conflict_payload(),
                    &base,
                    &auth,
                )
                .unwrap();
            assert_eq!(error.code, "session_conflict");
            assert!(!error.message.contains("4AF1201E"));
            assert!(service.active()["session"].is_null());
            let response = service
                .remote_sessions(&json!({}), &json!({}), &auth, "device")
                .unwrap();
            assert_eq!(response["sessions"][0]["sessionId"], "existing-seat");
            assert_eq!(response["sessions"][0]["appId"], 456);
            assert_eq!(response["sessions"][0]["status"], 5);
            assert_eq!(response["sessions"][0]["serverIp"], "seat.nvidiagrid.net");
            assert_eq!(
                response["sessions"][0]["streamingBaseUrl"],
                base.origin().ascii_serialization()
            );
            assert!(
                service
                    .discovered
                    .lock()
                    .unwrap()
                    .contains_key("existing-seat")
            );
            assert!(service.take_conflict_sessions(&auth).is_none());
        }
    }

    #[test]
    fn conflict_handoff_claims_the_existing_host_instead_of_the_create_region() {
        let service = CloudMatchService::new(Client::new());
        let auth = conflict_auth();
        let create_region = trusted_cloudmatch_base("https://create.nvidiagrid.net").unwrap();
        for host in ["other-region-seat.nvidiagrid.net", "80.84.160.10"] {
            let mut payload = conflict_payload();
            payload["otherUserSessions"][0]["sessionControlInfo"]["ip"] = json!(host);
            service
                .capture_session_conflict(
                    reqwest::StatusCode::FORBIDDEN,
                    &payload,
                    &create_region,
                    &auth,
                )
                .unwrap();
            service
                .remote_sessions(&json!({}), &json!({}), &auth, "device")
                .unwrap();
            let discovered = service.discovered.lock().unwrap();
            let session = discovered.get("existing-seat");
            assert_eq!(
                claim_lookup_base(session, &create_region),
                trusted_learned_server_base(host).unwrap()
            );
        }
        for session in [
            None,
            Some(json!({})),
            Some(json!({"serverIp":"localhost"})),
            Some(json!({"serverIp":"https://127.0.0.1"})),
        ] {
            assert_eq!(
                claim_lookup_base(session.as_ref(), &create_region),
                create_region
            );
        }
        assert_eq!(
            claim_lookup_base(
                Some(&json!({"serverIp":"https://partner.example.com"})),
                &create_region
            ),
            trusted_cloudmatch_base("https://partner.example.com").unwrap()
        );
    }

    #[test]
    fn conflict_handoff_expires_and_is_scoped_to_the_account() {
        let service = CloudMatchService::new(Client::new());
        let auth = conflict_auth();
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        for different_account in [false, true] {
            service
                .capture_session_conflict(
                    reqwest::StatusCode::BAD_REQUEST,
                    &conflict_payload(),
                    &base,
                    &auth,
                )
                .unwrap();
            let mut next_auth = auth.clone();
            if different_account {
                next_auth.user.user_id = "other-user".to_owned();
            } else {
                service.conflict.lock().unwrap().as_mut().unwrap().received =
                    Instant::now() - Duration::from_secs(31);
            }
            assert!(service.take_conflict_sessions(&next_auth).is_none());
            assert!(service.take_conflict_sessions(&auth).is_none());
        }
    }

    #[test]
    fn gfn_error_codes_parse_every_upstream_representation() {
        for (value, code) in [
            (json!(0x4AF1201E_i64), Some(0x4AF1201E)),
            (json!(-1024716763), Some(0xC2EC1025)),
            (json!(3270250533_u64), Some(0xC2EC1025)),
            (json!("4AF1201E"), Some(0x4AF1201E)),
            (json!("0x4af1201e"), Some(0x4AF1201E)),
            (json!(" 0XC0F52159 "), Some(0xC0F52159)),
            (json!("3237290329"), Some(0xC0F52159)),
            (json!("-1024716763"), Some(0xC2EC1025)),
            (json!("-3000000000"), None),
            (json!(0), None),
            (json!("0x"), None),
            (json!("0x1FFFFFFFF"), None),
            (json!(0x1_0000_0000_u64), None),
            (json!("not a code"), None),
            (Value::Null, None),
        ] {
            assert_eq!(gfn_error_code(&value), code, "{value}");
        }
    }

    #[test]
    fn cloudmatch_errors_show_the_unified_code_in_hex() {
        let rejected = |payload: Value| {
            validate_cloudmatch_response("create", reqwest::StatusCode::OK, Ok(payload), false)
                .unwrap_err()
        };
        let error = rejected(
            json!({"requestStatus":{"statusCode":89,"statusDescription":"STORAGE",
            "unifiedErrorCode":"C0F52159"},"session":{"errorCode":7}}),
        );
        assert_eq!(
            (error.code, error.message.as_str()),
            ("session_error", "STORAGE (Error code: 0xC0F52159)")
        );
        let error =
            rejected(json!({"requestStatus":{"statusCode":3},"session":{"errorCode":-1024716763}}));
        assert_eq!(
            error.message,
            "CloudMatch rejected the request (Error code: 0xC2EC1025)"
        );
        let error =
            rejected(json!({"requestStatus":{"statusCode":3,"statusDescription":"NO_CODE"}}));
        assert_eq!(error.message, "NO_CODE");
        let error = cloudmatch_http_error(
            "CloudMatch create",
            reqwest::StatusCode::BAD_GATEWAY,
            Some(
                &json!({"requestStatus":{"statusDescription":"SERVER","unifiedErrorCode":3237290244_u64}}),
            ),
        );
        assert_eq!(error.code, "upstream_error");
        assert!(
            error.message.ends_with("SERVER (Error code: 0xC0F52104)"),
            "{}",
            error.message
        );
    }

    #[test]
    fn conflict_detection_supports_vendor_codes_and_preserves_unauthorized_responses() {
        for payload in [
            json!({"requestStatus":{"statusCode":"11"}}),
            json!({"requestStatus":{"statusDescription":"SESSION_LIMIT_PER_DEVICE_EXCEEDED_STATUS"}}),
            json!({"requestStatus":{"unifiedErrorCode":"4AF1201E"}}),
            json!({"session":{"errorCode":0x4AF1201E_i64}}),
        ] {
            assert!(is_session_conflict(&payload));
            let service = CloudMatchService::new(Client::new());
            let auth = conflict_auth();
            let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
            let status = reqwest::StatusCode::UNAUTHORIZED;
            assert!(
                service
                    .capture_session_conflict(status, &payload, &base, &auth)
                    .is_none()
            );
            let error = validate_cloudmatch_response("create", status, Ok(payload.clone()), false)
                .unwrap_err();
            assert_eq!(error.code, "http_unauthorized");
        }
        assert!(!is_session_conflict(
            &json!({"requestStatus":{"statusCode":4,"statusDescription":"INTERNAL_ERROR_STATUS"}})
        ));
    }

    #[test]
    fn forbidden_session_limit_is_a_conflict_but_unrecognized_forbidden_is_authentication() {
        let service = CloudMatchService::new(Client::new());
        let auth = conflict_auth();
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        let status = reqwest::StatusCode::FORBIDDEN;
        let payload = json!({"requestStatus":{"statusDescription":"SESSION_LIMIT_PER_DEVICE_EXCEEDED_STATUS 4AF1201E"}});
        assert_eq!(
            service
                .capture_session_conflict(status, &payload, &base, &auth)
                .unwrap()
                .code,
            "session_conflict"
        );
        for payload in [
            json!({"requestStatus":{"statusDescription":"Forbidden"}}),
            json!({}),
            json!("SESSION_LIMIT_PER_DEVICE_EXCEEDED_STATUS 4AF1201E"),
        ] {
            assert!(
                service
                    .capture_session_conflict(status, &payload, &base, &auth)
                    .is_none()
            );
            assert_eq!(
                validate_cloudmatch_response("create", status, Ok(payload), false)
                    .unwrap_err()
                    .code,
                "authentication_required"
            );
        }
        assert_eq!(
            read_cloudmatch_response("create", cloudmatch_response(403, "Forbidden"), false)
                .unwrap_err()
                .code,
            "authentication_required"
        );
    }

    #[test]
    fn conflict_handoff_rejects_unusable_seats_and_accepts_signaling_resource_paths() {
        let service = CloudMatchService::new(Client::new());
        let auth = conflict_auth();
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        for patch in [
            json!({"sessionId":""}),
            json!({"status":7}),
            json!({"sessionRequestData":{"appId":0}}),
            json!({"sessionControlInfo":{"ip":"localhost"}}),
        ] {
            let mut payload = conflict_payload();
            for (key, value) in patch.as_object().unwrap() {
                payload["otherUserSessions"][0][key] = value.clone();
            }
            assert!(
                service
                    .capture_session_conflict(
                        reqwest::StatusCode::BAD_REQUEST,
                        &payload,
                        &base,
                        &auth
                    )
                    .is_some()
            );
            assert!(service.take_conflict_sessions(&auth).is_none());
        }
        let mut payload = conflict_payload();
        payload["otherUserSessions"][0]["sessionControlInfo"] = Value::Null;
        payload["otherUserSessions"][0]["connectionInfo"] =
            json!([{"usage":14,"resourcePath":"wss://signal.nvidiagrid.net/nvst/"}]);
        service
            .capture_session_conflict(reqwest::StatusCode::BAD_REQUEST, &payload, &base, &auth)
            .unwrap();
        assert_eq!(
            service.take_conflict_sessions(&auth).unwrap()[0]["serverIp"],
            "signal.nvidiagrid.net"
        );
    }

    #[test]
    fn discovery_continues_after_empty_regions_and_deduplicates_sessions() {
        let bases = [
            "https://first.nvidiagrid.net",
            "https://second.nvidiagrid.net",
            "https://third.nvidiagrid.net",
        ]
        .map(|url| trusted_cloudmatch_base(url).unwrap());
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let sessions = discover_sessions(
            &bases,
            Instant::now() + DISCOVERY_TIMEOUT,
            false,
            |base, timeout| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                assert!(timeout <= DISCOVERY_REQUEST_TIMEOUT);
                if base == &bases[0] {
                    Ok(vec![])
                } else {
                    Ok(vec![
                        json!({"sessionId":"seat", "streamingBaseUrl":base.as_str()}),
                    ])
                }
            },
        )
        .unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["streamingBaseUrl"], bases[1].as_str());
    }

    #[test]
    fn discovery_reports_incomplete_absence_but_keeps_found_sessions() {
        let bases = [
            trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap(),
            trusted_cloudmatch_base("https://region.nvidiagrid.net").unwrap(),
        ];
        for found in [false, true] {
            let result = discover_sessions(
                &bases,
                Instant::now() + DISCOVERY_TIMEOUT,
                false,
                |base, _| {
                    if base == &bases[0] {
                        Err(failure(FailureKind::Body))
                    } else {
                        Ok(if found {
                            vec![json!({"sessionId":"seat"})]
                        } else {
                            vec![]
                        })
                    }
                },
            );
            if found {
                assert_eq!(result.unwrap().len(), 1);
            } else {
                assert_eq!(result.unwrap_err().code, "session_discovery_failed");
            }
        }
        assert!(
            discover_sessions(
                &bases,
                Instant::now() + DISCOVERY_TIMEOUT,
                false,
                |_, _| Ok(vec![])
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            discover_sessions(&bases, Instant::now() + DISCOVERY_TIMEOUT, true, |_, _| Ok(
                vec![]
            ))
            .unwrap_err()
            .code,
            "session_discovery_failed"
        );
        assert_eq!(
            discover_sessions(&bases, Instant::now() + DISCOVERY_TIMEOUT, false, |_, _| {
                Err(failure(FailureKind::Body))
            })
            .unwrap_err()
            .code,
            "session_discovery_failed"
        );
    }

    #[test]
    fn discovery_respects_deadline_and_concurrency_bound() {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        assert_eq!(
            discover_sessions(
                std::slice::from_ref(&base),
                Instant::now(),
                false,
                |_, _| panic!("expired search must not send requests")
            )
            .unwrap_err()
            .code,
            "session_discovery_failed"
        );
        let active = std::sync::atomic::AtomicUsize::new(0);
        let peak = std::sync::atomic::AtomicUsize::new(0);
        let barrier = std::sync::Barrier::new(DISCOVERY_CONCURRENCY);
        discover_sessions(
            &vec![base; 8],
            Instant::now() + DISCOVERY_TIMEOUT,
            false,
            |_, _| {
                let current = active.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                peak.fetch_max(current, std::sync::atomic::Ordering::SeqCst);
                barrier.wait();
                active.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                Ok(vec![])
            },
        )
        .unwrap();
        assert_eq!(
            peak.load(std::sync::atomic::Ordering::SeqCst),
            DISCOVERY_CONCURRENCY
        );
    }

    #[test]
    fn discovery_preserves_authentication_failures_and_cancellation() {
        let bases = [trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap()];
        let error = discover_sessions(&bases, Instant::now() + DISCOVERY_TIMEOUT, false, |_, _| {
            Err((
                ServiceError {
                    code: "authentication_required",
                    message: "Expired credentials".to_owned(),
                },
                FailureKind::Http(403),
            ))
        })
        .unwrap_err();
        assert_eq!(error.code, "authentication_required");

        let requests = std::sync::Arc::new(crate::requests::Requests::default());
        let permit = requests.admit("discovery", "session.remote.list").unwrap();
        requests.cancel("discovery");
        let error = crate::requests::scope(permit.token.clone(), || {
            discover_sessions(&bases, Instant::now() + DISCOVERY_TIMEOUT, false, |_, _| {
                panic!("cancelled discovery must not send requests")
            })
        })
        .unwrap_err();
        assert_eq!(error.code, "cancelled");
    }

    fn retry_bases() -> [Url; 3] {
        [
            "https://first.nvidiagrid.net",
            "https://second.nvidiagrid.net",
            "https://third.nvidiagrid.net",
        ]
        .map(|url| trusted_cloudmatch_base(url).unwrap())
    }

    /// A failed regional request of the given kind, with the error the caller would see.
    fn failure(kind: FailureKind) -> RegionFailure {
        (network("Active-session discovery failed", kind), kind)
    }

    /// Runs discovery over `bases` and returns the result with the number of calls per base.
    fn discover_counting(
        bases: &[Url],
        deadline: Instant,
        fetch: impl Fn(usize, usize) -> Result<Vec<Value>, RegionFailure> + Sync,
    ) -> (Result<Vec<Value>, ServiceError>, Vec<usize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = bases
            .iter()
            .map(|_| AtomicUsize::new(0))
            .collect::<Vec<_>>();
        let result = discover_sessions(bases, deadline, false, |base, timeout| {
            assert!(timeout <= DISCOVERY_REQUEST_TIMEOUT);
            let index = bases.iter().position(|known| known == base).unwrap();
            fetch(index, calls[index].fetch_add(1, Ordering::SeqCst))
        });
        let calls = calls.iter().map(|calls| calls.load(Ordering::SeqCst));
        (result, calls.collect())
    }

    #[test]
    fn discovery_retries_a_transient_region_failure_once() {
        let started = Instant::now();
        let (result, calls) = discover_counting(
            &retry_bases(),
            Instant::now() + DISCOVERY_TIMEOUT,
            |index, call| {
                if index == 0 && call == 0 {
                    Err(failure(FailureKind::Closed))
                } else {
                    Ok(vec![])
                }
            },
        );
        assert!(result.unwrap().is_empty());
        assert_eq!(calls, [2, 1, 1]);
        assert!(started.elapsed() >= DISCOVERY_RETRY_DELAY);
    }

    #[test]
    fn a_region_that_keeps_timing_out_fails_after_one_shorter_retry() {
        // A timed-out request has already waited out its timeout, so its retry skips the delay
        // and gets the shorter retry timeout: about 4.5 s to fail instead of 3 + 0.75 + 3 s.
        let bases = retry_bases();
        let timeouts = std::sync::Mutex::new(Vec::new());
        let started = Instant::now();
        let result = discover_sessions(
            &bases,
            Instant::now() + DISCOVERY_TIMEOUT,
            false,
            |base, timeout| {
                if base != &bases[0] {
                    return Ok(vec![]);
                }
                timeouts.lock().unwrap().push(timeout);
                thread::sleep(timeout);
                Err(failure(FailureKind::Timeout))
            },
        );
        let elapsed = started.elapsed();
        assert_eq!(result.unwrap_err().code, "session_discovery_failed");
        assert_eq!(
            *timeouts.lock().unwrap(),
            [DISCOVERY_REQUEST_TIMEOUT, DISCOVERY_RETRY_REQUEST_TIMEOUT]
        );
        assert!(elapsed >= DISCOVERY_REQUEST_TIMEOUT + DISCOVERY_RETRY_REQUEST_TIMEOUT);
        // Below the delayed retry this replaces, with the delay's 750 ms as scheduling slack.
        assert!(
            elapsed
                < DISCOVERY_REQUEST_TIMEOUT
                    + DISCOVERY_RETRY_DELAY
                    + DISCOVERY_RETRY_REQUEST_TIMEOUT
        );
    }

    #[test]
    fn discovery_still_fails_closed_when_the_retry_fails() {
        let (result, calls) = discover_counting(
            &retry_bases(),
            Instant::now() + DISCOVERY_TIMEOUT,
            |index, _| {
                if index == 0 {
                    Err(failure(FailureKind::Closed))
                } else {
                    Ok(vec![])
                }
            },
        );
        assert_eq!(result.unwrap_err().code, "session_discovery_failed");
        assert_eq!(calls, [2, 1, 1]);
    }

    #[test]
    fn discovery_does_not_retry_authentication_failures() {
        let (result, calls) = discover_counting(
            &retry_bases(),
            Instant::now() + DISCOVERY_TIMEOUT,
            |index, _| match index {
                0 => Err((
                    ServiceError {
                        code: "http_unauthorized",
                        message: "Expired credentials".to_owned(),
                    },
                    FailureKind::Http(401),
                )),
                1 => Err(failure(FailureKind::Timeout)),
                _ => Ok(vec![]),
            },
        );
        assert_eq!(result.unwrap_err().code, "http_unauthorized");
        assert_eq!(calls, [1, 1, 1]);
    }

    #[test]
    fn discovery_does_not_retry_non_transient_regional_failures() {
        for kind in [
            FailureKind::Http(400),
            FailureKind::Http(404),
            FailureKind::Http(501),
            FailureKind::Body,
            FailureKind::Rejected,
        ] {
            let (result, calls) = discover_counting(
                &retry_bases(),
                Instant::now() + DISCOVERY_TIMEOUT,
                |index, _| {
                    if index == 0 {
                        Err(failure(kind))
                    } else {
                        Ok(vec![])
                    }
                },
            );
            // The retry delay only runs before a retry, so one call per region also proves
            // that no delay was spent.
            assert_eq!(
                result.unwrap_err().code,
                "session_discovery_failed",
                "{kind}"
            );
            assert_eq!(calls, [1, 1, 1], "{kind}");
        }
    }

    #[test]
    fn failure_kinds_separate_transient_from_final_failures() {
        // The HTTP statuses are the ones session polling (`get_session`) retries.
        for kind in [
            FailureKind::Http(408),
            FailureKind::Http(425),
            FailureKind::Http(429),
            FailureKind::Http(500),
            FailureKind::Http(502),
            FailureKind::Http(503),
            FailureKind::Http(504),
            FailureKind::Timeout,
            FailureKind::Dns,
            FailureKind::Tls,
            FailureKind::Connect,
            FailureKind::Closed,
            FailureKind::Network,
        ] {
            assert!(kind.is_transient(), "{kind}");
        }
        for kind in [
            FailureKind::Http(302),
            FailureKind::Http(400),
            FailureKind::Http(401),
            FailureKind::Http(403),
            FailureKind::Http(404),
            FailureKind::Http(501),
            FailureKind::Http(505),
            FailureKind::Body,
            FailureKind::Rejected,
            FailureKind::Unchecked,
        ] {
            assert!(!kind.is_transient(), "{kind}");
        }
    }

    #[test]
    fn discovery_skips_the_retry_once_a_session_is_found() {
        let (result, calls) = discover_counting(
            &retry_bases(),
            Instant::now() + DISCOVERY_TIMEOUT,
            |index, _| match index {
                0 => Err(failure(FailureKind::Timeout)),
                1 => Ok(vec![json!({"sessionId":"seat"})]),
                _ => Ok(vec![]),
            },
        );
        assert_eq!(result.unwrap().len(), 1);
        assert_eq!(calls, [1, 1, 1]);
    }

    #[test]
    fn discovery_skips_the_retry_without_budget() {
        // Exactly the minimum budget at the start, so less than it remains after the first
        // pass, while the first pass itself has ample time even on a loaded machine.
        let (result, calls) = discover_counting(
            &retry_bases(),
            Instant::now() + DISCOVERY_RETRY_DELAY + DISCOVERY_RETRY_REQUEST_TIMEOUT,
            |index, _| {
                if index == 0 {
                    Err(failure(FailureKind::Closed))
                } else {
                    Ok(vec![])
                }
            },
        );
        assert_eq!(result.unwrap_err().code, "session_discovery_failed");
        assert_eq!(calls, [1, 1, 1]);
    }

    #[test]
    fn discovery_retry_delay_honours_cancellation() {
        let bases = retry_bases();
        let requests = std::sync::Arc::new(crate::requests::Requests::default());
        let permit = requests.admit("discovery", "session.remote.list").unwrap();
        let regions = bases.len();
        let (fetched_tx, fetched_rx) = std::sync::mpsc::channel();
        let started = Instant::now();
        let (result, calls) = thread::scope(|scope| {
            let requests = &requests;
            scope.spawn(move || {
                // Cancel once every region has been requested. This usually lands inside the
                // retry delay; landing just before it must end discovery the same way, so a
                // slow machine only loses timing margin, never the outcome.
                for _ in 0..regions {
                    fetched_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                thread::sleep(Duration::from_millis(50));
                requests.cancel("discovery");
            });
            crate::requests::scope(permit.token.clone(), || {
                discover_counting(&bases, Instant::now() + DISCOVERY_TIMEOUT, |index, _| {
                    let _ = fetched_tx.send(());
                    if index == 0 {
                        Err(failure(FailureKind::Closed))
                    } else {
                        Ok(vec![])
                    }
                })
            })
        });
        assert_eq!(result.unwrap_err().code, "cancelled");
        assert_eq!(calls, [1, 1, 1]);
        assert!(started.elapsed() < DISCOVERY_RETRY_DELAY);
    }

    #[test]
    fn remote_sessions_retries_server_info_and_records_the_sweep() {
        let session_list = json!({"requestStatus":{"statusCode":1},"sessions":[]});
        let (base, server) = session_server(
            vec![
                (503, json!({})),
                (
                    200,
                    json!({"metaData":[
                        {"key":"local-region","value":"NP-TEST-01"},
                        {"key":"NP-TEST-01","value":"https://np-test-01.nvidiagrid.net/"}
                    ]}),
                ),
                (200, session_list.clone()),
                (200, session_list),
            ],
            |_| {},
        );
        let mut service = CloudMatchService::new(Client::builder().no_proxy().build().unwrap());
        service.set_test_control_base(base);
        let response = service
            .remote_sessions(&json!({}), &json!({}), &conflict_auth(), "device")
            .unwrap();
        assert_eq!(response, json!({"sessions":[]}));
        assert_eq!(
            server.join().unwrap(),
            [
                "GET /v2/serverInfo HTTP/1.1",
                "GET /v2/serverInfo HTTP/1.1",
                "GET /v2/session HTTP/1.1",
                "GET /v2/session HTTP/1.1",
            ]
        );
        assert_eq!(
            service.take_discovery_summaries(),
            [
                "serverInfo=recovered regions=2 failed=0 retried=0 recovered=0 \
              failures=serverInfo:http=503#1"
            ]
        );
        assert!(service.take_discovery_summaries().is_empty());
    }

    #[test]
    fn remote_sessions_retries_a_transient_regional_failure() {
        // The selected endpoint is also the only advertised region, so requests are sequential.
        let (base, server) = session_server(
            vec![
                (
                    200,
                    json!({"metaData":[
                        {"key":"local-region","value":"NP-TEST-01"},
                        {"key":"NP-TEST-01","value":DEFAULT_STREAMING_BASE}
                    ]}),
                ),
                (503, json!({})),
                (200, json!({"requestStatus":{"statusCode":1},"sessions":[]})),
            ],
            |_| {},
        );
        let mut service = CloudMatchService::new(Client::builder().no_proxy().build().unwrap());
        service.set_test_control_base(base);
        let response = service
            .remote_sessions(&json!({}), &json!({}), &conflict_auth(), "device")
            .unwrap();
        assert_eq!(response, json!({"sessions":[]}));
        assert_eq!(
            server.join().unwrap(),
            [
                "GET /v2/serverInfo HTTP/1.1",
                "GET /v2/session HTTP/1.1",
                "GET /v2/session HTTP/1.1",
            ]
        );
        assert_eq!(
            service.take_discovery_summaries(),
            ["serverInfo=ok regions=1 failed=1 retried=1 recovered=1 \
                 failures=NP-TEST-01:http=503#1"]
        );
    }

    #[test]
    fn remote_sessions_does_not_retry_final_failures() {
        // A 404 from region discovery and a rejected regional answer are each requested once,
        // and the incomplete sweep still fails closed.
        let (base, server) = session_server(
            vec![
                (404, json!({})),
                (200, json!({"requestStatus":{"statusCode":4}})),
            ],
            |_| {},
        );
        let mut service = CloudMatchService::new(Client::builder().no_proxy().build().unwrap());
        service.set_test_control_base(base);
        let error = service
            .remote_sessions(&json!({}), &json!({}), &conflict_auth(), "device")
            .unwrap_err();
        assert_eq!(error.code, "session_discovery_failed");
        assert_eq!(
            server.join().unwrap(),
            ["GET /v2/serverInfo HTTP/1.1", "GET /v2/session HTTP/1.1"]
        );
        assert_eq!(
            service.take_discovery_summaries(),
            [
                "serverInfo=failed regions=1 failed=1 retried=0 recovered=0 \
                 failures=serverInfo:http=404#1,selected:rejected#1"
            ]
        );
    }

    #[test]
    fn discovery_summaries_keep_every_sweep_until_recorded() {
        // A token-renewal retry runs a second sweep before the RPC records anything; both
        // sweeps must still reach the log, and an undrained backlog stays bounded.
        let service = CloudMatchService::new(Client::builder().no_proxy().build().unwrap());
        service.push_discovery_summary("first".to_owned());
        service.push_discovery_summary("second".to_owned());
        assert_eq!(service.take_discovery_summaries(), ["first", "second"]);
        assert!(service.take_discovery_summaries().is_empty());
        for index in 0..DISCOVERY_SUMMARY_BACKLOG + 2 {
            service.push_discovery_summary(format!("sweep{index}"));
        }
        let kept = service.take_discovery_summaries();
        assert_eq!(kept.len(), DISCOVERY_SUMMARY_BACKLOG);
        assert_eq!(kept.first().map(String::as_str), Some("sweep2"));
        assert_eq!(kept.last().map(String::as_str), Some("sweep5"));
    }

    #[test]
    fn discovery_summary_names_regions_and_stays_bounded() {
        let log = DiscoveryLog {
            server_info: vec![Ok(())],
            regions: vec![
                "selected".into(),
                "NP-AMS-03".into(),
                "https://np-ams-04.nvidiagrid.net/".into(),
                "NP-FRK-01".into(),
            ],
            attempts: Mutex::new(vec![
                vec![Ok(())],
                vec![Err(FailureKind::Closed), Ok(())],
                vec![Err(FailureKind::Http(503)), Err(FailureKind::Timeout)],
                vec![],
            ]),
        };
        assert_eq!(
            log.summary(),
            "serverInfo=ok regions=4 failed=3 retried=2 recovered=1 \
             failures=NP-AMS-03:closed#1,region2:http=503#1,region2:timeout#2,NP-FRK-01:unchecked#1"
        );

        let log = DiscoveryLog {
            server_info: vec![Err(FailureKind::Connect), Err(FailureKind::Connect)],
            regions: (0..MAX_DISCOVERY_REGIONS)
                .map(|index| format!("NP-REGION-{index:02}"))
                .collect(),
            attempts: Mutex::new(vec![
                vec![Err(FailureKind::Closed), Err(FailureKind::Closed)];
                MAX_DISCOVERY_REGIONS
            ]),
        };
        let summary = log.summary();
        assert!(summary.starts_with(
            "serverInfo=failed regions=32 failed=32 retried=32 recovered=0 \
             failures=serverInfo:connect#1,serverInfo:connect#2,NP-REGION-00:closed#1,"
        ));
        assert!(summary.ends_with(",+60"), "{summary}");
        // Diagnostics redact whitespace-separated words containing '@' or URLs.
        assert!(summary.len() < 300 && !summary.contains('@') && !summary.contains("://"));
    }

    #[test]
    fn failure_kind_tells_closed_connections_from_timeouts() {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v2/session", listener.local_addr().unwrap());
        let (timed_out_tx, timed_out_rx) = std::sync::mpsc::channel::<()>();
        let server = thread::spawn(move || {
            // Read the request, then close without answering, like a stale keep-alive peer.
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
                line.clear();
            }
            drop(stream);
            // Never answer, and keep the connection open until the client has given up.
            let (stream, _) = listener.accept().unwrap();
            let _ = timed_out_rx.recv_timeout(Duration::from_secs(30));
            drop(stream);
        });
        let client = Client::builder().no_proxy().build().unwrap();
        let closed = client.get(&url).send().unwrap_err();
        assert_eq!(FailureKind::of(&closed), FailureKind::Closed, "{closed:?}");
        let timeout = client
            .get(&url)
            .timeout(Duration::from_millis(100))
            .send()
            .unwrap_err();
        let _ = timed_out_tx.send(());
        assert_eq!(
            FailureKind::of(&timeout),
            FailureKind::Timeout,
            "{timeout:?}"
        );
        server.join().unwrap();
    }

    fn cloudmatch_response(status: u16, body: &str) -> Response {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = body.to_owned();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            write!(stream,
                "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()).unwrap();
        });
        let response = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .get(format!("http://{address}"))
            .send()
            .unwrap();
        server.join().unwrap();
        response
    }

    #[test]
    fn resume_claims_paused_and_live_seats_but_only_polls_transitions() {
        for status in [2, 3, 4, 5] {
            assert!(session_requires_resume(status).unwrap(), "status {status}");
        }
        for status in [1, 6] {
            assert!(!session_requires_resume(status).unwrap(), "status {status}");
        }
        for status in [0, 7, 8, -1] {
            assert!(session_requires_resume(status).is_err(), "status {status}");
        }
        assert_eq!(session_phase(4), "paused");
        assert_eq!(session_phase(5), "paused");
        assert_eq!(session_phase(6), "resuming");
    }

    #[test]
    fn resume_discovery_keeps_paused_and_resuming_seats() {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        for status in 0..=8 {
            let session = json!({"sessionId":"seat", "status":status});
            let info = remote_session_info(&session, &base);
            assert_eq!(info.is_some(), (1..=6).contains(&status));
            if let Some(info) = info {
                assert_eq!(info["status"], status);
                assert_eq!(info["phase"], session_phase(status));
            }
        }
    }

    #[test]
    fn resume_not_paused_response_continues_polling_for_http_and_api_rejections() {
        for status in [200, 400, 409, 500] {
            for request_status in [
                json!({"statusCode":34}),
                json!({"statusCode":"34"}),
                json!({"statusCode":0,"statusDescription":"SESSION_NOT_PAUSED"}),
            ] {
                let body = json!({"requestStatus":request_status}).to_string();
                let result = read_cloudmatch_response(
                    "Session claim failed",
                    cloudmatch_response(status, &body),
                    true,
                );
                assert!(result.is_ok(), "HTTP {status}: {body}");
                let result = read_cloudmatch_response(
                    "Session polling failed",
                    cloudmatch_response(status, &body),
                    false,
                );
                assert!(
                    result.is_err(),
                    "poll must not accept HTTP {status}: {body}"
                );
            }
        }
    }

    #[test]
    fn resume_response_preserves_other_failures_and_success() {
        for status in [401, 403] {
            let error = read_cloudmatch_response(
                "Session claim failed",
                cloudmatch_response(status, r#"{"requestStatus":{"statusCode":34}}"#),
                true,
            )
            .unwrap_err();
            assert_eq!(
                error.code,
                if status == 401 {
                    "http_unauthorized"
                } else {
                    "authentication_required"
                }
            );
        }
        for (status, body, code) in [
            (
                200,
                r#"{"requestStatus":{"statusCode":32,"statusDescription":"SESSION_EXPIRED"}}"#,
                "session_error",
            ),
            (
                409,
                r#"{"requestStatus":{"statusCode":32,"statusDescription":"SESSION_EXPIRED"}}"#,
                "upstream_error",
            ),
            (502, "not JSON", "upstream_error"),
        ] {
            let error = read_cloudmatch_response(
                "Session claim failed",
                cloudmatch_response(status, body),
                true,
            )
            .unwrap_err();
            assert_eq!(error.code, code);
        }
        let response = read_cloudmatch_response(
            "Session claim failed",
            cloudmatch_response(200, r#"{"requestStatus":{"statusCode":1}}"#),
            true,
        )
        .unwrap();
        assert_eq!(response["requestStatus"]["statusCode"], 1);
    }

    #[test]
    fn resume_poll_preserves_paused_progress_and_stops_on_terminal_states() {
        for status in [4, 5] {
            let mut info = json!({"status":status, "phase":session_phase(status),
                "rtspsEndpoints":["rtsps://example.invalid:322"]});
            mark_resume_progress(&mut info);
            assert_eq!(info["resumePending"], true);
            assert_eq!(info["phase"], "resuming");
        }
        for status in [0, 7, 8] {
            let mut info = json!({"status":status, "resumePending":true,
                "rtspsEndpoints":["rtsps://example.invalid:322"]});
            mark_resume_progress(&mut info);
            assert_eq!(info["resumePending"], false);
            assert_eq!(
                info["phase"],
                if status == 7 { "finished" } else { "failed" }
            );
        }
    }

    #[test]
    fn direct_resume_poll_retains_regional_discovery_endpoint() {
        let direct = trusted_learned_server_base("80.84.160.10").unwrap();
        let payload = json!({"session": {"sessionId":"resumed-seat", "status":2,
            "connectionInfo":[{"usage":14, "ip":"80.84.160.10"},
                {"usage":16, "ip":"80.84.160.10", "port":322}]}});
        let info = session_info(
            &payload,
            &direct,
            "np-sof-01.cloudmatchbeta.nvidiagrid.net",
            "123",
            "device",
        )
        .unwrap();
        assert_eq!(
            info["streamingBaseUrl"],
            direct.origin().ascii_serialization()
        );
        assert_eq!(info["serverIp"], "80.84.160.10");
        assert_eq!(info["rtspsEndpoints"][0], "rtsps://80.84.160.10:322");
        assert!(trusted_cloudmatch_base(direct.as_str()).is_ok());
    }

    #[test]
    fn launched_variant_without_hdr_requests_sdr_for_that_session_only() {
        let capabilities = json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
            "backend":"d3d11","available":true,"codecs":[
                {"codec":"h265","available":true,"hdrSupported":true,
                    "colorQualities":["8bit_420","10bit_420"],"hdrColorQualities":["10bit_420"]}
            ]
        }]});
        let hdr_on = json!({"codec":"auto","enableHdr":true,"colorQuality":"8bit_420"});
        let persisted = hdr_on.clone();
        let request = |settings: &Value, variant: &Value| {
            let settings = catalog_hdr_settings(settings, &capabilities, variant);
            let resolved = crate::streamer::StreamerService::embedded_session_settings(
                &settings,
                &capabilities,
            )
            .unwrap();
            let body = build_create_body("123", &json!({}), &resolved, "device");
            (body["sessionRequestData"].clone(), resolved)
        };

        let (sdr, resolved) = request(&hdr_on, &json!({"features":["rtx","reflex"]}));
        assert_eq!(resolved["hdrDowngrade"], "game-unsupported");
        assert_eq!(resolved["enableHdr"], false);
        assert_eq!(resolved["colorQuality"], "8bit_420");
        assert_eq!(sdr["sdrHdrMode"], 0);
        assert_eq!(sdr["clientRequestMonitorSettings"][0]["sdrHdrMode"], 0);
        assert!(sdr["clientRequestMonitorSettings"][0]["displayData"].is_null());
        assert_eq!(sdr["requestedStreamingFeatures"]["trueHdr"], false);
        assert_eq!(sdr["requestedStreamingFeatures"]["bitDepth"], 0);

        let (hdr, resolved) = request(&hdr_on, &json!({"features":["hdr"]}));
        assert!(resolved["hdrDowngrade"].is_null());
        assert_eq!(hdr["sdrHdrMode"], 1);
        assert!(hdr["clientRequestMonitorSettings"][0]["displayData"].is_object());

        for unknown in [json!({"features":null}), json!({"id":"123"}), Value::Null] {
            let (request, resolved) = request(&hdr_on, &unknown);
            assert!(resolved["hdrDowngrade"].is_null(), "{unknown}");
            assert_eq!(request["sdrHdrMode"], 1, "{unknown}");
        }

        let hdr_off = json!({"codec":"auto","enableHdr":false,"colorQuality":"8bit_420"});
        let (request, resolved) = request(&hdr_off, &json!({"features":[]}));
        assert!(resolved["hdrDowngrade"].is_null());
        assert_eq!(request["sdrHdrMode"], 0);
        assert!(
            catalog_hdr_settings(
                &hdr_on,
                &json!({"nativeHdrSupported":false}),
                &json!({"features":[]})
            )["hdrDowngrade"]
                .is_null(),
            "a display without HDR output is already SDR"
        );
        assert_eq!(
            hdr_on, persisted,
            "the saved HDR preference is never rewritten"
        );
    }

    #[test]
    fn hdr_downgrade_follows_the_same_session_through_polls_and_resume() {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        let payload = |id: &str| json!({"session":{"sessionId":id,"status":2,"sdrHdrMode":0}});
        let mut created = session_info(&payload("seat"), &base, "auto", "123", "device").unwrap();
        assert!(created["hdrDowngrade"].is_null() && created["catalogAppId"].is_null());
        created["hdrDowngrade"] = json!("game-unsupported");
        created["catalogAppId"] = json!("doom-eternal");
        let mut polled = session_info(&payload("seat"), &base, "auto", "123", "device").unwrap();
        preserve_session_profile(&mut polled, &created);
        assert_eq!(polled["hdrDowngrade"], "game-unsupported");
        assert_eq!(polled["catalogAppId"], "doom-eternal");
        assert_eq!(polled["negotiatedStreamProfile"]["enableHdr"], false);
        let mut other = session_info(&payload("other"), &base, "auto", "123", "device").unwrap();
        preserve_session_profile(&mut other, &created);
        assert!(other["hdrDowngrade"].is_null() && other["catalogAppId"].is_null());
    }

    #[test]
    fn hdr_444_request_and_accepted_session_preserve_wire_chroma() {
        let capabilities = json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
            "backend":"d3d11","available":true,"codecs":[
                {"codec":"h265","available":true,"hdrSupported":true,
                    "colorQualities":["10bit_444"],"hdrColorQualities":["10bit_444"]}
            ]
        }]});
        for color in ["8bit_444", "10bit_444"] {
            let settings = crate::streamer::StreamerService::embedded_session_settings(
                &json!({"codec":"h265","enableHdr":true,"colorQuality":color}),
                &capabilities,
            )
            .unwrap();
            let body = build_create_body("123", &json!({}), &settings, "device");
            let request = &body["sessionRequestData"];
            assert_eq!(request["sdrHdrMode"], 1);
            assert_eq!(request["clientRequestMonitorSettings"][0]["sdrHdrMode"], 1);
            assert_eq!(request["requestedStreamingFeatures"]["trueHdr"], false);
            assert_eq!(request["requestedStreamingFeatures"]["bitDepth"], 1);
            assert_eq!(request["requestedStreamingFeatures"]["chromaFormat"], 1);
        }
        let payload = json!({"session":{"sessionId":"hdr-444","status":2,"sdrHdrMode":1,
            "finalizedStreamingFeatures":{"codec":2,"bitDepth":1,"chromaFormat":1}}});
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        let info = session_info(&payload, &base, "auto", "123", "device").unwrap();
        assert_eq!(info["negotiatedStreamProfile"]["colorQuality"], "10bit_444");
        assert_eq!(info["negotiatedStreamProfile"]["enableHdr"], true);
        let prepared = crate::streamer::StreamerService::new()
            .prepare_embedded(
                &json!({"session":info,"runtimeCapabilities":capabilities}),
                &json!({"codec":"auto","colorQuality":"8bit_420","enableHdr":false}),
            )
            .unwrap();
        assert_eq!(prepared["context"]["settings"]["colorQuality"], "10bit_444");
        assert_eq!(prepared["context"]["settings"]["enableHdr"], true);
    }

    #[test]
    fn hdr_request_requires_resolved_runtime_opt_in_and_uses_cloudmatch_enums() {
        let capabilities = json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
            "backend":"d3d11","available":true,"codecs":[
                {"codec":"h265","available":true,"colorQualities":["8bit_420","10bit_420"]}
            ]
        }]});
        let settings = crate::streamer::StreamerService::embedded_session_settings(
            &json!({"enableHdr":true}),
            &capabilities,
        )
        .unwrap();
        let body = build_create_body("123", &json!({}), &settings, "device");
        let request = &body["sessionRequestData"];
        assert_eq!(request["sdrHdrMode"], 1);
        assert_eq!(request["clientRequestMonitorSettings"][0]["sdrHdrMode"], 1);
        assert_eq!(request["requestedStreamingFeatures"]["trueHdr"], false);
        assert_eq!(request["requestedStreamingFeatures"]["bitDepth"], 1);
        assert_eq!(request["requestedStreamingFeatures"]["chromaFormat"], 0);
        let display_data = &request["clientRequestMonitorSettings"][0]["displayData"];
        assert_eq!(display_data["desiredContentMaxLuminance"], 1000);
        assert_eq!(display_data["desiredContentMaxFrameAverageLuminance"], 400);
        assert_eq!(display_data["desiredContentMinLuminance"], 0);
        for settings in [
            json!({}),
            json!({"codec":"h265","enableHdr":true}),
            json!({"codec":"h265","nativeHdrSupported":true}),
            json!({"codec":"h264","enableHdr":true,"nativeHdrSupported":true}),
            json!({"codec":"h265","enableHdr":true,"nativeHdrSupported":true,"decoderPreference":"software"}),
        ] {
            let body = build_create_body("123", &json!({}), &settings, "device");
            assert_eq!(body["sessionRequestData"]["sdrHdrMode"], 0);
            let display_data =
                &body["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"];
            assert!(display_data.is_null());
            assert_eq!(
                body["sessionRequestData"]["requestedStreamingFeatures"]["trueHdr"],
                false
            );
        }
    }

    #[test]
    fn validated_display_luminance_replaces_requested_content_defaults() {
        let capabilities = json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
            "backend":"vaapi","available":true,"codecs":[
                {"codec":"h265","available":true,"colorQualities":["8bit_420","10bit_420"]}
            ]
        }],"nativeHdrDisplay":{"minimumNits":0.005,"maximumNits":620}});
        let settings = crate::streamer::StreamerService::embedded_session_settings(
            &json!({"enableHdr":true}),
            &capabilities,
        )
        .unwrap();
        let body = build_create_body("123", &json!({}), &settings, "device");
        let display_data =
            &body["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"];
        assert_eq!(display_data["desiredContentMaxLuminance"], 620.0);
        assert_eq!(display_data["desiredContentMinLuminance"], 50);
        assert!(
            display_data
                .get("desiredContentMaxFrameAverageLuminance")
                .is_none()
        );
        assert!(display_data.get("displayPrimaryX0").is_none());
        assert!(display_data.get("displayWhitePointY").is_none());
        assert_eq!(body["sessionRequestData"]["sdrHdrMode"], 1);
        let sdr = build_create_body(
            "123",
            &json!({}),
            &json!({"enableHdr":false,"nativeHdrDisplay":{"minimumNits":0.005,"maximumNits":620}}),
            "device",
        );
        let sdr_data = &sdr["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"];
        assert!(sdr_data.is_null());
    }

    #[test]
    fn measured_monitor_metadata_survives_resolution_and_uses_wire_units() {
        for peak in [400, 620, 1068] {
            let full_frame = if peak == 620 { peak } else { peak - 80 };
            let display = json!({"minimumNits":0.005,"maximumNits":peak,
                "maximumFullFrameNits":full_frame,
                "redX":0.64,"redY":0.33,"greenX":0.30,"greenY":0.60,
                "blueX":0.15,"blueY":0.06,"whiteX":0.3127,"whiteY":0.329});
            let capabilities = json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
                "backend":"vaapi","available":true,"codecs":[
                    {"codec":"h265","available":true,"colorQualities":["8bit_420","10bit_420"]}
                ]}],"nativeHdrDisplay":display});
            let resolved = crate::streamer::StreamerService::embedded_session_settings(
                &json!({"codec":"h265","enableHdr":true,"nativeHdrDisplay":{
                    "minimumNits":0.0,"maximumNits":1000,"maximumFullFrameNits":400,
                    "redX":0.7}}),
                &capabilities,
            )
            .unwrap();
            for (key, value) in display.as_object().unwrap() {
                assert_eq!(
                    resolved["nativeHdrDisplay"][key].as_f64(),
                    value.as_f64(),
                    "{key}"
                );
            }
            let body = build_create_body("123", &json!({}), &resolved, "device");
            let request = &body["sessionRequestData"];
            let data = &request["clientRequestMonitorSettings"][0]["displayData"];
            assert_eq!(request["requestedStreamingFeatures"]["trueHdr"], false);
            assert_eq!(
                data["desiredContentMaxLuminance"].as_f64(),
                Some(peak as f64)
            );
            assert_eq!(data["desiredContentMinLuminance"], 50);
            assert_eq!(
                data["desiredContentMaxFrameAverageLuminance"].as_f64(),
                Some(full_frame as f64)
            );
            for (key, expected) in [
                ("displayPrimaryX0", 32000),
                ("displayPrimaryY0", 16500),
                ("displayPrimaryX1", 15000),
                ("displayPrimaryY1", 30000),
                ("displayPrimaryX2", 7500),
                ("displayPrimaryY2", 3000),
                ("displayWhitePointX", 15635),
                ("displayWhitePointY", 16450),
            ] {
                assert_eq!(data[key], expected, "{key} at {peak} nits");
            }
            let sdr = build_create_body(
                "123",
                &json!({}),
                &json!({"codec":"h265",
                "enableHdr":false,"nativeHdrSupported":true,"nativeHdrDisplay":display}),
                "device",
            );
            assert!(
                sdr["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"]
                    .is_null()
            );
            assert_eq!(
                sdr["sessionRequestData"]["requestedStreamingFeatures"]["trueHdr"],
                false
            );
        }
    }

    #[test]
    fn incomplete_or_invalid_monitor_metadata_keeps_only_valid_luminance() {
        let valid = json!({"minimumNits":0.005,"maximumNits":620,
            "maximumFullFrameNits":400,
            "redX":0.64,"redY":0.33,"greenX":0.30,"greenY":0.60,
            "blueX":0.15,"blueY":0.06,"whiteX":0.3127,"whiteY":0.329});
        let capabilities = |display: Value| {
            json!({"protocolVersion":8,"nativeHdrSupported":true,
            "videoBackends":[{"backend":"vaapi","available":true,"codecs":[
                {"codec":"h265","available":true,"colorQualities":["8bit_420","10bit_420"]}
            ]}],"nativeHdrDisplay":display})
        };
        for (key, value) in [
            ("maximumFullFrameNits", json!(0.005)),
            ("maximumFullFrameNits", json!(621)),
            ("maximumFullFrameNits", json!(null)),
            ("redX", json!(1.1)),
            ("redY", json!(-0.1)),
            ("greenX", json!("0.3")),
            ("blueY", json!(null)),
            ("whiteX", json!(0.9)),
            ("whiteY", json!(0.0)),
            ("greenX", json!(0.64)),
            ("greenX", json!(0.640001)),
        ] {
            let mut display = valid.clone();
            display[key] = value;
            if key == "blueY" {
                display.as_object_mut().unwrap().remove(key);
            }
            if key == "greenX" && display[key] == json!(0.64) {
                display["greenY"] = json!(0.33);
            }
            if key == "greenX" && display[key] == json!(0.640001) {
                display["greenY"] = json!(0.330001);
            }
            let resolved = crate::streamer::StreamerService::embedded_session_settings(
                &json!({"codec":"h265","enableHdr":true,"nativeHdrDisplay":valid}),
                &capabilities(display),
            )
            .unwrap();
            assert_eq!(
                resolved["nativeHdrDisplay"],
                json!({"minimumNits":0.005,"maximumNits":620.0}),
                "{key}"
            );
            let body = build_create_body("123", &json!({}), &resolved, "device");
            let data =
                &body["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"];
            assert_eq!(data["desiredContentMaxLuminance"].as_f64(), Some(620.0));
            assert_eq!(data["desiredContentMinLuminance"], 50);
            assert!(data.get("desiredContentMaxFrameAverageLuminance").is_none());
            assert!(data.get("displayPrimaryX0").is_none());
            assert!(data.get("displayWhitePointY").is_none());
        }
        let no_display = crate::streamer::StreamerService::embedded_session_settings(
            &json!({"codec":"h265","enableHdr":true,"nativeHdrDisplay":valid}),
            &json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
            "backend":"vaapi","available":true,"codecs":[
                {"codec":"h265","available":true,"colorQualities":["8bit_420","10bit_420"]}
            ]}]}),
        )
        .unwrap();
        assert!(no_display.get("nativeHdrDisplay").is_none());
        let fallback = build_create_body("123", &json!({}), &no_display, "device");
        let data =
            &fallback["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"];
        assert_eq!(data["desiredContentMaxLuminance"], 1000);
        assert_eq!(data["desiredContentMinLuminance"], 0);
        assert_eq!(data["desiredContentMaxFrameAverageLuminance"], 400);
    }

    #[test]
    fn malformed_display_luminance_keeps_documented_defaults() {
        for display in [
            json!({"minimumNits":600.0,"maximumNits":400.0}),
            json!({"minimumNits":-1.0,"maximumNits":400.0}),
            json!({"minimumNits":0.0,"maximumNits":10001.0}),
            json!({"minimumNits":0.0}),
            json!({"minimumNits":"0","maximumNits":400.0}),
            json!([0.0, 400.0]),
        ] {
            let settings = json!({"enableHdr":true,"nativeHdrSupported":true,
                "codec":"h265","nativeHdrDisplay":display});
            let body = build_create_body("123", &json!({}), &settings, "device");
            let display_data =
                &body["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"];
            assert_eq!(display_data["desiredContentMaxLuminance"], 1000);
            assert_eq!(display_data["desiredContentMinLuminance"], 0);
            assert_eq!(display_data["desiredContentMaxFrameAverageLuminance"], 400);
        }
    }

    #[test]
    fn native_hdr_display_capability_requires_a_validated_pair() {
        let capabilities = |display: Value| {
            json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
                "backend":"vaapi","available":true,"codecs":[
                    {"codec":"h265","available":true,"colorQualities":["8bit_420","10bit_420"]}
                ]
            }],"nativeHdrDisplay":display})
        };
        for (display, minimum, maximum) in [
            (json!({"minimumNits":0.005,"maximumNits":620}), 0.005, 620.0),
            (json!({"minimumNits":0,"maximumNits":400}), 0.0, 400.0),
        ] {
            let resolved = crate::streamer::StreamerService::embedded_session_settings(
                &json!({"enableHdr":true,"nativeHdrSupported":true}),
                &capabilities(display),
            )
            .unwrap();
            assert_eq!(resolved["nativeHdrDisplay"]["minimumNits"], minimum);
            assert_eq!(resolved["nativeHdrDisplay"]["maximumNits"], maximum);
        }
        for display in [
            json!({"minimumNits":400.0,"maximumNits":400.0}),
            json!({"minimumNits":0.0,"maximumNits":10001.0}),
            json!({"maximumNits":620}),
            json!({"minimumNits":0.005}),
            json!("620"),
        ] {
            let resolved = crate::streamer::StreamerService::embedded_session_settings(
                &json!({"enableHdr":true,"nativeHdrSupported":true}),
                &capabilities(display),
            )
            .unwrap();
            assert!(resolved.get("nativeHdrDisplay").is_none());
        }
    }

    #[test]
    fn stale_display_snapshot_is_dropped_across_output_transitions() {
        let capabilities = |display: Value| {
            json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
                "backend":"vaapi","available":true,"codecs":[
                    {"codec":"h265","available":true,"colorQualities":["8bit_420","10bit_420"]}
                ]
            }],"nativeHdrDisplay":display})
        };
        let previous = json!({"enableHdr":true,"nativeHdrSupported":true,"codec":"h265",
            "nativeHdrDisplay":{"minimumNits":0.005,"maximumNits":620}});
        let resolved = crate::streamer::StreamerService::embedded_session_settings(
            &previous,
            &json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
                "backend":"vaapi","available":true,"codecs":[
                    {"codec":"h265","available":true,"colorQualities":["8bit_420","10bit_420"]}
                ]
            }]}),
        )
        .unwrap();
        assert!(resolved.get("nativeHdrDisplay").is_none());
        let body = build_create_body("123", &json!({}), &resolved, "device");
        let display_data =
            &body["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"];
        assert_eq!(display_data["desiredContentMaxLuminance"], 1000);
        assert_eq!(display_data["desiredContentMinLuminance"], 0);
        assert_eq!(display_data["desiredContentMaxFrameAverageLuminance"], 400);
        for invalid in [
            json!({"minimumNits":620,"maximumNits":620}),
            json!({"minimumNits":0.005,"maximumNits":10001}),
            json!("unavailable"),
        ] {
            let stale = crate::streamer::StreamerService::embedded_session_settings(
                &previous,
                &capabilities(invalid),
            )
            .unwrap();
            assert!(stale.get("nativeHdrDisplay").is_none());
            let body = build_create_body("123", &json!({}), &stale, "device");
            let display_data =
                &body["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"];
            assert_eq!(display_data["desiredContentMaxLuminance"], 1000);
            assert_eq!(display_data["desiredContentMinLuminance"], 0);
            assert_eq!(display_data["desiredContentMaxFrameAverageLuminance"], 400);
        }
        let migrated = crate::streamer::StreamerService::embedded_session_settings(
            &previous,
            &capabilities(json!({"minimumNits":0.0005,"maximumNits":400})),
        )
        .unwrap();
        let body = build_create_body("123", &json!({}), &migrated, "device");
        let display_data =
            &body["sessionRequestData"]["clientRequestMonitorSettings"][0]["displayData"];
        assert_eq!(display_data["desiredContentMaxLuminance"], 400.0);
        assert_eq!(display_data["desiredContentMinLuminance"], 5);
        assert!(
            display_data
                .get("desiredContentMaxFrameAverageLuminance")
                .is_none()
        );
        let resume = build_resume_body(
            "123",
            &json!({"sessionId":"s","status":2,
                "sessionRequestData":{"sdrHdrMode":1,"clientRequestMonitorSettings":[{"sdrHdrMode":1}]}}),
            &resolved,
            "device",
        );
        assert!(resume.to_string().find("desiredContent").is_none());
    }

    #[test]
    fn accepted_hdr_mode_survives_resume_and_explicit_sdr_fallback_wins() {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        let mut payload = json!({"session":{"sessionId":"hdr-seat","status":2,
            "sessionRequestData":{"sdrHdrMode":1,"clientRequestMonitorSettings":[{"sdrHdrMode":1}]},
            "finalizedStreamingFeatures":{"codec":2,"bitDepth":1,"chromaFormat":0}}});
        let info = session_info(&payload, &base, "auto", "123", "device").unwrap();
        assert_eq!(info["negotiatedStreamProfile"]["enableHdr"], true);
        let resumed = build_resume_body(
            "123",
            &payload["session"],
            &json!({"enableHdr":false}),
            "device",
        );
        assert_eq!(resumed["sessionRequestData"]["sdrHdrMode"], 1);
        assert!(
            resumed["sessionRequestData"]
                .get("clientRequestMonitorSettings")
                .is_none()
        );
        assert!(
            resumed["sessionRequestData"]
                .get("requestedStreamingFeatures")
                .is_none()
        );
        payload["session"]["sdrHdrMode"] = json!(0);
        let info = session_info(&payload, &base, "auto", "123", "device").unwrap();
        assert_eq!(info["negotiatedStreamProfile"]["enableHdr"], false);
        let resumed = build_resume_body(
            "123",
            &payload["session"],
            &json!({"enableHdr":true,"nativeHdrSupported":true}),
            "device",
        );
        assert_eq!(resumed["sessionRequestData"]["sdrHdrMode"], 0);
        assert!(
            resumed["sessionRequestData"]
                .get("clientRequestMonitorSettings")
                .is_none()
        );
        assert!(
            resumed["sessionRequestData"]
                .get("requestedStreamingFeatures")
                .is_none()
        );
        assert_eq!(accepted_hdr_mode(&json!({})), None);
        assert_eq!(accepted_hdr_mode(&json!({"sdrHdrMode":2})), Some(0));
    }

    #[test]
    fn in_game_settings_persistence_defaults_on_and_follows_user_toggle_only() {
        for preference in [Value::Null, json!(false), json!(true)] {
            for support in [Value::Null, json!(false), json!(true)] {
                let mut params = json!({});
                let mut settings = json!({});
                if !support.is_null() {
                    params["supportsInGameSettingsPersistence"] = support.clone();
                }
                if !preference.is_null() {
                    settings["enablePersistingInGameSettings"] = preference.clone();
                }
                let body = build_create_body("123", &params, &settings, "stable-device");
                // The catalog support flag no longer gates the preference:
                // the official client sends the toggle value unconditionally.
                assert_eq!(
                    body["sessionRequestData"]["enablePersistingInGameSettings"],
                    preference != false
                );
            }
        }
    }

    #[test]
    fn resume_preserves_in_game_settings_persistence_despite_preference_changes() {
        for enabled in [false, true] {
            let original = json!({"sessionRequestData": {
                "enablePersistingInGameSettings": enabled
            }});
            let body = build_resume_body(
                "123",
                &original,
                &json!({"enablePersistingInGameSettings": !enabled}),
                "stable-device",
            );
            assert_eq!(
                body["sessionRequestData"]["enablePersistingInGameSettings"],
                enabled
            );
        }
    }

    #[test]
    fn resume_does_not_renegotiate_allocated_video_parameters() {
        let original = json!({"sessionRequestData": {
            "appLaunchMode":2, "enablePersistingInGameSettings":true,
            "clientPlatformName":"windows"}});
        let body = build_resume_body(
            "123",
            &original,
            &json!({"resolution":"3840x2160", "fps":240, "codec":"av1"}),
            "stable-device",
        );
        assert_eq!(body["action"], 2);
        assert_eq!(body["data"], "RESUME");
        let request = &body["sessionRequestData"];
        assert_eq!(request["deviceHashId"], "stable-device");
        assert_eq!(request["appLaunchMode"], 2);
        assert_eq!(request["enablePersistingInGameSettings"], true);
        assert!(request.get("clientRequestMonitorSettings").is_none());
        assert!(request.get("requestedStreamingFeatures").is_none());
        assert!(
            request["metaData"]
                .as_array()
                .unwrap()
                .iter()
                .all(|entry| entry["key"] != "clientPhysicalResolution")
        );
    }

    #[test]
    fn resume_waits_for_fresh_ready_status_and_native_endpoints() {
        for status in [1, 6, 2, 3] {
            let mut info =
                json!({"status":status, "phase":session_phase(status), "rtspsEndpoints":[]});
            mark_resume_progress(&mut info);
            assert_eq!(info["resumePending"], true);
            assert_eq!(info["phase"], "resuming");
        }
        for status in [2, 3] {
            let mut info = json!({"status":status, "phase":session_phase(status),
                "rtspsEndpoints":["rtsps://example.invalid:48010"]});
            mark_resume_progress(&mut info);
            assert_eq!(info["resumePending"], false);
            assert_eq!(info["phase"], session_phase(status));
        }
    }

    #[test]
    fn session_requests_keep_the_classic_nvst_client_identity() {
        let headers = cloudmatch_headers("token", "device-id").unwrap();
        assert_eq!(headers["nv-client-type"], "NATIVE");
        assert_eq!(headers["nv-client-streamer"], "NVIDIA-CLASSIC");
    }

    #[test]
    fn session_dpi_uses_reported_screen_dpi() {
        let body = build_create_body(
            "1",
            &json!({"screenDpi":254,"devicePixelRatio":2.0}),
            &json!({"resolution":"3456x2160","fps":120}),
            "device",
        );
        assert_eq!(
            body["sessionRequestData"]["clientRequestMonitorSettings"][0]["dpi"],
            254
        );
        let body = build_create_body(
            "1",
            &json!({"devicePixelRatio":2.0}),
            &json!({"resolution":"2560x1600","fps":120}),
            "device",
        );
        assert_eq!(
            body["sessionRequestData"]["clientRequestMonitorSettings"][0]["dpi"],
            192
        );
    }

    #[test]
    fn builds_a_stable_official_session_shape() {
        let body = build_create_body(
            "12345",
            &json!({
                "supportsInGameSettingsPersistence":true,
                "title":"Portal 2",
                "accountLinked":true,
                "appLaunchMode":"gamepadFriendly"
            }),
            &json!({
                "resolution":"2560x1440","fps":120,"maxBitrateMbps":80,
                "codec":"av1","colorQuality":"10bit_420","transportMode":"webrtc",
                "enableCloudGsync":true,"enableL4S":true,"enablePersistingInGameSettings":true
            }),
            "device-id",
        );
        let request = &body["sessionRequestData"];
        assert_eq!(request["appId"], 12345);
        assert_eq!(request["deviceHashId"], "device-id");
        assert_eq!(
            request["clientRequestMonitorSettings"][0]["widthInPixels"],
            2560
        );
        // Codec, bitrate ceiling, and the dynamic quality policy stay
        // client-side: the official request carries neither, resolving the codec
        // locally and the policy at RTSP ANNOUNCE time.
        assert!(request["requestedStreamingFeatures"].get("codec").is_none());
        assert!(
            request["requestedStreamingFeatures"]
                .get("maxBitrateKbps")
                .is_none()
        );
        assert!(request.get("externalAppId").is_none());
        assert_eq!(request["enablePersistingInGameSettings"], true);
        assert_eq!(request["internalTitle"], "Portal 2");
        assert_eq!(request["accountLinked"], true);
        assert_eq!(request["appLaunchMode"], 2);
        assert_eq!(request["secureRTSPSupported"], true);
        assert!(
            request["metaData"]
                .as_array()
                .expect("metadata")
                .iter()
                .all(|entry| entry["key"] != "GSStreamerType")
        );
        assert!(
            request["requestedStreamingFeatures"]
                .get("dynamicStreamingMode")
                .is_none()
        );
    }

    #[test]
    fn launch_mode_defaults_to_normal_and_maps_explicit_requests() {
        for (mode, expected) in [
            (Value::Null, 1),
            (json!("default"), 1),
            (json!("gamepadFriendly"), 2),
            (json!("touchFriendly"), 3),
            (json!("unknown"), 1),
        ] {
            let body = build_create_body(
                "12345",
                &json!({"appLaunchMode": mode}),
                &json!({"controllerMode":true,"launchInConsoleMode":true}),
                "device-id",
            );
            assert_eq!(body["sessionRequestData"]["appLaunchMode"], expected);
        }
    }

    #[test]
    fn native_session_requests_use_the_current_local_timezone_in_milliseconds() {
        let offset_before = client_timezone_offset_ms(*chrono::Local::now().offset());
        let created = build_create_body("12345", &json!({}), &json!({}), "device-id");
        let resumed = build_resume_body("12345", &json!({}), &json!({}), "device-id");
        let offset_after = client_timezone_offset_ms(*chrono::Local::now().offset());
        for body in [created, resumed] {
            let offset = body["sessionRequestData"]["clientTimezoneOffset"]
                .as_i64()
                .unwrap();
            assert!(offset == offset_before || offset == offset_after);
        }
    }

    #[test]
    fn client_timezone_offset_is_local_minus_utc_in_milliseconds() {
        let hours = |h: i32| chrono::FixedOffset::east_opt(h * 3600).unwrap();
        assert_eq!(client_timezone_offset_ms(hours(-5)), -18_000_000);
        assert_eq!(client_timezone_offset_ms(hours(0)), 0);
        assert_eq!(client_timezone_offset_ms(hours(1)), 3_600_000);
        let kathmandu = chrono::FixedOffset::east_opt(5 * 3600 + 45 * 60).unwrap();
        assert_eq!(client_timezone_offset_ms(kathmandu), 20_700_000);
    }

    #[test]
    fn session_metadata_matches_the_official_pair_set() {
        let body = build_create_body("12345", &json!({}), &json!({}), "device-id");
        let metadata = body["sessionRequestData"]["metaData"].as_array().unwrap();
        assert_eq!(metadata[1]["key"], "SubSessionId");
        assert_eq!(metadata[1]["value"].as_str().unwrap().len(), 36);
        assert_eq!(metadata[2], json!({"key":"surroundAudioInfo","value":"2"}));
    }

    #[test]
    fn session_metadata_contains_only_owned_values() {
        let body = build_create_body(
            "12345",
            &json!({"zone":"eu-netherlands-north.cloudmatchbeta.nvidiagrid.net",
                "networkType":"Ethernet", "ClientImeSupport":"1",
                "latency@eu-netherlands-north.cloudmatchbeta.nvidiagrid.net":12}),
            &json!({"resolution":"2560x1440", "windowWidth":2560, "windowHeight":1440,
                "nativeHdrDisplay":{"minimumNits":0.005,"maximumNits":620}}),
            "device-id",
        );
        let metadata = body["sessionRequestData"]["metaData"].as_array().unwrap();
        assert_eq!(metadata.len(), 3);
        assert_eq!(metadata[0], json!({"key":"wssignaling","value":"1"}));
        assert_eq!(metadata[1]["key"], "SubSessionId");
        assert_eq!(metadata[2]["key"], "surroundAudioInfo");
        assert!(metadata.iter().all(|entry| {
            !matches!(
                entry["key"].as_str(),
                Some("networkType" | "ClientImeSupport" | "clientPhysicalResolution")
            ) && !entry["key"].as_str().unwrap().starts_with("latency@")
        }));
    }

    #[test]
    fn concrete_create_zones_bypass_local_region_but_auto_discovers_it() {
        let selected = json!({"metaData":[
            {"key":"local-region","value":"nearest"},
            {"key":"nearest","value":"https://nearest.partner.example/"},
            {"key":"gfn-regions","value":"queue"},
            {"key":"queue","value":"https://np-queue.nvidiagrid.net/"}
        ]});
        let (requested, server) = session_server(vec![(200, selected)], |_| {});
        let client = Client::builder().no_proxy().build().unwrap();
        let service = CloudMatchService::new(client.clone());
        let auth = conflict_auth();
        for (params, settings, expected) in [
            (
                json!({"streamingBaseUrl":"https://chosen.partner.example/", "zone":"chosen"}),
                json!({}),
                "https://chosen.partner.example/",
            ),
            (
                json!({}),
                json!({"region":"https://chosen.partner.example/"}),
                "https://chosen.partner.example/",
            ),
            (
                json!({"streamingBaseUrl":"https://np-queue.nvidiagrid.net/", "zone":"np-queue"}),
                json!({}),
                "https://np-queue.nvidiagrid.net/",
            ),
        ] {
            let chosen = requested_streaming_base(&params, &settings, &auth).unwrap();
            assert_eq!(chosen.as_str(), expected);
            assert_eq!(
                service
                    .create_base(&client, &chosen, &params, &settings, "token", "device")
                    .unwrap(),
                chosen
            );
        }
        assert_eq!(
            service
                .create_base(
                    &client,
                    &requested,
                    &json!({}),
                    &json!({}),
                    "token",
                    "device"
                )
                .unwrap()
                .as_str(),
            "https://nearest.partner.example/"
        );
        assert_eq!(server.join().unwrap(), ["GET /v2/serverInfo HTTP/1.1"]);
    }

    #[test]
    fn automatic_codec_delegates_selection_to_cloudmatch() {
        assert_eq!(codec_wire("auto"), 0);
        assert_eq!(codec_wire("unknown"), 0);
        assert_eq!(codec_wire("h264"), 1);
        assert_eq!(codec_wire("h265"), 2);
        assert_eq!(codec_wire("av1"), 3);
    }

    #[test]
    fn native_request_preserves_stream_quality_and_bandwidth() {
        let body = build_create_body(
            "12345",
            &json!({"title":"Portal 2"}),
            &json!({
                "resolution":"2560x1440",
                "fps":120,
                "maxBitrateMbps":75,
                "codec":"auto",
                "colorQuality":"10bit_444",
                "transportMode":"nvst"
            }),
            "device-id",
        );
        let features = &body["sessionRequestData"]["requestedStreamingFeatures"];
        assert!(features.get("codec").is_none());
        assert_eq!(features["bitDepth"], 1);
        assert_eq!(features["chromaFormat"], 1);
        assert!(features.get("maxBitrateKbps").is_none());
        assert!(features.get("dynamicStreamingMode").is_none());
        assert!(features.get("audioChannelCount").is_none());
        assert!(features.get("vsync").is_none());
        assert!(features.get("qosPolicy").is_none());
        assert!(features.get("touchSupport").is_none());
    }

    #[test]
    fn session_create_requests_the_documented_frame_rate_ceiling() {
        let hardware = json!({"protocolVersion":8, "videoBackends":[{"backend":"vaapi",
            "available":true, "codecs":[{"codec":"h265", "available":true,
                "colorQualities":["8bit_420"]}]}]});
        let software = json!({"protocolVersion":8, "videoBackends":[{"backend":"software",
            "available":true, "codecs":[{"codec":"h265", "available":true,
                "colorQualities":["8bit_420"]}]}]});
        let request = |resolution: &str, fps: i64, capabilities: &Value, entitled: i64| {
            let body = build_create_body(
                "12345",
                &json!({"title":"Portal 2", "runtimeCapabilities":capabilities,
                    "maxEntitledFps":entitled}),
                &json!({"resolution":resolution, "fps":fps, "codec":"h265"}),
                "device-id",
            );
            body["sessionRequestData"]["clientRequestMonitorSettings"][0]["framesPerSecond"].clone()
        };
        assert_eq!(request("1920x1080", 360, &hardware, 360), json!(360));
        assert_eq!(request("1920x1200", 360, &hardware, 360), json!(360));
        for resolution in [
            "2560x1440",
            "2560x1600",
            "3440x1440",
            "3840x2160",
            "3840x1080",
        ] {
            assert_eq!(
                request(resolution, 360, &hardware, 360),
                json!(240),
                "{resolution} must not request the full-HD-only tier"
            );
            assert_eq!(request(resolution, 240, &hardware, 360), json!(240));
        }
        assert_eq!(request("1920x1080", 999, &hardware, 360), json!(360));
        assert_eq!(request("1920x1080", 1, &hardware, 360), json!(30));
        assert_eq!(
            request("1920x1080", 360, &software, 360),
            json!(240),
            "a software-only decode path cannot request the top tier"
        );
        assert_eq!(
            request("1920x1080", 360, &json!({}), 360),
            json!(240),
            "an unreported capability probe is not affirmative support"
        );
        assert_eq!(
            request("1920x1080", 360, &hardware, 0),
            json!(240),
            "unconfirmed entitlement cannot request the top tier"
        );
        assert_eq!(
            request("1920x1080", 360, &hardware, 240),
            json!(240),
            "a 240 FPS entitlement cannot request the top tier"
        );
        assert_eq!(
            request("1920x1080", 360, &hardware, 120),
            json!(120),
            "a lower entitlement bounds the request"
        );
        assert_eq!(
            request("1920x1080", 240, &software, 0),
            json!(240),
            "base rates stay unaffected by the capability verdict"
        );
    }

    #[test]
    fn the_network_test_profile_matches_the_session_profile() {
        let hardware = json!({"protocolVersion":8, "videoBackends":[{"backend":"vaapi",
            "available":true, "codecs":[{"codec":"h265", "available":true,
                "colorQualities":["8bit_420"]}]}]});
        let software = json!({"protocolVersion":8, "videoBackends":[{"backend":"software",
            "available":true, "codecs":[{"codec":"h265", "available":true,
                "colorQualities":["8bit_420"]}]}]});
        let settings = json!({"resolution":"1920x1080", "fps":360, "codec":"h265"});
        for (capabilities, entitled, expected) in [
            (&hardware, 360_i64, 360_i64),
            (&software, 360, 240),
            (&json!({}), 360, 240),
            (&hardware, 0, 240),
            (&hardware, 120, 120),
        ] {
            let params = json!({"runtimeCapabilities":capabilities, "maxEntitledFps":entitled});
            let session = build_create_body("12345", &params, &settings, "device-id");
            let session_fps =
                session["sessionRequestData"]["clientRequestMonitorSettings"][0]["framesPerSecond"]
                    .clone();
            let profile = network_test_display_profile(&settings, &params);
            let allocation = crate::network_test::allocation_body("GFN-PC", profile);
            assert_eq!(profile.width, 1920);
            assert_eq!(profile.height, 1080);
            assert_eq!(
                allocation["netTestRequestData"]["netTestProfile"]["framesPerSecond"], session_fps,
                "the allocation profile must match the session profile for {capabilities}"
            );
            assert_eq!(session_fps, json!(expected), "{capabilities}");
        }
    }

    #[test]
    fn manual_av1_uses_native_nvst_even_with_a_legacy_transport_value() {
        let body = build_create_body(
            "12345",
            &json!({"title":"Portal 2"}),
            &json!({
                "codec":"av1",
                "colorQuality":"10bit_420",
                "transportMode":"webrtc"
            }),
            "device-id",
        );
        let request = &body["sessionRequestData"];
        assert!(request["requestedStreamingFeatures"].get("codec").is_none());
        assert_eq!(request["requestedStreamingFeatures"]["bitDepth"], 1);
        assert_eq!(request["requestedStreamingFeatures"]["chromaFormat"], 0);
        assert!(
            request["requestedStreamingFeatures"]
                .get("dynamicStreamingMode")
                .is_none()
        );
        assert_eq!(request["secureRTSPSupported"], true);
    }

    #[test]
    fn manual_av1_preserves_ten_bit_but_constrains_unsupported_444_chroma() {
        let body = build_create_body(
            "12345",
            &json!({"title":"Portal 2"}),
            &json!({"codec":"av1", "colorQuality":"10bit_444"}),
            "device-id",
        );
        let features = &body["sessionRequestData"]["requestedStreamingFeatures"];
        assert!(features.get("codec").is_none());
        assert_eq!(features["bitDepth"], 1);
        assert_eq!(features["chromaFormat"], 0);
    }

    #[test]
    fn resolved_capability_fallbacks_reach_the_request_unchanged() {
        let capabilities = json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
            "backend":"d3d11","platform":"windows","available":true,"codecs":[
                {"codec":"h264","available":true,"colorQualities":["8bit_420"]},
                {"codec":"h265","available":true,"hdrSupported":false,
                    "colorQualities":["8bit_420","10bit_420","10bit_444"]},
                {"codec":"av1","available":true,"colorQualities":["8bit_420","10bit_420"]}
            ]
        }]});
        for (requested, codec, depth, chroma, hdr) in [
            (
                json!({"codec":"av1","colorQuality":"10bit_444"}),
                "h265",
                1,
                1,
                0,
            ),
            (
                json!({"codec":"h264","colorQuality":"8bit_444"}),
                "h264",
                0,
                0,
                0,
            ),
            (
                json!({"codec":"h264","colorQuality":"10bit_420"}),
                "h264",
                0,
                0,
                0,
            ),
            (
                json!({"codec":"h265","colorQuality":"10bit_420","enableHdr":true}),
                "h265",
                1,
                0,
                0,
            ),
            (json!({"codec":"h264","enableHdr":true}), "h264", 0, 0, 0),
        ] {
            let resolved = crate::streamer::StreamerService::embedded_session_settings(
                &requested,
                &capabilities,
            )
            .unwrap();
            assert_eq!(resolved["codec"], codec, "{requested}");
            let body = build_create_body("123", &json!({}), &resolved, "device");
            let request = &body["sessionRequestData"];
            let features = &request["requestedStreamingFeatures"];
            assert_eq!(features["bitDepth"], depth, "{requested}");
            assert_eq!(features["chromaFormat"], chroma, "{requested}");
            assert_eq!(request["sdrHdrMode"], hdr, "{requested}");
            let profile = negotiated_profile(&request["clientRequestMonitorSettings"][0], features);
            assert_eq!(
                profile["colorQuality"], resolved["colorQuality"],
                "{requested}"
            );
        }
    }

    #[test]
    fn bandwidth_saving_stays_client_side_and_out_of_the_cloudmatch_request() {
        // The official client never sends dynamicStreamingMode to CloudMatch: the
        // bandwidth policy is an RTSP ANNOUNCE value resolved from live settings.
        for saved in [None, Some(false), Some(true)] {
            let mut settings = json!({
                "resolution":"1920x1080",
                "fps":60,
                "maxBitrateMbps":75
            });
            if let Some(saved) = saved {
                settings["saveBandwidth"] = json!(saved);
            }
            let body = build_create_body(
                "12345",
                &json!({"title":"Portal 2"}),
                &settings,
                "device-id",
            );
            assert!(
                body["sessionRequestData"]["requestedStreamingFeatures"]
                    .get("dynamicStreamingMode")
                    .is_none()
            );
        }
    }

    #[test]
    fn negotiated_profile_carries_the_session_dynamic_quality_policy() {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        let parse = |session| {
            session_info(&json!({"session":session}), &base, "", "123", "device").unwrap()
        };
        for (echoed, finalized, mode) in [
            (None, None, Value::Null),
            (Some(1), None, json!(1)),
            (Some(1), Some(0), json!(0)),
            (None, Some(3), json!(3)),
            (Some(7), None, Value::Null),
        ] {
            let mut session = json!({"sessionId":"seat","status":2});
            if let Some(echoed) = echoed {
                session["sessionRequestData"]["requestedStreamingFeatures"]["dynamicStreamingMode"] =
                    json!(echoed);
            }
            if let Some(finalized) = finalized {
                session["finalizedStreamingFeatures"]["dynamicStreamingMode"] = json!(finalized);
            }
            assert_eq!(
                parse(session)["negotiatedStreamProfile"]["dynamicStreamingMode"],
                mode
            );
        }
    }

    #[test]
    fn manual_h265_preserves_ten_bit_color_on_native_nvst() {
        let body = build_create_body(
            "12345",
            &json!({"title":"Portal 2"}),
            &json!({
                "codec":"h265",
                "colorQuality":"10bit_420",
                "transportMode":"nvst"
            }),
            "device-id",
        );
        let request = &body["sessionRequestData"];
        assert!(request["requestedStreamingFeatures"].get("codec").is_none());
        assert_eq!(request["requestedStreamingFeatures"]["bitDepth"], 1);
        assert_eq!(request["requestedStreamingFeatures"]["chromaFormat"], 0);
        assert!(
            request["requestedStreamingFeatures"]
                .get("dynamicStreamingMode")
                .is_none()
        );
        assert_eq!(request["secureRTSPSupported"], true);
    }

    #[test]
    fn manual_h264_stays_fixed_and_constrains_unsupported_color() {
        let body = build_create_body(
            "12345",
            &json!({"title":"Portal 2"}),
            &json!({
                "codec":"h264",
                "colorQuality":"10bit_444",
                "transportMode":"nvst"
            }),
            "device-id",
        );
        let features = &body["sessionRequestData"]["requestedStreamingFeatures"];
        assert!(features.get("codec").is_none());
        assert_eq!(features["bitDepth"], 0);
        assert_eq!(features["chromaFormat"], 0);
    }

    #[test]
    fn native_cloud_gsync_policy_overrides_the_general_toggle() {
        assert!(!resolved_cloud_gsync(&json!({
            "enableCloudGsync": true,
            "nativeCloudGsyncMode": "disabled"
        })));
        assert!(resolved_cloud_gsync(&json!({
            "enableCloudGsync": false,
            "nativeCloudGsyncMode": "forced"
        })));
        assert!(resolved_cloud_gsync(&json!({
            "enableCloudGsync": true,
            "nativeCloudGsyncMode": "auto"
        })));
    }

    #[test]
    fn parses_pending_and_ready_session_responses() {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        let pending = json!({
            "requestStatus":{"statusCode":1},
            "session":{"sessionId":"one","status":1,"queuePosition":42,
                "sessionControlInfo":{"ip":"np-ams-01.cloudmatchbeta.nvidiagrid.net"}}
        });
        let info = session_info(&pending, &base, "auto", "123", "device").unwrap();
        assert_eq!(info["phase"], "preparing");
        assert_eq!(info["queuePosition"], 42);
        assert_eq!(
            info["streamingBaseUrl"],
            "https://np-ams-01.cloudmatchbeta.nvidiagrid.net"
        );

        let ready = json!({
            "requestStatus":{"statusCode":1},
            "session":{"sessionId":"one","status":2,
                "connectionInfo":[{"usage":14,"appLevelProtocol":6,"ip":"80.1.2.3","port":443,"resourcePath":"/nvst/"}]}
        });
        let info = session_info(&ready, &base, "auto", "123", "device").unwrap();
        assert_eq!(info["signalingUrl"], "wss://80.1.2.3:443");
        assert_eq!(info["serverIp"], "80.1.2.3");
    }

    #[test]
    fn omitted_codec_keeps_the_client_selected_codec_through_hdr_preparation() {
        let base = Url::parse(DEFAULT_STREAMING_BASE).unwrap();
        let requested = json!({"codec":"h265","colorQuality":"10bit_420","enableHdr":true,"nativeHdrSupported":true});
        let body = build_create_body("123", &json!({}), &requested, "device");
        // The official request names no codec: color is negotiated, the codec
        // stays a client selection until the RTSP ANNOUNCE.
        assert!(
            body["sessionRequestData"]["requestedStreamingFeatures"]
                .get("codec")
                .is_none()
        );
        let initial = session_info(
            &json!({"session":{"sessionId":"omitted-codec","status":1,"sdrHdrMode":1}}),
            &base,
            "auto",
            "123",
            "device",
        )
        .unwrap();
        assert_eq!(initial["negotiatedStreamProfile"]["codec"], Value::Null);
        let capabilities = json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
            "backend":"videotoolbox","platform":"macos","available":true,"codecs":[{
                "codec":"h265","available":true,"hdrSupported":true,
                "colorQualities":["10bit_420"],"hdrColorQualities":["10bit_420"]
            }]
        }]});
        for status in [2, 3] {
            let mut ready = session_info(
                &json!({"session":{
                    "sessionId":"omitted-codec","status":status,"sdrHdrMode":1,
                    "finalizedStreamingFeatures":{"bitDepth":1,"chromaFormat":0}
                }}),
                &base,
                "auto",
                "123",
                "device",
            )
            .unwrap();
            assert_eq!(ready["negotiatedStreamProfile"]["codec"], Value::Null);
            preserve_session_profile(&mut ready, &initial);
            assert_eq!(ready["negotiatedStreamProfile"]["codec"], Value::Null);
            let prepared = crate::streamer::StreamerService::new()
                .prepare_embedded(
                    &json!({"session":ready,"runtimeCapabilities":capabilities}),
                    &json!({"codec":"h265","colorQuality":"10bit_420","enableHdr":true}),
                )
                .unwrap();
            assert_eq!(prepared["context"]["settings"]["codec"], "H265");
            assert_eq!(prepared["context"]["settings"]["enableHdr"], true);
        }
    }

    #[test]
    fn codec_inheritance_never_crosses_sessions_or_overrides_reported_values() {
        let base = Url::parse(DEFAULT_STREAMING_BASE).unwrap();
        let previous = json!({"sessionId":"same-seat","negotiatedStreamProfile":{
            "codec":"H265","codecSource":"request"
        }});
        let mut different = session_info(
            &json!({"session":{
                "sessionId":"other-seat","status":2
            }}),
            &base,
            "auto",
            "123",
            "device",
        )
        .unwrap();
        preserve_session_profile(&mut different, &previous);
        assert_eq!(different["negotiatedStreamProfile"]["codec"], Value::Null);
        for reported in [
            Value::Null,
            json!("unsupported"),
            json!("H264"),
            json!("AV1"),
        ] {
            let mut info = session_info(
                &json!({"session":{
                    "sessionId":"same-seat","status":2,"negotiatedStreamProfile":{"codec":reported}
                }}),
                &base,
                "auto",
                "123",
                "device",
            )
            .unwrap();
            let before = info.clone();
            preserve_session_profile(&mut info, &previous);
            assert_eq!(info, before);
            assert_eq!(info["negotiatedStreamProfile"]["codecSource"], "server");
        }
        for value in [Value::Null, json!(0), json!(99)] {
            let mut info = session_info(
                &json!({"session":{
                    "sessionId":"same-seat","status":2,"finalizedStreamingFeatures":{"codec":value}
                }}),
                &base,
                "auto",
                "123",
                "device",
            )
            .unwrap();
            preserve_session_profile(&mut info, &previous);
            assert_eq!(info["negotiatedStreamProfile"]["codec"], Value::Null);
            assert_eq!(info["negotiatedStreamProfile"]["codecSource"], "server");
        }
    }

    #[test]
    fn reported_codec_survives_later_partial_responses_without_reverting_to_request() {
        let base = Url::parse(DEFAULT_STREAMING_BASE).unwrap();
        let request = json!({"sessionId":"same-seat","negotiatedStreamProfile":{
            "codec":"H265","codecSource":"request"
        }});
        let mut regional = session_info(
            &json!({"session":{
                "sessionId":"same-seat","status":2,"negotiatedStreamProfile":{"codec":"AV1"}
            }}),
            &base,
            "auto",
            "123",
            "device",
        )
        .unwrap();
        preserve_session_profile(&mut regional, &request);
        let mut direct = session_info(&json!({"session":{
            "sessionId":"same-seat","status":2,"finalizedStreamingFeatures":{"bitDepth":1,"chromaFormat":0}
        }}), &base, "auto", "123", "device").unwrap();
        preserve_session_profile(&mut direct, &regional);
        preserve_session_profile(&mut direct, &request);
        assert_eq!(direct["negotiatedStreamProfile"]["codec"], "AV1");
        assert_eq!(direct["negotiatedStreamProfile"]["codecSource"], "server");
        assert_eq!(
            direct["negotiatedStreamProfile"]["colorQuality"],
            "10bit_420"
        );
    }

    #[test]
    fn active_updates_use_latest_codec_evidence_and_keep_returned_info_in_sync() {
        let base = Url::parse(DEFAULT_STREAMING_BASE).unwrap();
        let client = Client::new();
        let service = CloudMatchService::new(client.clone());
        let mut initial = json!({"sessionId":"same-seat","negotiatedStreamProfile":{
            "codec":"H265","codecSource":"request"
        }});
        service
            .store_active(&mut initial, &base, "auto", "123", client.clone())
            .unwrap();
        let mut stale = initial.clone();
        let mut reported = session_info(
            &json!({"session":{
                "sessionId":"same-seat","status":2,"negotiatedStreamProfile":{"codec":"AV1"}
            }}),
            &base,
            "auto",
            "123",
            "device",
        )
        .unwrap();
        service
            .store_active(&mut reported, &base, "auto", "123", client.clone())
            .unwrap();
        service
            .store_active(&mut stale, &base, "auto", "123", client.clone())
            .unwrap();
        assert_eq!(stale["negotiatedStreamProfile"]["codec"], "AV1");
        assert_eq!(stale["negotiatedStreamProfile"]["codecSource"], "server");
        assert_eq!(service.active.lock().unwrap().as_ref().unwrap().info, stale);
        let mut invalid = session_info(
            &json!({"session":{
                "sessionId":"same-seat","status":2,"negotiatedStreamProfile":{"codec":null}
            }}),
            &base,
            "auto",
            "123",
            "device",
        )
        .unwrap();
        service
            .store_active(&mut invalid, &base, "auto", "123", client.clone())
            .unwrap();
        let mut omitted = session_info(
            &json!({"session":{
                "sessionId":"same-seat","status":2
            }}),
            &base,
            "auto",
            "123",
            "device",
        )
        .unwrap();
        service
            .store_active(&mut omitted, &base, "auto", "123", client)
            .unwrap();
        assert_eq!(omitted["negotiatedStreamProfile"]["codec"], Value::Null);
    }

    #[test]
    fn active_keyboard_layout_survives_polling_but_not_a_different_session() {
        let client = Client::new();
        let service = CloudMatchService::new(client.clone());
        let base = Url::parse("https://prod.cloudmatchbeta.nvidiagrid.net/").unwrap();
        let mut created = json!({"sessionId":"seat-one", "keyboardLayout":"fr-FR"});
        service
            .store_active(&mut created, &base, "auto", "123", client.clone())
            .unwrap();

        let mut polled = json!({"sessionId":"seat-one", "status":2});
        service
            .store_active(&mut polled, &base, "auto", "123", client.clone())
            .unwrap();
        assert_eq!(polled["keyboardLayout"], "fr-FR");

        let mut resumed = json!({"sessionId":"seat-one", "keyboardLayout":"de-DE"});
        service
            .store_active(&mut resumed, &base, "auto", "123", client.clone())
            .unwrap();
        let mut polled = json!({"sessionId":"seat-one", "status":3});
        service
            .store_active(&mut polled, &base, "auto", "123", client.clone())
            .unwrap();
        assert_eq!(polled["keyboardLayout"], "de-DE");

        let mut different = json!({"sessionId":"seat-two"});
        service
            .store_active(&mut different, &base, "auto", "123", client)
            .unwrap();
        assert!(different["keyboardLayout"].is_null());
    }

    #[test]
    fn queue_position_prefers_seat_setup_info_and_skips_empty_containers() {
        assert_eq!(
            queue_position(&json!({"queuePosition":96,"seatSetupInfo":{"queuePosition":13}})),
            Some(13)
        );
        assert_eq!(
            queue_position(
                &json!({"queuePosition":0,"seatSetupInfo":{"queuePosition":0},
                "sessionProgress":{"queuePosition":7}})
            ),
            Some(7)
        );
        assert_eq!(
            queue_position(&json!({"seatSetupInfo":{"queuePosition":0}})),
            None
        );
    }

    #[test]
    fn active_queue_position_never_rises_for_the_same_session() {
        let client = Client::new();
        let service = CloudMatchService::new(client.clone());
        let base = Url::parse("https://prod.cloudmatchbeta.nvidiagrid.net/").unwrap();
        let mut shown = Vec::new();
        for (session_id, position) in [
            ("seat-one", json!(96)),
            ("seat-one", json!(13)),
            ("seat-one", json!(96)),
            ("seat-one", Value::Null),
            ("seat-one", json!(96)),
            ("seat-one", json!(4)),
            ("seat-two", json!(96)),
        ] {
            let mut polled = json!({"sessionId":session_id,"status":1,"queuePosition":position});
            service
                .store_active(&mut polled, &base, "auto", "123", client.clone())
                .unwrap();
            assert_eq!(
                service.active.lock().unwrap().as_ref().unwrap().info,
                polled
            );
            shown.push(polled["queuePosition"].clone());
        }
        assert_eq!(
            shown,
            [
                json!(96),
                json!(13),
                json!(13),
                Value::Null,
                json!(13),
                json!(4),
                json!(96)
            ]
        );
    }

    #[test]
    fn nested_negotiated_codec_reaches_hdr_preparation() {
        let base = Url::parse(DEFAULT_STREAMING_BASE).unwrap();
        let capabilities = json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
            "backend":"videotoolbox","platform":"macos","available":true,"codecs":[{
                "codec":"h265","available":true,"hdrSupported":true,
                "colorQualities":["10bit_420"],"hdrColorQualities":["10bit_420"]
            }]
        }]});
        let settings = json!({"codec":"h264","colorQuality":"8bit_420","enableHdr":false});
        for status in [2, 3] {
            for codec in ["H265", "HEVC", "hevc"] {
                let payload = json!({"session":{
                    "sessionId":"nested-codec", "status":status, "sdrHdrMode":1,
                    "negotiatedStreamProfile":{"codec":codec},
                    "finalizedStreamingFeatures":{"bitDepth":1,"chromaFormat":0}
                }});
                let info = session_info(&payload, &base, "auto", "123", "device").unwrap();
                assert_eq!(info["negotiatedStreamProfile"]["codec"], "H265");
                assert_eq!(info["negotiatedStreamProfile"]["colorQuality"], "10bit_420");
                let prepared = crate::streamer::StreamerService::new()
                    .prepare_embedded(
                        &json!({"session":info,"runtimeCapabilities":capabilities}),
                        &settings,
                    )
                    .unwrap();
                assert_eq!(prepared["context"]["settings"]["codec"], "H265");
                assert_eq!(prepared["context"]["settings"]["enableHdr"], true);
            }
        }
    }

    #[test]
    fn nested_negotiated_codec_overrides_feature_hints_without_guessing() {
        let base = Url::parse(DEFAULT_STREAMING_BASE).unwrap();
        for (codec, expected) in [
            (json!("H264"), json!("H264")),
            (json!("avc"), json!("H264")),
            (json!("AV1"), json!("AV1")),
            (json!("unsupported"), Value::Null),
            (json!(2), Value::Null),
            (json!(""), Value::Null),
            (Value::Null, Value::Null),
        ] {
            let payload = json!({"session":{
                "sessionId":"nested-codec", "status":2, "sdrHdrMode":1,
                "negotiatedStreamProfile":{"codec":codec},
                "sessionRequestData":{"requestedStreamingFeatures":{"codec":2}},
                "finalizedStreamingFeatures":{"codec":2,"bitDepth":1,"chromaFormat":0}
            }});
            let info = session_info(&payload, &base, "auto", "123", "device").unwrap();
            assert_eq!(info["negotiatedStreamProfile"]["codec"], expected);
        }
    }

    #[test]
    fn partial_finalized_features_preserve_returned_session_color_fields() {
        let base = Url::parse(DEFAULT_STREAMING_BASE).unwrap();
        let mut payload = json!({"session":{
            "sessionId":"color-seat", "status":2, "sdrHdrMode":1,
            "sessionRequestData":{
                "clientRequestMonitorSettings":[{"widthInPixels":2560,"heightInPixels":1440}],
                "requestedStreamingFeatures":{"codec":2,"bitDepth":1,"chromaFormat":0}
            },
            "finalizedStreamingFeatures":{}
        }});
        for finalized in [
            json!({}),
            json!({"maxBitrateKbps":50000}),
            json!({"codec":2}),
        ] {
            payload["session"]["finalizedStreamingFeatures"] = finalized;
            let info = session_info(&payload, &base, "auto", "123", "device").unwrap();
            assert_eq!(info["negotiatedStreamProfile"]["codec"], "H265");
            assert_eq!(info["negotiatedStreamProfile"]["colorQuality"], "10bit_420");
            assert_eq!(info["negotiatedStreamProfile"]["enableHdr"], true);
        }
        payload["session"]["sdrHdrMode"] = json!(0);
        payload["session"]["finalizedStreamingFeatures"] = json!({"chromaFormat":1});
        let info = session_info(&payload, &base, "auto", "123", "device").unwrap();
        assert_eq!(info["negotiatedStreamProfile"]["colorQuality"], "10bit_444");
        assert_eq!(info["negotiatedStreamProfile"]["enableHdr"], false);
        payload["session"]["finalizedStreamingFeatures"] = json!({"bitDepth":0});
        let info = session_info(&payload, &base, "auto", "123", "device").unwrap();
        assert_eq!(info["negotiatedStreamProfile"]["colorQuality"], "8bit_420");
        payload["session"]["finalizedStreamingFeatures"] = json!({"bitDepth":null});
        let info = session_info(&payload, &base, "auto", "123", "device").unwrap();
        assert!(info["negotiatedStreamProfile"]["colorQuality"].is_null());
    }

    #[test]
    fn cloudmatch_chroma_enums_are_not_nvst_chroma_format_ids() {
        for (chroma, expected) in [
            (0, json!("10bit_420")),
            (1, json!("10bit_444")),
            (2, Value::Null),
            (3, Value::Null),
        ] {
            let profile =
                negotiated_profile(&json!({}), &json!({"bitDepth":1,"chromaFormat":chroma}));
            assert_eq!(profile["colorQuality"], expected);
        }
    }

    #[test]
    fn rejects_untrusted_session_endpoints() {
        assert!(trusted_cloudmatch_base("http://prod.cloudmatchbeta.nvidiagrid.net").is_err());
        assert_eq!(
            trusted_cloudmatch_base("https://partner.example.com/v2/serverInfo?q=1")
                .unwrap()
                .as_str(),
            "https://partner.example.com/"
        );
        assert!(trusted_cloudmatch_base("https://partner.example.com:8443").is_err());
        assert!(trusted_cloudmatch_base("https://user@partner.example.com").is_err());
        assert!(trusted_cloudmatch_base("https://127.0.0.1").is_err());
        assert!(trusted_cloudmatch_base("https://seat.local").is_err());
        for address in [
            "10.0.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(trusted_learned_server_base(address).is_err(), "{address}");
        }
        assert!(trusted_learned_server_base("203.0.113.20").is_ok());
        assert!(trusted_learned_server_base("2001:db8::20").is_ok());
    }

    #[test]
    fn partner_control_host_and_status_take_precedence_over_early_signaling() {
        let zone = trusted_cloudmatch_base("https://zone.partner.example").unwrap();
        let payload = json!({"session":{"sessionId":"seat","status":1,
            "sessionControlInfo":{"ip":"control.partner.example","port":443},
            "connectionInfo":[
                {"usage":15,"appLevelProtocol":6,"ip":"media.partner.example","port":322},
                {"usage":14,"appLevelProtocol":6,"ip":"signaling.partner.example","port":322,
                    "resourcePath":"rtsps://other.partner.example:48322"}]}});
        let info = session_info(&payload, &zone, "zone.partner.example", "123", "device").unwrap();
        assert_eq!(info["streamingBaseUrl"], "https://control.partner.example");
        assert_eq!(info["phase"], "preparing");
        assert_eq!(
            info["rtspsEndpoints"],
            json!(["rtsps://signaling.partner.example:322"])
        );
        let mut ready = payload;
        ready["session"]["status"] = json!(2);
        ready["session"]["sessionControlInfo"]["ip"] = json!("forwarded.partner.example");
        let next = session_info(&ready, &zone, "zone.partner.example", "123", "device").unwrap();
        assert_eq!(
            next["streamingBaseUrl"],
            "https://forwarded.partner.example"
        );
        assert_eq!(next["phase"], "ready");
        ready["session"]["sessionControlInfo"]["port"] = json!(8443);
        assert_eq!(
            session_info(&ready, &zone, "zone.partner.example", "123", "device").unwrap()["streamingBaseUrl"],
            "https://zone.partner.example"
        );
    }

    #[test]
    fn signaling_entries_keep_cloudmatch_order_and_ignore_irrelevant_ports() {
        let base = trusted_cloudmatch_base(DEFAULT_STREAMING_BASE).unwrap();
        let payload = json!({"session":{"sessionId":"seat","status":2,"connectionInfo":[
            {"usage":14,"appLevelProtocol":5,"ip":"not-native.example","port":322},
            {"usage":15,"appLevelProtocol":6,"ip":"media.example","port":322},
            {"usage":14,"appLevelProtocol":1,"ip":"first.example","port":322},
            {"usage":16,"ip":"second.example","port":48322,"resourcePath":"rtsps://wrong.example:322"},
            {"usage":16,"ip":"bad.example","port":0},
            {"usage":16,"resourcePath":"rtsps://third.example:443","port":443}]}});
        let info = session_info(&payload, &base, "", "123", "device").unwrap();
        assert_eq!(
            info["rtspsEndpoints"],
            json!([
                "rtsps://first.example:322",
                "rtsps://second.example:48322",
                "rtsps://third.example:443"
            ])
        );
        assert_eq!(info["signalingUrl"], "wss://first.example:322");
    }

    fn network_test_udp_server(
        cap: u32,
        key: &[u8],
        session_id: &str,
    ) -> (std::net::SocketAddr, thread::JoinHandle<usize>) {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let address = socket.local_addr().unwrap();
        let key = key.to_vec();
        let session_id = session_id.as_bytes().to_vec();
        let worker = thread::spawn(move || {
            let mut served = 0_usize;
            let mut buffer = vec![0_u8; 4096];
            while let Ok((length, peer)) = socket.recv_from(&mut buffer) {
                let Ok(request) =
                    crate::network_test::NetworkTestMessage::decode(&buffer[..length])
                else {
                    continue;
                };
                let Some(size) = request.payload_size() else {
                    continue;
                };
                if !request.verify(&key).unwrap_or(false) || size > cap {
                    continue;
                }
                let mut reply = crate::network_test::NetworkTestMessage::default();
                reply.set_message_type(crate::network_test::MESSAGE_TYPE_MTU_RESPONSE);
                reply.set_session_id(session_id.clone());
                reply.set_payload_size(size);
                let datagram = reply.encode_response(size as usize);
                let _ = socket.send_to(&datagram, peer);
                served += 1;
            }
            served
        });
        (address, worker)
    }

    #[test]
    fn measured_network_test_session_reaches_allocation_and_the_session_context() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::sync::{Arc, Mutex};

        let key: [u8; 32] = [0x7e; 32];
        let (udp_address, udp_server) = network_test_udp_server(1_200, &key, "nt-1");

        let allocation = json!({
            "requestStatus":{"requestId":"req-1","serverId":"zone-1","statusCode":0},
            "netTestSession":{
                "sessionId":"nt-1",
                "serverId":"zone-1",
                "hmacKey":"~".repeat(32),
                "connectionInfo":[{
                    "ip":udp_address.ip().to_string(),
                    "port":udp_address.port(),
                    "appLevelProtocol":5
                }],
                "netTestThresholds":{
                    "recommendedBandwidthMBPS":50.0,
                    "requiredBandwidthMBPS":25.0,
                    "recommendedLatencyMS":40.0,
                    "requiredLatencyMS":80.0,
                    "recommendedPacketLossPct":1.0,
                    "requiredPacketLossPct":3.0
                }
            }
        });
        let create_reply = json!({
            "requestStatus":{"statusCode":1},
            "session":{
                "sessionId":"seat-1",
                "status":2,
                "connectionInfo":[{
                    "ip":"127.0.0.1","port":49_100,"usage":14,"resourcePath":"/nvst/"
                }]
            }
        });

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let recorded: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let server_records = Arc::clone(&recorded);
        let server = thread::spawn(move || {
            for (status, body) in [
                (200_u16, allocation.to_string()),
                (200, create_reply.to_string()),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut length = 0_usize;
                let mut line = String::new();
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut payload = vec![0_u8; length];
                reader.read_exact(&mut payload).unwrap();
                server_records.lock().unwrap().push((
                    request_line.trim().to_owned(),
                    String::from_utf8_lossy(&payload).into_owned(),
                ));
                write!(
                    stream,
                    "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });

        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let service = CloudMatchService::new(client.clone());
        let created = service
            .create_at(
                &json!({"appId":"123", "networkTest":true}),
                &json!({}),
                &conflict_auth(),
                "device",
                || Ok((client, base)),
            )
            .unwrap();

        let info = &created["session"];
        assert_eq!(info["sessionId"], "seat-1");
        assert_eq!(info["networkTest"]["sessionId"], "nt-1");
        assert_eq!(info["networkTest"]["status"], "measured");
        assert_eq!(info["networkTestSessionId"], "nt-1");
        assert_eq!(info["networkTest"]["zone"], "127.0.0.1");
        let measured = info["networkTest"]["measuredDatagramBytes"]
            .as_u64()
            .expect("measured datagram size");
        assert!(measured <= 1_200, "measured {measured}");
        assert!(measured + 32 >= 1_200, "measured {measured}");
        assert!(info["networkTest"]["probes"].as_u64().unwrap_or_default() > 0);

        server.join().unwrap();
        let received = recorded.lock().unwrap().clone();
        assert_eq!(received.len(), 2);
        assert!(received[0].0.starts_with("POST /v2/nettestsession"));
        assert!(received[0].1.contains("\"clientPlatformName\""));
        assert!(received[1].0.starts_with("POST /v2/session"));
        assert!(
            received[1].1.contains("\"networkTestSessionId\":\"nt-1\""),
            "allocation body carries the measured session: {}",
            received[1].1
        );

        assert!(
            udp_server.join().unwrap() > 0,
            "the probe never reached the authenticated server"
        );
    }

    #[test]
    fn a_session_without_a_response_key_refuses_to_probe() {
        let (base, server) = session_server(
            vec![
                (
                    200,
                    json!({"netTestSession":{
                        "sessionId":"nt-nokey",
                        "connectionInfo":[{
                            "ip":"127.0.0.1","port":49_100,"appLevelProtocol":5
                        }],
                        "netTestThresholds":{
                            "recommendedBandwidthMBPS":50.0,"requiredBandwidthMBPS":25.0,
                            "recommendedLatencyMS":40.0,"requiredLatencyMS":80.0,
                            "recommendedPacketLossPct":1.0,"requiredPacketLossPct":3.0
                        }
                    }}),
                ),
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"B","status":2}}),
                ),
            ],
            |_| {},
        );
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let service = CloudMatchService::new(client.clone());
        let created = service
            .create_at(
                &json!({"appId":"123", "networkTest":true}),
                &json!({}),
                &conflict_auth(),
                "device",
                || Ok((client, base)),
            )
            .unwrap();
        assert_eq!(created["session"]["networkTest"]["status"], "unavailable");
        assert_eq!(
            created["session"]["networkTest"]["code"],
            "network-test-key-unavailable"
        );
        assert!(
            created["session"]["networkTestSessionId"].is_null(),
            "no session is advertised without a verified measurement"
        );
        let received = server.join().unwrap();
        assert_eq!(received.len(), 2);
        assert!(
            received[0].starts_with("POST /v2/nettestsession"),
            "{}",
            received[0]
        );
        assert!(received[1].starts_with("POST /v2/session"));
    }

    #[test]
    fn a_stalled_network_test_allocation_times_out() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let (release, finished) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            finished.recv_timeout(Duration::from_secs(12)).unwrap();
            drop(stream);
        });
        let client = Client::builder().no_proxy().build().unwrap();
        let error =
            try_network_test_session(&client, &base, "token", "device", &json!({}), &json!({}))
                .unwrap_err();
        assert_eq!(error.code, "network_error");
        release.send(()).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn a_cancelled_request_never_reaches_the_network_test_allocation() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        listener.set_nonblocking(true).unwrap();
        let client = Client::builder().no_proxy().build().unwrap();
        let requests = std::sync::Arc::new(crate::requests::Requests::default());
        let permit = requests.admit("nettest", "session.create").unwrap();
        requests.cancel("nettest");
        let result = crate::requests::scope(permit.token.clone(), || {
            try_network_test_session(&client, &base, "token", "device", &json!({}), &json!({}))
        });
        assert_eq!(result.unwrap_err().code, "cancelled");
        assert!(
            matches!(listener.accept(), Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock),
            "a cancelled request must not open a connection"
        );
    }

    #[test]
    fn the_network_test_setting_enables_the_probe() {
        use std::io::Write;
        use std::sync::{Arc, Mutex};

        let key: [u8; 32] = [0x7e; 32];
        let (udp_address, udp_server) = network_test_udp_server(1_200, &key, "nt-1");
        let allocation = json!({
            "netTestSession":{
                "sessionId":"nt-1",
                "serverId":"zone-1",
                "hmacKey":"~".repeat(32),
                "connectionInfo":[{
                    "ip":udp_address.ip().to_string(),
                    "port":udp_address.port(),
                    "appLevelProtocol":5
                }],
                "netTestThresholds":{
                    "recommendedBandwidthMBPS":50.0,"requiredBandwidthMBPS":25.0,
                    "recommendedLatencyMS":40.0,"requiredLatencyMS":80.0,
                    "recommendedPacketLossPct":1.0,"requiredPacketLossPct":3.0
                }
            }
        });
        let create_reply = json!({
            "requestStatus":{"statusCode":1},
            "session":{"sessionId":"seat-1","status":2}
        });
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let recorded: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let server_records = Arc::clone(&recorded);
        let server = thread::spawn(move || {
            for (status, body) in [
                (200_u16, allocation.to_string()),
                (200, create_reply.to_string()),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = std::io::BufReader::new(&stream);
                let mut request_line = String::new();
                std::io::BufRead::read_line(&mut reader, &mut request_line).unwrap();
                let mut length = 0_usize;
                let mut line = String::new();
                loop {
                    line.clear();
                    assert!(std::io::BufRead::read_line(&mut reader, &mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                server_records
                    .lock()
                    .unwrap()
                    .push(request_line.trim().to_owned());
                let mut payload = vec![0_u8; length];
                std::io::Read::read_exact(&mut reader, &mut payload).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });

        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let service = CloudMatchService::new(client.clone());
        let created = service
            .create_at(
                &json!({"appId":"123"}),
                &json!({"networkTest":true}),
                &conflict_auth(),
                "device",
                || Ok((client, base)),
            )
            .unwrap();
        assert_eq!(created["session"]["networkTest"]["status"], "measured");
        assert_eq!(created["session"]["networkTestSessionId"], "nt-1");
        server.join().unwrap();
        let received = recorded.lock().unwrap().clone();
        assert_eq!(received.len(), 2);
        assert!(
            received[0].starts_with("POST /v2/nettestsession"),
            "{}",
            received[0]
        );
        assert!(udp_server.join().unwrap() > 0, "the setting never probed");
    }

    #[test]
    fn a_zone_without_network_test_keeps_the_previous_allocation_body() {
        let (base, server) = session_server(
            vec![(
                200,
                json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"A","status":1}}),
            )],
            |_| {},
        );
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let service = CloudMatchService::new(client.clone());
        let created = service
            .create_at(
                &json!({"appId":"123"}),
                &json!({}),
                &conflict_auth(),
                "device",
                || Ok((client, base)),
            )
            .unwrap();
        assert_eq!(created["session"]["networkTest"]["status"], "not_requested");
        assert!(created["session"]["networkTestSessionId"].is_null());
        server.join().unwrap();
    }

    #[test]
    fn an_oversized_chunked_allocation_response_is_rejected() {
        use std::io::Write;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = vec![0_u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 200 Fixture\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            );
            let chunk = vec![b'x'; 64 * 1024];
            let mut written = 0_usize;
            while written <= MAXIMUM_NETWORK_TEST_RESPONSE_BYTES as usize {
                let _ = stream.write_all(format!("{:x}\r\n", chunk.len()).as_bytes());
                let _ = stream.write_all(&chunk);
                let _ = stream.write_all(b"\r\n");
                written += chunk.len();
            }
        });
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let error =
            try_network_test_session(&client, &base, "token", "device", &json!({}), &json!({}))
                .unwrap_err();
        assert_eq!(error.code, "network-test-rejected", "{}", error.message);
        assert!(error.message.contains("size limit"), "{}", error.message);
        worker.join().unwrap();
    }

    #[test]
    fn the_persisted_network_test_setting_reaches_session_creation() {
        let directory = tempfile::tempdir().unwrap();
        let mut store =
            crate::settings::SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
        assert_eq!(store.all()["networkTest"], false, "the setting ships off");

        let key: [u8; 32] = [0x7e; 32];
        let (udp_address, udp_server) = network_test_udp_server(1_200, &key, "nt-1");
        let allocation = json!({
            "netTestSession":{
                "sessionId":"nt-1",
                "serverId":"zone-1",
                "hmacKey":"~".repeat(32),
                "connectionInfo":[{
                    "ip":udp_address.ip().to_string(),
                    "port":udp_address.port(),
                    "appLevelProtocol":5
                }],
                "netTestThresholds":{
                    "recommendedBandwidthMBPS":50.0,"requiredBandwidthMBPS":25.0,
                    "recommendedLatencyMS":40.0,"requiredLatencyMS":80.0,
                    "recommendedPacketLossPct":1.0,"requiredPacketLossPct":3.0
                }
            }
        });
        let (base, server) = session_server(
            vec![
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"A","status":1}}),
                ),
                (200, json!({})),
                (200, allocation),
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"B","status":2}}),
                ),
            ],
            |_| {},
        );
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let service = CloudMatchService::new(client.clone());

        let created = service
            .create_at(
                &json!({"appId":"123"}),
                &store.all(),
                &conflict_auth(),
                "device",
                || Ok((client.clone(), base.clone())),
            )
            .unwrap();
        assert_eq!(created["session"]["networkTest"]["status"], "not_requested");
        service.finish_create("A", false).unwrap();

        store.set("networkTest", json!(true)).unwrap();
        let restored =
            crate::settings::SettingsStore::load(Some(directory.path().to_path_buf())).unwrap();
        assert_eq!(restored.all()["networkTest"], true, "the setting persists");

        let created = service
            .create_at(
                &json!({"appId":"123"}),
                &restored.all(),
                &conflict_auth(),
                "device",
                || Ok((client, base)),
            )
            .unwrap();
        assert_eq!(created["session"]["networkTest"]["status"], "measured");
        assert_eq!(created["session"]["networkTestSessionId"], "nt-1");

        let received = server.join().unwrap();
        assert_eq!(received.len(), 4, "{received:?}");
        assert!(received[0].starts_with("POST /v2/session"), "{received:?}");
        let probe = received
            .iter()
            .position(|line| line.starts_with("POST /v2/nettestsession"))
            .expect("the opt-in probe runs");
        assert_eq!(
            probe, 2,
            "the default-off create must not probe: {received:?}"
        );
        assert!(udp_server.join().unwrap() > 0);
    }

    #[test]
    fn a_path_without_a_confirmed_datagram_is_reported_unmeasured() {
        let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let silent_address = silent.local_addr().unwrap();
        let (base, server) = session_server(
            vec![
                (
                    200,
                    json!({"netTestSession":{
                        "sessionId":"nt-silent",
                        "serverId":"zone-1",
                        "hmacKey":"~".repeat(32),
                        "connectionInfo":[{
                            "ip":silent_address.ip().to_string(),
                            "port":silent_address.port(),
                            "appLevelProtocol":5
                        }],
                        "netTestThresholds":{
                            "recommendedBandwidthMBPS":50.0,"requiredBandwidthMBPS":25.0,
                            "recommendedLatencyMS":40.0,"requiredLatencyMS":80.0,
                            "recommendedPacketLossPct":1.0,"requiredPacketLossPct":3.0
                        }
                    }}),
                ),
                (
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"A","status":2}}),
                ),
            ],
            |_| {},
        );
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let service = CloudMatchService::new(client.clone());
        let created = service
            .create_at(
                &json!({"appId":"123", "networkTest":true}),
                &json!({}),
                &conflict_auth(),
                "device",
                || Ok((client, base)),
            )
            .unwrap();
        let measured = &created["session"]["networkTest"];
        assert_eq!(measured["status"], "unmeasured");
        assert!(measured["measuredDatagramBytes"].is_null());
        assert!(measured["probes"].as_u64().unwrap_or_default() > 0);
        assert!(
            created["session"]["networkTestSessionId"].is_null(),
            "an unconfirmed path must not advertise an unmeasured session"
        );
        assert_eq!(created["session"]["sessionId"], "A");
        server.join().unwrap();
    }
}
