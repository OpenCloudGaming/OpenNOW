use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use opennow_streamer_protocol::SessionContext;
use opennow_streamer_transport::ReservedNvstBundle;
use serde_json::{Value, json};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::{HeaderValue, Uri};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket, client_tls};

#[path = "nvst_rtsp_alliance.rs"]
pub(crate) mod alliance;

const SETUP_PEER_RETRY_ROUNDS: u32 = 3;
const SETUP_PEER_RETRY_DELAY: Duration = Duration::from_secs(3);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(2);
const CONTROL_PING_EXPIRY: Duration = Duration::from_secs(5);
const MAX_STREAM_BITRATE_MBPS: u64 = 200;
// GeForce NOW 2.0.87.131 reports video[0].timeoutLengthMs=8000 and
// video[0].sendFrameTimeoutMs=7000. Waiting sixty seconds left a dead Mjolnir media leg on screen
// while audio/control remained alive; use the official receiver timeout so the existing bounded
// transport recovery runs promptly.
const VIDEO_TIMEOUT_MS: u64 = 8_000;

#[derive(Debug)]
pub struct NvstRtspError {
    pub code: &'static str,
    pub message: String,
}

impl NvstRtspError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

struct RtspResponse {
    status: u16,
    status_text: String,
    headers: HashMap<String, String>,
    body: String,
}

struct RtspClient {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    cseq: u64,
    buffer: String,
}

struct VideoSetup {
    response: RtspResponse,
    peer: (String, u16),
    bundle_fallback: bool,
}

struct SweepFailure {
    error: NvstRtspError,
    peerless_200: Option<Box<RtspResponse>>,
}

#[derive(Clone, Copy)]
struct BundleEndpoint<'a> {
    ip: &'a str,
    port: u32,
    source: &'static str,
}

/// Resolves the ICE/DTLS bundle peer the way GFN's `getBundlePortNumber` does: the
/// CloudMatch BUNDLE connection (usage 17) wins over the VIDEO one (usage 2), which
/// alliance seats publish as a separate NAT mapping.
fn bundle_endpoint(context: &SessionContext) -> Option<BundleEndpoint<'_>> {
    cloudmatch_endpoint(context, CLOUDMATCH_BUNDLE_USAGE)
        .map(|(ip, port)| BundleEndpoint {
            ip,
            port: u32::from(port),
            source: "cloudmatch-bundle",
        })
        .or_else(|| {
            context
                .session
                .media_connection_info
                .as_ref()
                .map(|media| BundleEndpoint {
                    ip: &media.ip,
                    port: media.port,
                    source: "cloudmatch-media",
                })
        })
}

const CLOUDMATCH_PROTOCOL_TCP: u32 = 1;
const CLOUDMATCH_CONTROL_USAGE: u32 = 1;
const CLOUDMATCH_VIDEO_USAGE: u32 = 2;
const CLOUDMATCH_AUDIO_USAGE: u32 = 3;
const CLOUDMATCH_BUNDLE_USAGE: u32 = 17;

fn cloudmatch_endpoint(context: &SessionContext, usage: u32) -> Option<(&str, u16)> {
    context
        .session
        .connection_info
        .iter()
        .flatten()
        .find_map(|connection| {
            let ip = connection.ip.as_deref()?;
            let port = u16::try_from(connection.port)
                .ok()
                .filter(|port| *port != 0)?;
            (connection.usage == usage
                && connection.protocol != Some(CLOUDMATCH_PROTOCOL_TCP)
                && ip.parse::<IpAddr>().is_ok())
            .then_some((ip, port))
        })
}

struct SeparateEndpoints<'a> {
    video: (&'a str, u16),
    bundle: (&'a str, u16),
}

/// The peers of a seat that names none in SETUP but maps its ports one by one in
/// CloudMatch, as YES does. The official client then uses a socket for each, and
/// sends DTLS on the bundle port at once: no ICE runs there. Which port carries the
/// bundle is the offer's `clientBundlePortUsage`, in NVST's own numbering, and its
/// default 0 is the UDP control port, not CloudMatch's BUNDLE one.
fn separate_endpoints<'a>(
    context: &'a SessionContext,
    describe: &str,
) -> Option<SeparateEndpoints<'a>> {
    if !alliance::enabled(context)
        || context.session.extra.get("myYes").and_then(Value::as_bool) != Some(true)
    {
        return None;
    }
    let usage = match sdp_attribute(describe, "general.clientBundlePortUsage").as_deref() {
        None | Some("" | "0") => CLOUDMATCH_CONTROL_USAGE,
        Some("1") => CLOUDMATCH_VIDEO_USAGE,
        Some("2") => CLOUDMATCH_AUDIO_USAGE,
        Some("7") => CLOUDMATCH_BUNDLE_USAGE,
        Some(_) => return None,
    };
    let bundle = cloudmatch_endpoint(context, usage)?;
    let video = cloudmatch_endpoint(context, CLOUDMATCH_VIDEO_USAGE)?;
    (video != bundle).then_some(SeparateEndpoints { video, bundle })
}

impl RtspClient {
    #[allow(clippy::too_many_arguments)]
    fn setup_video(
        &mut self,
        control: &str,
        target: &str,
        headers: &[(&str, String)],
        client_port: u16,
        bundle_video_peer: Option<(String, u16)>,
    ) -> Result<VideoSetup, NvstRtspError> {
        self.setup_video_with_retry(
            control,
            target,
            headers,
            client_port,
            SETUP_PEER_RETRY_ROUNDS,
            SETUP_PEER_RETRY_DELAY,
            bundle_video_peer,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn setup_video_with_retry(
        &mut self,
        control: &str,
        target: &str,
        headers: &[(&str, String)],
        client_port: u16,
        max_peer_retries: u32,
        peer_retry_delay: Duration,
        bundle_video_peer: Option<(String, u16)>,
    ) -> Result<VideoSetup, NvstRtspError> {
        // A rig whose video streamer is still starting answers SETUP with 200
        // but no Transport peer yet. Re-sweep on a bounded pace then: the
        // official client negotiates through progress callbacks instead of
        // one fast burst. Pure rejections (400/404/459+) mean the forms are
        // wrong for this server, so those still fail immediately.
        let candidates = video_setup_candidates(control, target);
        let deadline = Instant::now() + REQUEST_TIMEOUT;
        let mut headers = headers.to_vec();
        headers.push(("Transport", String::new()));
        let transport_index = headers.len() - 1;
        let mut round = 0u32;
        let mut peerless_200_seen = false;
        loop {
            match self.setup_video_sweep(
                &candidates,
                &mut headers,
                transport_index,
                client_port,
                &deadline,
            ) {
                Ok(setup) => return Ok(setup),
                Err(failure) => {
                    if let Some(response) = failure.peerless_200 {
                        peerless_200_seen = true;
                        if let Some(peer) = bundle_video_peer.clone() {
                            opennow_streamer_protocol::log::log_line(
                                "WARN",
                                "rtsps",
                                "video-peer-fallback source=cloudmatch-bundle",
                            );
                            return Ok(VideoSetup {
                                response: *response,
                                peer,
                                bundle_fallback: true,
                            });
                        }
                    }
                    let mut error = failure.error;
                    if error.code != "missing-video-peer" {
                        if error.code == "nvst-rtsp-failed" && peerless_200_seen {
                            error.code = "missing-video-peer";
                        } else {
                            return Err(error);
                        }
                    }
                    if round >= max_peer_retries {
                        return Err(error);
                    }
                    round += 1;
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(error);
                    }
                    let sleep_for = peer_retry_delay.min(remaining);
                    opennow_streamer_protocol::log::log_line(
                        "INFO",
                        "rtsps",
                        &format!(
                            "video-setup-retry round={round}/{max_peer_retries} sleep_ms={}",
                            sleep_for.as_millis(),
                        ),
                    );
                    std::thread::sleep(sleep_for);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn setup_video_sweep(
        &mut self,
        candidates: &[String],
        headers: &mut [(&str, String)],
        transport_index: usize,
        client_port: u16,
        deadline: &Instant,
    ) -> Result<VideoSetup, SweepFailure> {
        let mut last_status = 0;
        for transport in [
            String::new(),
            format!(
                "unicast;X-GS-ClientPort={client_port}-{}",
                client_port.saturating_add(1)
            ),
        ] {
            let transport_form = if transport.is_empty() {
                "empty"
            } else {
                "client-udp"
            };
            headers[transport_index].1 = transport;
            for (index, candidate) in candidates.iter().enumerate() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(SweepFailure {
                        error: NvstRtspError::new(
                            "nvst-rtsp-timeout",
                            "RTSPS video SETUP timed out",
                        ),
                        peerless_200: None,
                    });
                }
                let response = self
                    .request_with_timeout("SETUP", candidate, headers, "", remaining)
                    .map_err(|error| SweepFailure {
                        error,
                        peerless_200: None,
                    })?;
                let transport = header_value(&response, "transport");
                let peer = transport
                    .and_then(parse_video_peer)
                    .filter(|(ip, _)| ip.parse::<IpAddr>().is_ok());
                opennow_streamer_protocol::log::log_line(
                    "INFO",
                    "rtsps",
                    &format!(
                        "video-setup candidate={}/{} transport_form={transport_form} status={} transport_present={} video_peer_valid={} ping_version_present={} ping_payload_present={}",
                        index + 1,
                        candidates.len(),
                        response.status,
                        transport.is_some(),
                        peer.is_some(),
                        header_value(&response, "x-nv-ping").is_some(),
                        header_value(&response, "x-nv-ping-payload").is_some(),
                    ),
                );
                last_status = response.status;
                match response.status {
                    200 => {
                        if let Some(peer) = peer {
                            return Ok(VideoSetup {
                                response,
                                peer,
                                bundle_fallback: false,
                            });
                        }
                        // 200 without a peer: stop sweeping immediately. Live
                        // alliance rigs accept the first SETUP but poison the
                        // session once further forms are tried (later rounds
                        // degrade to pure 400s and ANNOUNCE is then rejected),
                        // while a single SETUP followed by ANNOUNCE succeeds.
                        // Every observed working session peers on its first
                        // 200, so stopping here changes nothing for them.
                        return Err(SweepFailure {
                            error: NvstRtspError::new(
                                "missing-video-peer",
                                format!(
                                    "SETUP stopped after a peerless 200 without a usable NVST video peer (last status {last_status})",
                                ),
                            ),
                            peerless_200: Some(Box::new(response)),
                        });
                    }
                    400 | 404 | 459 | 460 | 461 => {}
                    _ => {
                        return Err(SweepFailure {
                            error: NvstRtspError::new(
                                "nvst-rtsp-failed",
                                format!("SETUP failed with status {}", response.status),
                            ),
                            peerless_200: None,
                        });
                    }
                }
            }
        }
        Err(SweepFailure {
            error: NvstRtspError::new(
                "nvst-rtsp-failed",
                format!(
                    "SETUP did not return a usable NVST video peer after {} URI forms and 2 Transport forms (last status {last_status})",
                    candidates.len(),
                ),
            ),
            peerless_200: None,
        })
    }

    fn connect(endpoint: &str, session_id: &str) -> Result<(Self, String), NvstRtspError> {
        let translated = endpoint
            .replacen("rtsps://", "https://", 1)
            .replacen("rtsp://", "http://", 1);
        let parsed = translated
            .parse::<Uri>()
            .map_err(|_| NvstRtspError::new("invalid-rtsps-endpoint", "Invalid RTSPS endpoint"))?;
        let host = parsed
            .host()
            .ok_or_else(|| {
                NvstRtspError::new("invalid-rtsps-endpoint", "RTSPS endpoint has no host")
            })?
            .trim_matches(['[', ']']);
        if !trusted_nvst_host(host) {
            return Err(NvstRtspError::new(
                "untrusted-rtsps-endpoint",
                "Refusing an untrusted RTSPS endpoint",
            ));
        }
        let port = parsed.port_u16().unwrap_or(322);
        let authority_host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let wss = format!("wss://{authority_host}:{port}/rtsp");
        let mut request = wss
            .into_client_request()
            .map_err(|error| NvstRtspError::new("nvst-connect-failed", error.to_string()))?;
        request.headers_mut().insert(
            "x-nv-sessionid",
            HeaderValue::from_str(session_id).map_err(|_| {
                NvstRtspError::new("invalid-session", "Invalid NVST session identity")
            })?,
        );
        request
            .headers_mut()
            .insert("content-length", HeaderValue::from_static("0"));
        let addresses = (host.trim_matches(['[', ']']), port)
            .to_socket_addrs()
            .map_err(|_| {
                NvstRtspError::new(
                    "nvst-connect-failed",
                    "Could not resolve the signalling host",
                )
            })?;
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        let mut stream = None;
        for address in addresses {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            if let Ok(connected) = TcpStream::connect_timeout(&address, remaining) {
                stream = Some(connected);
                break;
            }
        }
        let stream = stream.ok_or_else(|| {
            NvstRtspError::new(
                "nvst-connect-failed",
                "Could not connect to the signalling endpoint within 6 seconds",
            )
        })?;
        stream
            .set_read_timeout(Some(REQUEST_TIMEOUT))
            .map_err(|_| {
                NvstRtspError::new(
                    "nvst-connect-failed",
                    "Could not set signalling read timeout",
                )
            })?;
        stream
            .set_write_timeout(Some(REQUEST_TIMEOUT))
            .map_err(|_| {
                NvstRtspError::new(
                    "nvst-connect-failed",
                    "Could not set signalling write timeout",
                )
            })?;
        let (mut socket, _) = client_tls(request, stream).map_err(|error| {
            let tungstenite::HandshakeError::Failure(error) = error else {
                return NvstRtspError::new(
                    "nvst-connect-failed",
                    "Signalling handshake interrupted",
                );
            };
            let failure = rtsp_connect_error(&error);
            opennow_streamer_protocol::log::log_line("WARN", "rtsp", &failure.message);
            failure
        })?;
        set_read_timeout(&mut socket, REQUEST_TIMEOUT);
        Ok((
            Self {
                socket,
                cseq: 0,
                buffer: String::new(),
            },
            format!("rtsps://{authority_host}:{port}"),
        ))
    }

    fn request(
        &mut self,
        method: &str,
        uri: &str,
        headers: &[(&str, String)],
        body: &str,
    ) -> Result<RtspResponse, NvstRtspError> {
        self.request_with_timeout(method, uri, headers, body, REQUEST_TIMEOUT)
    }

    fn request_with_timeout(
        &mut self,
        method: &str,
        uri: &str,
        headers: &[(&str, String)],
        body: &str,
        timeout: Duration,
    ) -> Result<RtspResponse, NvstRtspError> {
        let mut stage = opennow_streamer_protocol::log::Stage::begin("rtsps.request");
        self.cseq += 1;
        opennow_streamer_protocol::log::log_line(
            "INFO",
            "rtsps",
            &format!(
                "request method={method} cseq={} timeout_ms={} body_bytes={}",
                self.cseq,
                timeout.as_millis(),
                body.len()
            ),
        );
        let mut request = format!(
            "{method} {uri} RTSP/1.0\r\nCSeq: {}\r\nRequest-Id: {}\r\n",
            self.cseq, self.cseq
        );
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        if !body.is_empty() {
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        request.push_str(body);
        let deadline = Instant::now() + timeout;
        set_io_timeout(&mut self.socket, timeout);
        self.socket
            .send(Message::Text(request.into()))
            .map_err(|error| NvstRtspError::new("nvst-rtsp-failed", error.to_string()))?;
        loop {
            if let Some(response) = take_rtsp_response(&mut self.buffer, self.cseq)? {
                opennow_streamer_protocol::log::log_line(
                    "INFO",
                    "rtsps",
                    &format!(
                        "response method={method} cseq={} status={}",
                        self.cseq, response.status
                    ),
                );
                stage.complete();
                return Ok(response);
            }
            if Instant::now() >= deadline {
                return Err(NvstRtspError::new(
                    "nvst-rtsp-timeout",
                    format!("RTSPS {method} timed out"),
                ));
            }
            set_io_timeout(
                &mut self.socket,
                deadline
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(1)),
            );
            match self.socket.read() {
                Ok(Message::Text(text)) => self.buffer.push_str(text.as_str()),
                Ok(Message::Binary(bytes)) => {
                    self.buffer.push_str(&String::from_utf8_lossy(&bytes))
                }
                Ok(Message::Ping(bytes)) => {
                    let _ = self.socket.send(Message::Pong(bytes));
                }
                Ok(Message::Close(_)) => {
                    return Err(NvstRtspError::new(
                        "nvst-rtsp-failed",
                        "RTSPS control channel closed",
                    ));
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(error))
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(error) => {
                    return Err(NvstRtspError::new("nvst-rtsp-failed", error.to_string()));
                }
            }
        }
    }
}

fn rtsp_connect_error(error: &tungstenite::Error) -> NvstRtspError {
    if let tungstenite::Error::Http(response) = error {
        let status = response.status().as_u16();
        return NvstRtspError::new(
            if status == 403 {
                "nvst-forbidden"
            } else if status == 503 {
                "nvst-service-unavailable"
            } else {
                "nvst-connect-failed"
            },
            if status == 503 {
                "The GeForce NOW RTSPS service is temporarily unavailable (HTTP 503). The media connection was not established; this is not a video decoder error.".to_owned()
            } else {
                format!("Could not open RTSPS control channel: HTTP {status}")
            },
        );
    }
    NvstRtspError::new(
        "nvst-connect-failed",
        format!("Could not open RTSPS control channel: {error}"),
    )
}

/// Round trip of the control connection, shared with the stats loop.
#[derive(Clone, Default)]
pub(crate) struct NvstControlPing {
    sample: Arc<Mutex<Option<(Instant, Duration)>>>,
}

impl NvstControlPing {
    pub(crate) fn ping_ms(&self, now: Instant) -> Option<f64> {
        let (received_at, elapsed) = (*self.sample.lock().ok()?)?;
        (now.saturating_duration_since(received_at) < CONTROL_PING_EXPIRY)
            .then_some(elapsed.as_secs_f64() * 1000.0)
    }

    fn record(&self, elapsed: Option<Duration>) {
        if let Ok(mut sample) = self.sample.lock() {
            *sample = elapsed.map(|elapsed| (Instant::now(), elapsed));
        }
    }
}

pub struct PreparedNvstRtspSession {
    client: Option<RtspClient>,
    target: String,
    common_headers: Vec<(&'static str, String)>,
    rtsp_session: String,
    disable_play: bool,
    announce_body: String,
    announced: bool,
    owns_session: bool,
    control_ping: Option<NvstControlPing>,
    pub(crate) route_summary: String,
    pub handoff: Value,
}

impl PreparedNvstRtspSession {
    pub(crate) fn control_ping(&self) -> Option<NvstControlPing> {
        self.control_ping.clone()
    }

    pub fn announce(&mut self) -> Result<(), NvstRtspError> {
        if self.announced {
            return Ok(());
        }
        let client = self
            .client
            .as_mut()
            .ok_or_else(|| NvstRtspError::new("nvst-rtsp-failed", "RTSPS client is unavailable"))?;
        let mut announce_headers = self.common_headers.clone();
        announce_headers.push(("Session", self.rtsp_session.clone()));
        announce_headers.push(("Content-Type", "application/sdp".to_owned()));
        let announce = client.request(
            "ANNOUNCE",
            &self.target,
            &announce_headers,
            &self.announce_body,
        )?;
        ensure_rtsp_ok("ANNOUNCE", &announce)?;
        self.announced = true;
        Ok(())
    }

    pub fn finish(mut self) -> Result<ActiveNvstRtspSession, NvstRtspError> {
        self.announce()?;

        if !self.disable_play {
            let mut play_headers = self.common_headers.clone();
            play_headers.push(("Session", self.rtsp_session.clone()));
            let play = self
                .client
                .as_mut()
                .ok_or_else(|| {
                    NvstRtspError::new("nvst-rtsp-failed", "RTSPS client is unavailable")
                })?
                .request("PLAY", &self.target, &play_headers, "")?;
            if play.status != 200 && play.status != 455 {
                return Err(NvstRtspError::new(
                    "nvst-rtsp-failed",
                    format!("PLAY failed: {} {}", play.status, play.status_text),
                ));
            }
        }

        let client = self
            .client
            .take()
            .ok_or_else(|| NvstRtspError::new("nvst-rtsp-failed", "RTSPS client is unavailable"))?;
        self.owns_session = false;
        ActiveNvstRtspSession::spawn(
            client,
            self.target.clone(),
            self.common_headers.clone(),
            self.rtsp_session.clone(),
            self.control_ping.clone(),
        )
    }
}

impl Drop for PreparedNvstRtspSession {
    fn drop(&mut self) {
        if !self.owns_session {
            return;
        }
        let Some(client) = self.client.as_mut() else {
            return;
        };
        let _ = client.socket.close(None);
    }
}

enum Control {
    Shutdown,
}

pub struct ActiveNvstRtspSession {
    control: Sender<Control>,
    worker: Option<JoinHandle<()>>,
}

impl ActiveNvstRtspSession {
    fn spawn(
        mut client: RtspClient,
        _target: String,
        _common_headers: Vec<(&'static str, String)>,
        _rtsp_session: String,
        control_ping: Option<NvstControlPing>,
    ) -> Result<Self, NvstRtspError> {
        set_read_timeout(&mut client.socket, Duration::from_millis(100));
        let (control, receiver) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("opennow-nvst-rtsps".to_owned())
            .spawn(move || {
                let mut last_ping = Instant::now();
                let mut outstanding = false;
                let mut ping_sequence = 0_u64;
                let mut answers_pings = false;
                loop {
                    if receiver.try_recv().is_ok() {
                        let _ = client.socket.close(None);
                        break;
                    }
                    if last_ping.elapsed() >= KEEPALIVE_INTERVAL {
                        let payload = if let Some(control_ping) = &control_ping {
                            if outstanding {
                                // Alliance seats leave pings unanswered, but their TCP stack still
                                // acknowledges each one.
                                control_ping.record(
                                    tcp_stream(&client.socket)
                                        .filter(|_| !answers_pings)
                                        .and_then(tcp_round_trip),
                                );
                            }
                            ping_sequence = ping_sequence.wrapping_add(1);
                            ping_sequence.to_be_bytes().to_vec()
                        } else {
                            Vec::new()
                        };
                        if client.socket.send(Message::Ping(payload.into())).is_err() {
                            break;
                        }
                        last_ping = Instant::now();
                        outstanding = control_ping.is_some();
                    }
                    match client.socket.read() {
                        Ok(Message::Ping(bytes)) => {
                            let _ = client.socket.send(Message::Pong(bytes));
                        }
                        Ok(Message::Pong(bytes))
                            if outstanding && bytes.as_ref() == ping_sequence.to_be_bytes() =>
                        {
                            outstanding = false;
                            answers_pings = true;
                            if let Some(ping) = &control_ping {
                                ping.record(Some(last_ping.elapsed()));
                            }
                        }
                        Ok(Message::Close(_)) => break,
                        Ok(_) => {}
                        Err(tungstenite::Error::Io(error))
                            if matches!(
                                error.kind(),
                                ErrorKind::WouldBlock | ErrorKind::TimedOut
                            ) => {}
                        Err(_) => break,
                    }
                }
            })
            .map_err(|error| NvstRtspError::new("nvst-control-failed", error.to_string()))?;
        Ok(Self {
            control,
            worker: Some(worker),
        })
    }

    pub fn shutdown(&mut self) {
        let _ = self.control.send(Control::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for ActiveNvstRtspSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn prepare_owned_nvst(
    context: &SessionContext,
    bundle: &mut ReservedNvstBundle,
    cancelled: impl Fn() -> bool,
) -> Result<PreparedNvstRtspSession, NvstRtspError> {
    ensure_tls_crypto_provider()?;
    let endpoints: Vec<_> = context
        .session
        .extra
        .get("rtspsEndpoints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|value| value.starts_with("rtsps://") || value.starts_with("rtsp://"))
        .take(20)
        .collect();
    try_signalling_endpoints(&endpoints, |endpoint| {
        if cancelled() {
            return Err(NvstRtspError::new(
                "nvst-cancelled",
                "NVST negotiation cancelled",
            ));
        }
        prepare_nvst_endpoint(context, bundle, endpoint)
    })
}

fn try_signalling_endpoints<T>(
    endpoints: &[&str],
    mut prepare: impl FnMut(&str) -> Result<T, NvstRtspError>,
) -> Result<T, NvstRtspError> {
    let mut last_error = NvstRtspError::new(
        "missing-rtsps-endpoint",
        "CloudMatch did not provide an RTSPS endpoint for NVST",
    );
    for (index, endpoint) in endpoints.iter().enumerate() {
        match prepare(endpoint) {
            Ok(session) => return Ok(session),
            Err(error) => {
                // Never log endpoint paths, session identities, or server response bodies.
                opennow_streamer_protocol::log::log_line(
                    "WARN",
                    "rtsps",
                    &format!(
                        "handshake endpoint={} failed code={}",
                        index + 1,
                        error.code
                    ),
                );
                if matches!(error.code, "nvst-forbidden" | "nvst-cancelled") {
                    return Err(error);
                }
                last_error = error;
            }
        }
    }
    Err(last_error)
}

fn prepare_nvst_endpoint(
    context: &SessionContext,
    bundle: &mut ReservedNvstBundle,
    endpoint: &str,
) -> Result<PreparedNvstRtspSession, NvstRtspError> {
    let session_id = context.session.session_id.trim();
    if session_id.is_empty() {
        return Err(NvstRtspError::new(
            "invalid-session",
            "NVST negotiation requires a session ID",
        ));
    }

    let client_port = bundle
        .local_addr()
        .map_err(|error| NvstRtspError::new("nvst-bind-failed", error.to_string()))?
        .port();
    let mjolnir_port = bundle
        .mjolnir_local_addr()
        .map_err(|error| NvstRtspError::new("nvst-bind-failed", error.to_string()))?
        .port();
    let identity = bundle.identity();

    let mut connect_stage = opennow_streamer_protocol::log::Stage::begin("rtsps.connect");
    let (mut client, target) = RtspClient::connect(endpoint, session_id)?;
    connect_stage.complete();
    drop(connect_stage);
    let host = target
        .strip_prefix("rtsps://")
        .or_else(|| target.strip_prefix("rtsp://"))
        .unwrap_or(&target)
        .to_owned();
    let common_headers = vec![
        ("X-GS-Version", "14.2".to_owned()),
        ("Host", host),
        ("x-nv-sessionid", session_id.to_owned()),
    ];

    let options = client.request("OPTIONS", &target, &common_headers, "")?;
    ensure_rtsp_ok("OPTIONS", &options)?;
    let mut describe_headers = common_headers.clone();
    describe_headers.push(("Accept", "application/sdp".to_owned()));
    describe_headers.push(("x-nv-abtesting", "2".to_owned()));
    let describe = client.request("DESCRIBE", &target, &describe_headers, "")?;
    ensure_rtsp_ok("DESCRIBE", &describe)?;

    let rtsp_session = header_value(&describe, "session")
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            NvstRtspError::new("nvst-rtsp-failed", "DESCRIBE did not include a session")
        })?
        .to_owned();
    let video_control = media_control(&describe.body, "video").ok_or_else(|| {
        NvstRtspError::new(
            "missing-video-control",
            "DESCRIBE did not include a video control stream",
        )
    })?;
    let described_ping_version = sdp_attribute(&describe.body, "general.pingVersion")
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(6);
    let remote_ufrag = sdp_attribute(&describe.body, "general.iceUserNameFragmentV2")
        .or_else(|| sdp_attribute(&describe.body, "general.iceUsernameFragment"));
    let remote_password = sdp_attribute(&describe.body, "general.icePasswordV2")
        .or_else(|| sdp_attribute(&describe.body, "general.iceUsernamePwd"));
    let remote_fingerprint = sdp_attribute(&describe.body, "general.dtlsFingerprintV2")
        .or_else(|| sdp_attribute(&describe.body, "general.dtlsFingerprint"));
    let disable_play = play_disabled(&describe.body);
    let native_bundle = sdp_attribute(&describe.body, "general.nativeRtcOnBundlePort");
    if native_bundle.as_deref() != Some("1") {
        return Err(NvstRtspError::new(
            "nvst-legacy-transport-unsupported",
            "This seat requires the retired multi-socket NVST transport",
        ));
    }
    let rtcp_on_sctp = sdp_attribute(&describe.body, "general.rtcpOnSctp").as_deref() == Some("1");

    let mut setup_headers = common_headers.clone();
    setup_headers.push(("Session", rtsp_session.clone()));
    setup_headers.push(("x-nv-ping", described_ping_version.to_string()));
    let endpoint = bundle_endpoint(context);
    let described_unified_socket = sdp_attribute(&describe.body, "general.enableUnifiedSocket")
        .and_then(|value| value.parse::<u32>().ok())
        .is_some_and(|value| value != 0);
    let offer_summary = || {
        let offered = |name| {
            sdp_attribute(&describe.body, name)
                .and_then(|value| value.parse::<u32>().ok())
                .map_or_else(|| "absent".to_owned(), |value| value.to_string())
        };
        format!(
            "offeredUnifiedSocket={described_unified_socket} bundle_port_usage={} nack_offer={}/v{}",
            offered("general.clientBundlePortUsage"),
            offered("video[0].enableRtpNack"),
            offered("video[0].rtpNackVersion"),
        )
    };
    let bundle_video_peer = endpoint.and_then(|endpoint| {
        let port = u16::try_from(endpoint.port)
            .ok()
            .filter(|port| *port != 0)?;
        endpoint.ip.parse::<IpAddr>().ok()?;
        Some((endpoint.ip.to_owned(), port))
    });
    let VideoSetup {
        response: setup,
        peer: (video_peer_ip, video_peer_port),
        bundle_fallback,
    } = client.setup_video(
        &video_control,
        &target,
        &setup_headers,
        if described_unified_socket {
            client_port
        } else {
            mjolnir_port
        },
        bundle_video_peer,
    )?;
    let separate = separate_endpoints(context, &describe.body)
        .filter(|_| bundle_fallback && !described_unified_socket);
    let (bundle_peer_ip, bundle_peer_port) = separate
        .as_ref()
        .map(|endpoints| (endpoints.bundle.0, u32::from(endpoints.bundle.1)))
        .or_else(|| endpoint.map(|endpoint| (endpoint.ip, endpoint.port)))
        .unwrap_or((&video_peer_ip, u32::from(video_peer_port)));
    let bundle_peer_port = u16::try_from(bundle_peer_port)
        .ok()
        .filter(|port| *port != 0)
        .ok_or_else(|| {
            NvstRtspError::new("invalid-media-peer", "NVST media peer port is invalid")
        })?;
    let bundle_peer = bundle_peer_ip
        .parse::<IpAddr>()
        .map(|ip| std::net::SocketAddr::new(ip, bundle_peer_port))
        .map_err(|_| {
            NvstRtspError::new("invalid-media-peer", "NVST media peer is not an IP address")
        })?;
    let bundle_ice = separate.is_none();
    let unified_socket = described_unified_socket || (bundle_fallback && bundle_ice);
    let (video_peer_ip, video_peer_port) = if let Some(endpoints) = &separate {
        (endpoints.video.0.to_owned(), endpoints.video.1)
    } else if unified_socket {
        (bundle_peer.ip().to_string(), bundle_peer.port())
    } else {
        (video_peer_ip, video_peer_port)
    };
    let video_local_port = if unified_socket {
        client_port
    } else {
        mjolnir_port
    };
    let local_address = bundle
        .advertised_local_address_for(bundle_peer)
        .map_err(|error| {
            NvstRtspError::new(
                "nvst-bind-failed",
                format!("Could not select the local route to the NVST media peer: {error}"),
            )
        })?;
    let bundle_source = if separate.is_some() {
        "cloudmatch-separate"
    } else {
        endpoint.map_or("setup", |endpoint| endpoint.source)
    };
    // Ports only: diagnostics are shared, so they must not name the seat or this device.
    let route_summary = if separate.is_some() {
        let offer_summary = offer_summary();
        format!(
            "NVST media route source={bundle_source} bundlePort={client_port} videoPort={video_local_port} bundlePeerPort={} videoPeerPort={video_peer_port} unifiedSocket={unified_socket} bundleIce={bundle_ice} {offer_summary}",
            bundle_peer.port()
        )
    } else {
        format!(
            "NVST media route local={local_address} bundlePort={client_port} videoPort={video_local_port} bundlePeer={bundle_peer} videoPeer={video_peer_ip}:{video_peer_port} unifiedSocket={unified_socket}"
        )
    };
    opennow_streamer_protocol::log::log_line("INFO", "transport", &route_summary);
    let setup_ping_payload = header_value(&setup, "x-nv-ping-payload").map(ToOwned::to_owned);
    let ping_version = header_value(&setup, "x-nv-ping")
        .and_then(|value| value.parse::<u8>().ok())
        .unwrap_or(described_ping_version);
    if ping_version == 6 && setup_ping_payload.is_none() {
        return Err(NvstRtspError::new(
            "missing-ice-credentials",
            "SETUP selected ping version 6 without an X-Nv-Ping-Payload",
        ));
    }
    let remote_ufrag = if alliance::enabled(context) {
        alliance::remote_ufrag(&describe.body, setup_ping_payload.as_deref(), ping_version)
    } else {
        resolve_remote_ufrag(
            setup_ping_payload.as_deref(),
            remote_ufrag.as_deref(),
            ping_version,
            sdp_attribute(&describe.body, "general.serverBundlePort")
                .and_then(|value| value.parse::<u16>().ok())
                .filter(|port| *port != 0),
        )
    }
    .ok_or_else(|| {
        NvstRtspError::new(
            "missing-ice-credentials",
            "NVST negotiation did not provide a remote ICE username fragment",
        )
    })?;
    let ping_payload = setup_ping_payload.unwrap_or_else(|| "PING".to_owned());
    let remote_password = remote_password.ok_or_else(|| {
        NvstRtspError::new(
            "missing-ice-credentials",
            "DESCRIBE did not return NVST ICE credentials",
        )
    })?;
    // Some partner seats retain the runtime key offered in DESCRIBE, as in dev.
    // NVIDIA keeps Android's fresh client-generated key negotiation.
    let (key, key_id) = match alliance::enabled(context)
        .then(|| alliance::runtime_key(&describe.body))
        .flatten()
    {
        Some(key) => key,
        None => random_runtime_key()?,
    };
    let salt = format!("{key_id:024X}");
    let codec = negotiated_codec(context);
    let srtp_profile =
        advertised_srtp_profile(&setup, &describe.body).unwrap_or("AEAD_AES_256_GCM_8");

    let mut handoff = json!({
        "clientUdpPort":client_port,
        "packetSize":1280,
        "mjolnirUdpPort":(!unified_socket).then_some(mjolnir_port),
        "unifiedSocket":unified_socket,
        "bundleIce":bundle_ice,
        "videoPeerIp":video_peer_ip,
        "videoPeerPort":video_peer_port,
        "srtpAesKeyHex":key,
        "srtpKeyId":key_id,
        "srtpSaltHex":salt,
        "srtpProfile":srtp_profile,
        "pingPayload":ping_payload,
        "pingVersion":ping_version,
        "localIceUsernameFragment":identity.ice_username_fragment,
        "localIcePassword":identity.ice_password,
        "remoteIceUsernameFragment":remote_ufrag,
        "remoteIcePassword":remote_password,
        "localDtlsFingerprint":identity.dtls_fingerprint,
        "remoteDtlsFingerprint":remote_fingerprint,
        "rtcpOnSctp":rtcp_on_sctp,
        "codec":codec,
        "audioTrack":{"payloadType":111,"codec":"opus","clockRateHz":48000,"channels":2,"mid":"0"},
        "timeoutMs":VIDEO_TIMEOUT_MS
    });
    handoff["bundlePeerIp"] = json!(bundle_peer.ip().to_string());
    handoff["bundlePeerPort"] = json!(bundle_peer.port());
    opennow_streamer_protocol::log::log_line(
        "INFO",
        "nvst-handoff",
        &format!(
            "video_local_port={video_local_port} bundle_local_port={client_port} video_peer_port={video_peer_port} bundle_peer_port={} unified_socket={unified_socket} bundle_source={bundle_source} rtcp_on_sctp={rtcp_on_sctp}",
            bundle_peer.port()
        ),
    );

    let announce_body = build_announce(
        context,
        AnnounceParams {
            key: handoff["srtpAesKeyHex"].as_str().unwrap_or_default(),
            key_id,
            port: client_port,
            address: &local_address,
            ufrag: handoff["localIceUsernameFragment"]
                .as_str()
                .unwrap_or_default(),
            password: handoff["localIcePassword"].as_str().unwrap_or_default(),
            fingerprint: handoff["localDtlsFingerprint"].as_str().unwrap_or_default(),
            video_port: video_peer_port,
            rtcp_on_sctp,
            unified_socket,
        },
    );
    Ok(PreparedNvstRtspSession {
        client: Some(client),
        target,
        common_headers,
        rtsp_session,
        disable_play,
        announce_body,
        announced: false,
        owns_session: true,
        control_ping: separate.is_some().then(NvstControlPing::default),
        route_summary,
        handoff,
    })
}

fn ensure_tls_crypto_provider() -> Result<(), NvstRtspError> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        return Err(NvstRtspError::new(
            "tls-provider-unavailable",
            "Could not initialize the TLS crypto provider",
        ));
    }
    Ok(())
}

struct AnnounceParams<'a> {
    key: &'a str,
    key_id: u32,
    port: u16,
    address: &'a str,
    ufrag: &'a str,
    password: &'a str,
    fingerprint: &'a str,
    video_port: u16,
    rtcp_on_sctp: bool,
    unified_socket: bool,
}

fn build_announce(context: &SessionContext, params: AnnounceParams<'_>) -> String {
    let (width, height) = resolution(context);
    let fps = negotiated_fps(context);
    let bitrate = context
        .settings
        .get("maxBitrateMbps")
        .and_then(Value::as_u64)
        .unwrap_or(75)
        .clamp(1, MAX_STREAM_BITRATE_MBPS)
        * 1000;
    // Android owns the adaptation policy. Clamp its transport values to the negotiated
    // ceiling here, and retain compatibility with contexts from older callers.
    let adaptation = &context.settings["networkAdaptation"];
    let dynamic_mode = u8::from(adaptation["dynamicStreamingMode"].as_u64() == Some(1));
    let minimum_bitrate = adaptation["minimumBitrateKbps"]
        .as_u64()
        .unwrap_or(1000)
        .clamp(1, bitrate);
    let initial_bitrate = adaptation["initialBitrateKbps"]
        .as_u64()
        .unwrap_or(bitrate)
        .clamp(minimum_bitrate, bitrate);
    let codec = negotiated_codec(context);
    let format = if codec.eq_ignore_ascii_case("AV1") {
        2
    } else if codec.eq_ignore_ascii_case("H265") || codec.eq_ignore_ascii_case("HEVC") {
        1
    } else {
        0
    };
    let hdr =
        format == 1 && context.settings.get("hdrEnabled").and_then(Value::as_bool) == Some(true);
    let (bit_depth, chroma_format) = if hdr {
        (10, 0)
    } else {
        negotiated_color_format(context, &codec)
    };
    let lines = vec![
        "v=0".to_owned(),
        "o=unknown 0 14 IN IPv4 127.0.0.1".to_owned(),
        "s=NVIDIA Streaming Client".to_owned(),
        format!("a=x-nv-video[0].clientViewportWd:{width}"),
        format!("a=x-nv-video[0].clientViewportHt:{height}"),
        "a=x-nv-video[0].updateSplitEncodeStateDynamically:1".to_owned(),
        "a=x-nv-video[0].packetSize:1280".to_owned(),
        "a=x-nv-video[0].enableRtpNack:1".to_owned(),
        "a=x-nv-video[0].rtpNackQueueLength:2048".to_owned(),
        "a=x-nv-video[0].rtpNackQueueMaxPackets:1024".to_owned(),
        "a=x-nv-video[0].rtpNackMaxPacketCount:64".to_owned(),
        "a=x-nv-video[0].framePacing.mode:2".to_owned(),
        "a=x-nv-video[0].framePacing.feedbackMode:0".to_owned(),
        // Match the native Geronimo/NVST profile. CloudMatch wire values are
        // 0/1, while ANNOUNCE carries the real 8/10-bit depth and 0/1 chroma.
        "a=x-nv-video[0].maxNumReferenceFrames:0".to_owned(),
        format!("a=x-nv-video[0].dynamicRangeMode:{}", u8::from(hdr)),
        format!("a=x-nv-video[0].dx9EnableHdr:{}", u8::from(hdr)),
        format!("a=x-nv-video[0].bitDepth:{bit_depth}"),
        format!("a=x-nv-video[0].chromaFormat:{chroma_format}"),
        "a=x-nv-video[0].prefilterParams.prefilterMode:0".to_owned(),
        "a=x-nv-video[0].prefilterParams.prefilterModel:4".to_owned(),
        "a=x-nv-video[0].prefilterParams.denoiseLevel:0".to_owned(),
        "a=x-nv-video[0].prefilterParams.sharpnessLevel:0".to_owned(),
        format!("a=x-nv-video[0].encoderCscMode:{}", if hdr { 5 } else { 2 }),
        "a=x-nv-video[0].encoderHdrCscMode:4".to_owned(),
        "a=x-nv-video[0].mapRtpTimestampsToFrames:0".to_owned(),
        format!("a=x-nv-video[0].maxFPS:{fps}"),
        format!("a=x-nv-video[0].initialBitrateKbps:{initial_bitrate}"),
        format!("a=x-nv-video[0].initialPeakBitrateKbps:{initial_bitrate}"),
        format!("a=x-nv-vqos[0].bitStreamFormat:{format}"),
        "a=x-nv-vqos[0].fec.enable:1".to_owned(),
        "a=x-nv-vqos[0].fec.rateDropWindow:10".to_owned(),
        "a=x-nv-vqos[0].fec.minRequiredFecPackets:2".to_owned(),
        "a=x-nv-vqos[0].fec.repairPercent:20".to_owned(),
        "a=x-nv-vqos[0].fec.repairMinPercent:5".to_owned(),
        "a=x-nv-vqos[0].fec.repairMaxPercent:40".to_owned(),
        "a=x-nv-vqos[0].bllFec.enable:0".to_owned(),
        // Native NVST owns adaptation through the dynamic streaming policy/DFC.
        // Enabling the separate WebRTC-style DRC controller can reduce resolution
        // independently of the selected bitrate floor (dev 5b89338a3).
        "a=x-nv-vqos[0].drc.enable:0".to_owned(),
        format!("a=x-nv-vqos[0].dfc.adjustResAndFps:{dynamic_mode}"),
        format!("a=x-nv-vqos[0].bw.maximumBitrateKbps:{bitrate}"),
        format!("a=x-nv-vqos[0].bw.minimumBitrateKbps:{minimum_bitrate}"),
        "a=x-nv-vqos[0].drc.bitrateIirFilterFactor:128".to_owned(),
        "a=x-nv-vqos[0].resControl.bitrateIirFilterFactor:128".to_owned(),
        format!("a=x-nv-vqos[0].dynamicStreamingMode:{dynamic_mode}"),
        "a=x-nv-packetPacing.version:3".to_owned(),
        "a=x-nv-packetPacing.mode:1".to_owned(),
        "a=x-nv-packetPacing.numGroups:5".to_owned(),
        "a=x-nv-packetPacing.maxDelayUs:1000".to_owned(),
        "a=x-nv-packetPacing.minNumPacketsFrame:10".to_owned(),
        "a=x-nv-packetPacing.minNumPacketsPerGroup:0".to_owned(),
        "a=x-nv-packetPacing.enableAccurateSleep:1".to_owned(),
        "a=x-nv-packetPacing.enableSmoothTransition:1".to_owned(),
        "a=x-nv-packetPacing.allowFpsBasedToggle:1".to_owned(),
        "a=x-nv-ri.partialReliableThresholdMs:300".to_owned(),
        "a=x-nv-ri.timestampsEnabled:1".to_owned(),
        "a=x-nv-ri.useMultipleGamepads:1".to_owned(),
        "a=x-nv-ri.usePartiallyReliableUdpChannel:0".to_owned(),
        "a=x-nv-ri.enablePartiallyReliableTransferGamepad:255".to_owned(),
        "a=x-nv-ri.enablePartiallyReliableTransferHid:-1".to_owned(),
        "a=x-nv-aqos.enableRedundancy:1".to_owned(),
        "a=x-nv-aqos.redundancyLevel:2".to_owned(),
        "a=x-nv-bwe.useOwdCongestionControl:1".to_owned(),
        "a=x-nv-general.rtspWebSocketPerConnection:1".to_owned(),
        "a=x-nv-general.enetControlChannel.mtuSize:1191".to_owned(),
        "a=x-nv-general.pingIntervalBeforeConnectionMs:20".to_owned(),
        "a=x-nv-general.pingIntervalAfterConnectionMs:100".to_owned(),
        "a=x-nv-runtime.audioSrtp:0".to_owned(),
        "a=x-nv-runtime.micSrtp:0".to_owned(),
        "a=x-nv-runtime.mouseCursorCapture:3".to_owned(),
        "a=x-nv-runtime.mimicRemoteCursor:0".to_owned(),
        "a=x-nv-runtime.videoSrtp:1".to_owned(),
        format!("a=x-nv-runtime.encryptionKey:{}", params.key),
        format!("a=x-nv-runtime.encryptionKeyId:{}", params.key_id),
        "a=x-nv-general.clientPorts.video:0".to_owned(),
        "a=x-nv-general.clientPorts.audio:0".to_owned(),
        "a=x-nv-general.clientPorts.mic:0".to_owned(),
        "a=x-nv-general.clientPorts.control:0".to_owned(),
        "a=x-nv-general.clientPorts.bundle:0".to_owned(),
        "a=x-nv-general.clientPorts.session:0".to_owned(),
        format!("a=x-nv-general.clientPorts.localAddress:{}", params.address),
        "a=x-nv-general.clientPorts.useReserved:1".to_owned(),
        "a=x-nv-general.clientPorts.fallbackDynamic:1".to_owned(),
        format!("a=x-nv-general.clientBundlePort:{}", params.port),
        "a=x-nv-general.nativeRtcOnBundlePort:1".to_owned(),
        format!(
            "a=x-nv-general.enableUnifiedSocket:{}",
            u8::from(params.unified_socket)
        ),
        "a=x-nv-general.rtcVideoOnNativeBundle:0".to_owned(),
        "a=x-nv-general.rtcAudioOnNativeBundle:1".to_owned(),
        "a=x-nv-general.rtcMicOnNativeBundle:1".to_owned(),
        "a=x-nv-general.rtcDataChannelOnNativeBundle:1".to_owned(),
        "a=x-nv-general.enableUnifiedSocket:0".to_owned(),
        format!(
            "a=x-nv-general.rtcpOnSctp:{}",
            u8::from(params.rtcp_on_sctp)
        ),
        format!("a=x-nv-general.iceUserNameFragmentV2:{}", params.ufrag),
        format!("a=x-nv-general.icePasswordV2:{}", params.password),
        format!("a=x-nv-general.dtlsFingerprintV2:{}", params.fingerprint),
        "a=ice-options:trickle".to_owned(),
        format!("a=ice-ufrag:{}", params.ufrag),
        format!("a=ice-pwd:{}", params.password),
        format!("a=fingerprint:sha-256 {}", params.fingerprint),
        "a=setup:actpass".to_owned(),
        format!(
            "a=candidate:1 1 udp 2122260223 {} {} typ host",
            params.address, params.port
        ),
        "t=0 0".to_owned(),
        format!("m=video {}", params.video_port),
        "c=IN IP4 0.0.0.0".to_owned(),
        "i=DeviceString, DeviceName".to_owned(),
        String::new(),
    ];
    let body = lines.join("\r\n");
    if alliance::enabled(context) {
        alliance::announce(body, params.unified_socket)
    } else {
        body
    }
}

fn negotiated_color_format(context: &SessionContext, codec: &str) -> (u8, u8) {
    if codec.eq_ignore_ascii_case("H264") {
        return (8, 0);
    }
    let quality = context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("colorQuality"))
        .and_then(Value::as_str)
        .or_else(|| context.settings.get("colorQuality").and_then(Value::as_str))
        .unwrap_or("8bit_420")
        .to_ascii_lowercase();
    let bit_depth = if quality.starts_with("10bit") { 10 } else { 8 };
    let chroma_format = if codec.eq_ignore_ascii_case("AV1") {
        0
    } else if quality.ends_with("444") {
        1
    } else {
        0
    };
    (bit_depth, chroma_format)
}

fn resolution(context: &SessionContext) -> (u64, u64) {
    let value = context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("resolution"))
        .and_then(Value::as_str)
        .or_else(|| context.settings.get("resolution").and_then(Value::as_str))
        .unwrap_or("1920x1080");
    value
        .split_once(['x', 'X'])
        .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)))
        .unwrap_or((1920, 1080))
}

fn negotiated_fps(context: &SessionContext) -> u64 {
    context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("fps"))
        .and_then(Value::as_u64)
        .or_else(|| context.settings.get("fps").and_then(Value::as_u64))
        .unwrap_or(60)
        .clamp(30, 360)
}

fn negotiated_codec(context: &SessionContext) -> String {
    context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("codec"))
        .and_then(Value::as_str)
        .or_else(|| context.settings.get("codec").and_then(Value::as_str))
        .unwrap_or("H264")
        .to_ascii_uppercase()
}

fn advertised_srtp_profile<'a>(response: &'a RtspResponse, sdp: &'a str) -> Option<&'a str> {
    const PROFILES: [&str; 8] = [
        "AEAD_AES_128_GCM_8",
        "AEAD_AES_256_GCM_8",
        "AEAD_AES_128_GCM",
        "AEAD_AES_256_GCM",
        "AES_CM_128_HMAC_SHA1_32",
        "AES_CM_128_HMAC_SHA1_80",
        "AES_CM_256_HMAC_SHA1_32",
        "AES_CM_256_HMAC_SHA1_80",
    ];
    response
        .headers
        .iter()
        .filter(|(name, _)| {
            name.eq_ignore_ascii_case("transport")
                || name.to_ascii_lowercase().contains("srtp")
                || name.to_ascii_lowercase().contains("crypto")
        })
        .map(|(_, value)| value.as_str())
        .chain(sdp.lines())
        .find_map(|value| {
            let upper = value.to_ascii_uppercase();
            PROFILES.into_iter().find(|profile| {
                upper
                    .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
                    .any(|token| token == *profile)
            })
        })
}

fn ensure_rtsp_ok(step: &str, response: &RtspResponse) -> Result<(), NvstRtspError> {
    if response.status == 200 {
        Ok(())
    } else {
        let failure = NvstRtspError::new(
            if response.status == 403 {
                "nvst-forbidden"
            } else if step == "OPTIONS" && response.status == 400 {
                "nvst-attachment-rejected"
            } else {
                "nvst-rtsp-failed"
            },
            format!(
                "{step} failed: {} {}",
                response.status, response.status_text
            ),
        );
        opennow_streamer_protocol::log::log_line("WARN", "rtsp", &failure.message);
        Err(failure)
    }
}

fn header_value<'a>(response: &'a RtspResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .get(&name.to_ascii_lowercase())
        .map(String::as_str)
}

fn take_rtsp_response(
    buffer: &mut String,
    expected_cseq: u64,
) -> Result<Option<RtspResponse>, NvstRtspError> {
    // Some Bifrost seats put an extra blank CRLF block between WebSocket-carried
    // RTSP responses. It is transport padding, not an empty RTSP response. Drop
    // only leading line separators while waiting for the next status line.
    let status_start = buffer
        .find(|character: char| character != '\r' && character != '\n')
        .unwrap_or(buffer.len());
    if status_start > 0 {
        buffer.drain(..status_start);
    }
    let Some(header_end) = buffer.find("\r\n\r\n").or_else(|| buffer.find("\n\n")) else {
        return Ok(None);
    };
    let separator = if buffer[header_end..].starts_with("\r\n\r\n") {
        4
    } else {
        2
    };
    let header_text = &buffer[..header_end];
    let content_length = header_text
        .lines()
        .find_map(|line| {
            line.split_once(':')
                .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let total = header_end + separator + content_length;
    if buffer.len() < total {
        return Ok(None);
    }
    let raw = buffer[..total].to_owned();
    buffer.drain(..total);
    let (head, body) = raw.split_at(header_end + separator);
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or_default();
    let mut parts = status_line.splitn(3, ' ');
    let _ = parts.next();
    let status = parts
        .next()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| {
            let printable = status_line
                .chars()
                .take(120)
                .map(|character| {
                    if character.is_ascii_graphic() || character == ' ' {
                        character
                    } else {
                        '�'
                    }
                })
                .collect::<String>();
            NvstRtspError::new(
                "nvst-rtsp-failed",
                format!("Invalid RTSPS status line: {printable:?}"),
            )
        })?;
    let status_text = parts.next().unwrap_or_default().trim().to_owned();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let response_cseq = headers
        .get("cseq")
        .and_then(|value| value.parse::<u64>().ok());
    let response_request_id = headers
        .get("request-id")
        .and_then(|value| value.parse::<u64>().ok());
    let sequence_matches = if headers.contains_key("cseq") {
        response_cseq == Some(expected_cseq)
    } else {
        response_request_id == Some(expected_cseq)
    };
    if !sequence_matches {
        return Err(NvstRtspError::new(
            "nvst-rtsp-failed",
            format!(
                "RTSPS response sequence mismatch: expected {expected_cseq}, CSeq={}, Request-Id={}",
                response_cseq
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "missing".to_owned()),
                response_request_id
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "missing".to_owned()),
            ),
        ));
    }
    Ok(Some(RtspResponse {
        status,
        status_text,
        headers,
        body: body.to_owned(),
    }))
}

fn trusted_nvst_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(ip) => {
                !ip.is_private()
                    && !ip.is_loopback()
                    && !ip.is_link_local()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !ip.is_broadcast()
            }
            IpAddr::V6(ip) => {
                !ip.is_loopback()
                    && !ip.is_unicast_link_local()
                    && !ip.is_unique_local()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
            }
        };
    }
    // Endpoints originate in this session's authenticated CloudMatch response.
    // Alliance providers need not use NVIDIA DNS. rustls still validates TLS.
    host.contains('.')
        && !host.ends_with(".localhost")
        && !host.ends_with(".local")
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

fn media_control(sdp: &str, kind: &str) -> Option<String> {
    let mut current = "";
    for line in describe_sections(sdp).0.lines().map(str::trim) {
        if let Some(media) = line.strip_prefix("m=") {
            current = media.split_whitespace().next().unwrap_or("");
        } else if current.eq_ignore_ascii_case(kind)
            && let Some(value) = line.strip_prefix("a=control:")
            && value != "*"
            && !value.is_empty()
        {
            return Some(value.to_owned());
        }
    }
    None
}

fn sdp_attribute(sdp: &str, name: &str) -> Option<String> {
    let candidates = [
        format!("a=x-nv-{name}:").to_ascii_lowercase(),
        format!("a={name}:").to_ascii_lowercase(),
    ];
    let (main, features) = describe_sections(sdp);
    // Features override the main config. Upstream video has its own identity and
    // must never overwrite the downstream transport's ICE/bundle settings.
    features
        .lines()
        .rev()
        .chain(main.lines().rev())
        .map(str::trim)
        .find_map(|line| {
            let lower = line.to_ascii_lowercase();
            candidates.iter().find_map(|prefix| {
                lower.strip_prefix(prefix).and_then(|_| {
                    line.get(prefix.len()..)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(ToOwned::to_owned)
                })
            })
        })
}

fn describe_sections(sdp: &str) -> (&str, &str) {
    let downstream = sdp.split_once("||").map_or(sdp, |(config, _)| config);
    downstream.split_once(";;").unwrap_or((downstream, ""))
}

fn play_disabled(sdp: &str) -> bool {
    sdp_attribute(sdp, "general.disablePlay").as_deref() == Some("1")
}

fn official_video_setup_control(control: &str) -> String {
    let lower = control.to_ascii_lowercase();
    if lower.starts_with("streamid=video/") && control.matches('/').count() == 1 {
        format!("{control}/0")
    } else {
        control.to_owned()
    }
}

fn video_setup_candidates(control: &str, target: &str) -> Vec<String> {
    let mut candidates = vec![official_video_setup_control(control)];
    if candidates[0] != control {
        candidates.push(control.to_owned());
    }
    for index in 0..candidates.len() {
        let control = &candidates[index];
        let lower = control.to_ascii_lowercase();
        if lower.starts_with("rtsps://") || lower.starts_with("rtsp://") {
            continue;
        }
        let absolute = format!(
            "{}/{}",
            target.trim_end_matches('/'),
            control.trim_start_matches('/')
        );
        if !candidates.contains(&absolute) {
            candidates.push(absolute);
        }
    }
    candidates
}

fn parse_video_peer(transport: &str) -> Option<(String, u16)> {
    let mut ip = None;
    let mut port = None;
    for part in transport.split([';', ',']) {
        let Some((name, value)) = part.trim().split_once('=') else {
            continue;
        };
        if name.eq_ignore_ascii_case("source") {
            ip = Some(value.trim().to_owned());
        } else if name.eq_ignore_ascii_case("X-GS-ServerPort") {
            port = value
                .trim()
                .split('-')
                .next()?
                .parse::<u16>()
                .ok()
                .filter(|port| *port != 0);
        }
    }
    Some((ip?, port?))
}

fn increment_hex(value: &str) -> Option<String> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = value.as_bytes().to_vec();
    let mut carry = true;
    for byte in bytes.iter_mut().rev() {
        if !carry {
            break;
        }
        let digit = (*byte as char).to_digit(16)?;
        if digit == 15 {
            *byte = b'0';
        } else {
            *byte = char::from_digit(digit + 1, 16)?.to_ascii_lowercase() as u8;
            carry = false;
        }
    }
    if carry {
        bytes.insert(0, b'1');
    }
    String::from_utf8(bytes).ok()
}

fn resolve_remote_ufrag(
    ping_payload: Option<&str>,
    described_ufrag: Option<&str>,
    ping_version: u8,
    server_bundle_port: Option<u16>,
) -> Option<String> {
    if let (Some(ufrag), Some(port)) = (described_ufrag, server_bundle_port) {
        return Some(format!("{ufrag}{port}"));
    }
    // Compatibility for seats missing one of the DESCRIBE fields. The explicit
    // decimal port above must win, including non-adjacent ports and carry.
    if let Some(payload) = ping_payload {
        if let Some(incremented) = increment_hex(payload) {
            return Some(incremented);
        }
        if payload.eq_ignore_ascii_case("PING") || ping_version == 6 {
            return Some(payload.to_owned());
        }
    }
    described_ufrag.map(ToOwned::to_owned)
}

fn random_runtime_key() -> Result<(String, u32), NvstRtspError> {
    let mut key = [0_u8; 32];
    let mut id = [0_u8; 4];
    getrandom::fill(&mut key).map_err(|error| {
        NvstRtspError::new(
            "randomness-unavailable",
            format!("Could not generate the NVST runtime key: {error}"),
        )
    })?;
    while u32::from_be_bytes(id) == 0 {
        getrandom::fill(&mut id).map_err(|error| {
            NvstRtspError::new(
                "randomness-unavailable",
                format!("Could not generate the NVST runtime key ID: {error}"),
            )
        })?;
    }
    Ok((
        key.iter().map(|byte| format!("{byte:02X}")).collect(),
        u32::from_be_bytes(id),
    ))
}

fn tcp_stream(socket: &WebSocket<MaybeTlsStream<TcpStream>>) -> Option<&TcpStream> {
    match socket.get_ref() {
        MaybeTlsStream::Plain(stream) => Some(stream),
        MaybeTlsStream::Rustls(stream) => Some(stream.get_ref()),
        _ => None,
    }
}

/// The round trip the kernel measures for `stream`, while nothing is unacknowledged.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn tcp_round_trip(stream: &TcpStream) -> Option<Duration> {
    use std::os::fd::AsRawFd;
    // libc has no `tcp_info` for Android. These are its kernel ABI offsets, in 32-bit words.
    const UNACKED: usize = 6;
    const RTT_US: usize = 17;
    let mut info = [0_u32; RTT_US + 1];
    let mut length = size_of_val(&info) as libc::socklen_t;
    // SAFETY: the kernel writes at most `length` bytes into `info`, which outlives the call.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::IPPROTO_TCP,
            libc::TCP_INFO,
            info.as_mut_ptr().cast(),
            &mut length,
        )
    };
    (result == 0 && length as usize == size_of_val(&info) && info[UNACKED] == 0 && info[RTT_US] > 0)
        .then(|| Duration::from_micros(u64::from(info[RTT_US])))
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn tcp_round_trip(_: &TcpStream) -> Option<Duration> {
    None
}

fn set_io_timeout(socket: &mut WebSocket<MaybeTlsStream<TcpStream>>, timeout: Duration) {
    match socket.get_mut() {
        MaybeTlsStream::Plain(stream) => {
            let _ = stream.set_read_timeout(Some(timeout));
            let _ = stream.set_write_timeout(Some(timeout));
        }
        MaybeTlsStream::Rustls(stream) => {
            let _ = stream.get_mut().set_read_timeout(Some(timeout));
            let _ = stream.get_mut().set_write_timeout(Some(timeout));
        }
        _ => {}
    }
}

fn set_read_timeout(socket: &mut WebSocket<MaybeTlsStream<TcpStream>>, timeout: Duration) {
    match socket.get_mut() {
        MaybeTlsStream::Plain(stream) => {
            let _ = stream.set_read_timeout(Some(timeout));
        }
        MaybeTlsStream::Rustls(stream) => {
            let _ = stream.get_mut().set_read_timeout(Some(timeout));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn options_rejection_is_not_success_even_when_the_server_says_ok() {
        let mut wire = "RTSP/1.0 400 OK\r\nCSeq: 1\r\n\r\n".to_owned();
        let response = take_rtsp_response(&mut wire, 1).unwrap().unwrap();
        let error = ensure_rtsp_ok("OPTIONS", &response).unwrap_err();
        assert_eq!(error.code, "nvst-attachment-rejected");
        assert_eq!(error.message, "OPTIONS failed: 400 OK");
        // A malformed SETUP must not initiate a cloud-session resume.
        assert_eq!(
            ensure_rtsp_ok("SETUP", &response).unwrap_err().code,
            "nvst-rtsp-failed"
        );
    }

    #[test]
    fn options_success_authorization_and_server_errors_keep_their_meaning() {
        for (status, expected) in [
            (200, None),
            (403, Some("nvst-forbidden")),
            (500, Some("nvst-rtsp-failed")),
        ] {
            let response = RtspResponse {
                status,
                status_text: "OK".to_owned(),
                headers: HashMap::new(),
                body: String::new(),
            };
            assert_eq!(
                ensure_rtsp_ok("OPTIONS", &response)
                    .err()
                    .map(|error| error.code),
                expected
            );
        }
    }

    #[test]
    fn describe_overrides_config_but_never_imports_upstream_identity_or_media() {
        let body = "v=0\r\na=x-nv-general.nativeRtcOnBundlePort:0\r\na=x-nv-general.icePasswordV2:main\r\nm=video 0 RTP/AVP\r\na=control:streamid=video/0\r\n;;v=0\r\na=x-nv-general.nativeRtcOnBundlePort:1 \r\na=x-nv-general.icePasswordV2:features\r\n||v=0\r\na=x-nv-general.icePasswordV2:upstream\r\na=x-nv-general.disablePlay:1\r\nm=audio 0 RTP/AVP\r\na=control:upstream-audio";
        assert_eq!(
            sdp_attribute(body, "general.nativeRtcOnBundlePort").as_deref(),
            Some("1")
        );
        assert_eq!(
            sdp_attribute(body, "general.icePasswordV2").as_deref(),
            Some("features")
        );
        assert_eq!(
            media_control(body, "video").as_deref(),
            Some("streamid=video/0")
        );
        assert_eq!(media_control(body, "audio"), None);
        assert!(!play_disabled(body));
        assert!(play_disabled(
            "a=x-nv-general.disablePlay:0\n;;a=x-nv-general.disablePlay:1"
        ));
        assert!(!play_disabled(
            "a=x-nv-general.disablePlay:1\n;;a=x-nv-general.disablePlay:0"
        ));
    }

    #[test]
    fn signalling_fallback_preserves_order_stops_on_success_and_respects_forbidden() {
        let mut attempts = Vec::new();
        let selected = try_signalling_endpoints(&["first", "second", "third"], |endpoint| {
            attempts.push(endpoint.to_owned());
            if endpoint == "first" {
                Err(NvstRtspError::new("nvst-rtsp-failed", "SETUP failed"))
            } else {
                Ok(endpoint.to_owned())
            }
        })
        .unwrap();
        assert_eq!(selected, "second");
        assert_eq!(attempts, ["first", "second"]);
        let mut attempts = 0;
        let error = try_signalling_endpoints::<()>(&["first", "second"], |_| {
            attempts += 1;
            Err(NvstRtspError::new("nvst-forbidden", "denied"))
        })
        .unwrap_err();
        assert_eq!(error.code, "nvst-forbidden");
        assert_eq!(attempts, 1);
        assert_eq!(
            try_signalling_endpoints::<()>(&[], |_| unreachable!())
                .unwrap_err()
                .code,
            "missing-rtsps-endpoint"
        );
    }

    #[test]
    fn bundle_identity_uses_described_decimal_port_not_hex_video_increment() {
        for port in [47999, 48000, 50000] {
            assert_eq!(
                resolve_remote_ufrag(Some("abcd47998"), Some("server+/"), 6, Some(port)),
                Some(format!("server+/{port}"))
            );
        }
    }

    #[test]
    fn each_negotiation_generates_a_fresh_key_and_nonzero_id() {
        let first = random_runtime_key().unwrap();
        let second = random_runtime_key().unwrap();
        assert_eq!(first.0.len(), 64);
        assert!(first.0.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(first.0, second.0);
        assert_ne!(first.1, 0);
        assert_ne!(second.1, 0);
    }

    #[test]
    fn http_503_is_a_control_service_failure_not_a_decoder_failure() {
        let response = tungstenite::http::Response::builder()
            .status(503)
            .body(Some(b"private response body".to_vec()))
            .unwrap();
        let error = rtsp_connect_error(&tungstenite::Error::Http(Box::new(response)));
        assert_eq!(error.code, "nvst-service-unavailable");
        assert!(error.message.contains("HTTP 503"));
        assert!(!error.message.contains("private response body"));
    }

    fn context() -> SessionContext {
        serde_json::from_value(json!({
            "session": {
                "sessionId": "session",
                "serverIp": "seat.nvidiagrid.net",
                "rtspsEndpoints": ["rtsps://seat.nvidiagrid.net:322/session"],
                "iceServers": [],
                "negotiatedStreamProfile": {
                    "codec": "AV1",
                    "fps": 120,
                    "colorQuality": "10bit_444"
                }
            },
            "settings": {
                "transportMode": "nvst",
                "codec": "H264",
                "resolution": "2560x1440",
                "fps": 60,
                "maxBitrateMbps": 75
            },
            "shortcuts": {}
        }))
        .expect("context")
    }

    #[test]
    fn bundle_endpoint_prefers_valid_bundle_mapping_over_video() {
        let mut value = context();
        value.session.media_connection_info =
            serde_json::from_value(json!({"ip":"203.0.113.2", "port":17181})).ok();
        value.session.connection_info = Some(
            serde_json::from_value(json!([
                {"ip":"203.0.113.2","port":17181,"usage":2},
                {"ip":"seat.partner.example","port":17999,"usage":17},
                {"ip":"203.0.113.2","port":0,"usage":17},
                {"ip":"203.0.113.2","port":17182,"usage":17}
            ]))
            .unwrap(),
        );
        let endpoint = bundle_endpoint(&value).unwrap();
        assert_eq!((endpoint.ip, endpoint.port), ("203.0.113.2", 17182));
        value.session.connection_info = None;
        assert_eq!(bundle_endpoint(&value).unwrap().port, 17181);
        value.session.media_connection_info = None;
        assert!(bundle_endpoint(&value).is_none());
    }

    #[test]
    fn separate_endpoints_take_the_bundle_from_the_offered_port_usage() {
        // The connection list of a YES seat.
        let mut context = context();
        context.session.connection_info = Some(
            serde_json::from_value(json!([
                {"ip":"203.0.113.2","port":322,"usage":14,"protocol":1},
                {"ip":"203.0.113.2","port":13897,"usage":2,"protocol":2},
                {"ip":"203.0.113.2","port":11231,"usage":17,"protocol":2},
                {"ip":"203.0.113.2","port":12924,"usage":3,"protocol":2},
                {"ip":"203.0.113.2","port":13900,"usage":1,"protocol":1},
                {"ip":"203.0.113.2","port":13944,"usage":1,"protocol":2},
                {"ip":"203.0.113.2","port":16972,"usage":13,"protocol":2}
            ]))
            .unwrap(),
        );
        assert!(separate_endpoints(&context, "").is_none());
        context
            .session
            .extra
            .insert("alliancePartner".into(), json!(true));
        assert!(separate_endpoints(&context, "").is_none());
        context.session.extra.insert("myYes".into(), json!(true));
        let ports = |usage: &str| {
            let describe = if usage.is_empty() {
                String::new()
            } else {
                format!("a=x-nv-general.clientBundlePortUsage:{usage}\r\n")
            };
            separate_endpoints(&context, &describe).map(|found| (found.video.1, found.bundle.1))
        };
        assert_eq!(ports(""), Some((13897, 13944)), "UDP control by default");
        assert_eq!(ports("0"), Some((13897, 13944)));
        assert_eq!(ports("2"), Some((13897, 12924)));
        assert_eq!(ports("7"), Some((13897, 11231)));
        assert_eq!(ports("1"), None, "one shared port is a unified socket");
        assert_eq!(ports("99"), None);
        context.session.connection_info = None;
        assert!(separate_endpoints(&context, "").is_none());
    }

    #[test]
    fn announce_matches_the_selected_socket_layout() {
        for unified_socket in [false, true] {
            let sdp = build_announce(
                &context(),
                AnnounceParams {
                    key: &"01".repeat(32),
                    key_id: 7,
                    port: 49006,
                    address: "192.0.2.10",
                    ufrag: "abcd",
                    password: "abcdefghijklmnopqrstuv",
                    fingerprint: "AA:BB",
                    video_port: 5004,
                    rtcp_on_sctp: true,
                    unified_socket,
                },
            );
            assert!(sdp.contains(&format!(
                "a=x-nv-general.enableUnifiedSocket:{}\r\n",
                u8::from(unified_socket)
            )));
        }
    }

    #[test]
    fn partner_announce_effective_socket_value_matches_the_media_receiver() {
        for unified_socket in [false, true] {
            let mut partner = context();
            partner
                .session
                .extra
                .insert("alliancePartner".into(), json!(true));
            let sdp = build_announce(
                &partner,
                AnnounceParams {
                    key: &"01".repeat(32),
                    key_id: 7,
                    port: 49006,
                    address: "192.0.2.10",
                    ufrag: "abcd",
                    password: "abcdefghijklmnopqrstuv",
                    fingerprint: "AA:BB",
                    video_port: 5004,
                    rtcp_on_sctp: true,
                    unified_socket,
                },
            );
            assert_eq!(
                sdp_attribute(&sdp, "general.enableUnifiedSocket"),
                Some(u8::from(unified_socket).to_string())
            );
            assert_eq!(
                sdp.matches("a=x-nv-general.enableUnifiedSocket:").count(),
                1
            );
            assert_eq!(
                sdp_attribute(&sdp, "general.clientBundlePort").as_deref(),
                Some("49006")
            );
            assert_eq!(
                sdp_attribute(&sdp, "general.iceUserNameFragmentV2").as_deref(),
                Some("abcd")
            );
        }
        assert!(!alliance::enabled(&context()));
    }

    #[test]
    fn installs_a_process_level_tls_crypto_provider() {
        ensure_tls_crypto_provider().expect("TLS provider");
        assert!(rustls::crypto::CryptoProvider::get_default().is_some());
    }

    fn test_announce(value: &SessionContext) -> String {
        build_announce(
            value,
            AnnounceParams {
                key: &"01".repeat(32),
                key_id: 7,
                port: 49006,
                address: "192.0.2.10",
                ufrag: "abcd",
                password: "abcdefghijklmnopqrstuv",
                fingerprint: "AA:BB",
                video_port: 5004,
                rtcp_on_sctp: true,
                unified_socket: false,
            },
        )
    }

    #[test]
    fn hdr_announce_requires_hevc_and_requests_ten_bit_bt2020() {
        let mut value = context();
        value.settings["hdrEnabled"] = json!(true);
        for codec in ["H264", "AV1", "H265", "HEVC"] {
            value.session.extra["negotiatedStreamProfile"]["codec"] = json!(codec);
            let sdp = test_announce(&value);
            let hdr = matches!(codec, "H265" | "HEVC");
            for name in ["dynamicRangeMode", "dx9EnableHdr"] {
                assert!(sdp.contains(&format!("a=x-nv-video[0].{name}:{}", u8::from(hdr))));
            }
            if hdr {
                assert!(sdp.contains("a=x-nv-video[0].encoderCscMode:5"));
                assert!(sdp.contains("a=x-nv-video[0].bitDepth:10"));
                assert!(sdp.contains("a=x-nv-video[0].chromaFormat:0"));
            }
        }
    }

    #[test]
    fn owned_announce_matches_current_official_bundle_baseline() {
        let sdp = test_announce(&context());
        assert!(sdp.contains("a=x-nv-video[0].maxFPS:120"));
        assert!(sdp.contains("a=x-nv-video[0].bitDepth:10"));
        assert!(sdp.contains("a=x-nv-video[0].chromaFormat:0"));
        assert!(sdp.contains("a=x-nv-video[0].encoderCscMode:2"));
        assert!(sdp.contains("a=x-nv-vqos[0].bitStreamFormat:2"));
        assert!(sdp.contains("a=x-nv-general.clientBundlePort:49006"));
        assert!(sdp.contains("a=x-nv-general.rtcDataChannelOnNativeBundle:1"));
        assert!(sdp.contains("a=x-nv-runtime.encryptionKey:"));
        assert!(sdp.contains("m=video 5004"));
        assert!(sdp.contains("framePacing.mode:2"));
        assert!(sdp.contains("framePacing.feedbackMode:0"));
        assert!(sdp.contains("fec.repairMinPercent:5"));
        assert!(sdp.contains("fec.repairMaxPercent:40"));
        assert!(sdp.contains("packetPacing.maxDelayUs:1000"));
        assert!(!sdp.contains("videoSplitEncodeStripsPerFrame:"));
        assert!(!sdp.contains("grc.enable:"));
        assert!(!sdp.contains("clientSupportHevc:"));
    }

    #[test]
    fn announce_uses_android_adaptation_without_exceeding_the_user_ceiling() {
        for dynamic_mode in [0, 1] {
            for (maximum_mbps, minimum, initial, expected_minimum, expected_initial) in [
                (1, 250, 250, 250, 250),
                (3, 750, 750, 750, 750),
                (75, 1000, 18750, 1000, 18750),
                // Android TV report: fixed profile and Custom with a 60 Mbps floor.
                (100, 5000, 100000, 5000, 100000),
                (100, 60000, 100000, 60000, 100000),
                // Clamp inconsistent JNI inputs before writing the server request.
                (3, 9000, 12000, 3000, 3000),
                (3, 750, 100, 750, 750),
            ] {
                let mut value = context();
                value.settings["maxBitrateMbps"] = json!(maximum_mbps);
                value.settings["networkAdaptation"] = json!({
                    "dynamicStreamingMode": dynamic_mode,
                    "minimumBitrateKbps": minimum,
                    "initialBitrateKbps": initial,
                });
                let sdp = build_announce(
                    &value,
                    AnnounceParams {
                        key: &"01".repeat(32),
                        key_id: 7,
                        port: 49006,
                        address: "192.0.2.10",
                        ufrag: "abcd",
                        password: "abcdefghijklmnopqrstuv",
                        fingerprint: "AA:BB",
                        video_port: 5004,
                        rtcp_on_sctp: true,
                        unified_socket: false,
                    },
                );
                assert!(sdp.contains(&format!(
                    "a=x-nv-vqos[0].dynamicStreamingMode:{dynamic_mode}\r\n"
                )));
                assert!(sdp.contains("a=x-nv-vqos[0].drc.enable:0\r\n"));
                assert!(sdp.contains(&format!(
                    "a=x-nv-vqos[0].dfc.adjustResAndFps:{dynamic_mode}\r\n"
                )));
                assert!(sdp.contains(&format!(
                    "a=x-nv-vqos[0].bw.minimumBitrateKbps:{expected_minimum}\r\n"
                )));
                assert!(sdp.contains(&format!(
                    "a=x-nv-video[0].initialBitrateKbps:{expected_initial}\r\n"
                )));
                assert!(sdp.contains(&format!(
                    "a=x-nv-vqos[0].bw.maximumBitrateKbps:{}\r\n",
                    maximum_mbps * 1000
                )));
                assert!(sdp.contains("a=x-nv-video[0].maxFPS:120\r\n"));
                assert_eq!(value.settings["maxBitrateMbps"], json!(maximum_mbps));
            }
        }
    }

    #[test]
    fn owned_announce_preserves_the_configured_200_mbps_ceiling() {
        let mut value = context();
        value.settings["maxBitrateMbps"] = json!(200);
        let sdp = build_announce(
            &value,
            AnnounceParams {
                key: &"01".repeat(32),
                key_id: 7,
                port: 49006,
                address: "192.0.2.10",
                ufrag: "abcd",
                password: "abcdefghijklmnopqrstuv",
                fingerprint: "AA:BB",
                video_port: 5004,
                rtcp_on_sctp: true,
                unified_socket: false,
            },
        );
        assert!(sdp.contains("a=x-nv-video[0].initialBitrateKbps:200000"));
        assert!(sdp.contains("a=x-nv-video[0].initialPeakBitrateKbps:200000"));
        assert!(sdp.contains("a=x-nv-vqos[0].bw.maximumBitrateKbps:200000"));
    }

    #[test]
    fn h264_announce_stays_eight_bit_420() {
        let mut value = context();
        value.session.extra["negotiatedStreamProfile"]["codec"] = json!("H264");
        value.session.extra["negotiatedStreamProfile"]["colorQuality"] = json!("10bit_444");
        assert_eq!(negotiated_color_format(&value, "H264"), (8, 0));
    }

    #[test]
    fn av1_announce_stays_420_but_preserves_ten_bit_depth() {
        let mut value = context();
        value.session.extra["negotiatedStreamProfile"]["colorQuality"] = json!("10bit_444");
        assert_eq!(negotiated_color_format(&value, "AV1"), (10, 0));
    }

    #[test]
    fn h265_announce_supports_ten_bit_444() {
        let mut value = context();
        value.session.extra["negotiatedStreamProfile"]["codec"] = json!("H265");
        value.session.extra["negotiatedStreamProfile"]["colorQuality"] = json!("10bit_444");
        assert_eq!(negotiated_color_format(&value, "H265"), (10, 1));
    }

    #[test]
    fn rtsp_parser_waits_for_body_and_checks_cseq() {
        let mut buffer = "RTSP/1.0 200 OK\r\nCSeq: 3\r\nContent-Length: 4\r\n\r\ntest".to_owned();
        let response = take_rtsp_response(&mut buffer, 3).unwrap().unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, "test");
        assert!(buffer.is_empty());
    }

    #[test]
    fn rtsp_parser_accepts_matching_request_id_when_setup_omits_cseq() {
        let mut buffer = "RTSP/1.0 200 OK\r\nRequest-Id: 3\r\nContent-Length: 0\r\n\r\n".to_owned();
        assert!(take_rtsp_response(&mut buffer, 3).unwrap().is_some());

        let mut uncorrelated = "RTSP/1.0 200 OK\r\nContent-Length: 0\r\n\r\n".to_owned();
        assert!(take_rtsp_response(&mut uncorrelated, 3).is_err());
    }

    #[test]
    fn rtsp_parser_ignores_blank_transport_padding_before_next_response() {
        let mut buffer =
            "\r\n\r\nRTSP/1.0 200 OK\r\nCSeq: 4\r\nRequest-Id: 4\r\nContent-Length: 0\r\n\r\n"
                .to_owned();
        let response = take_rtsp_response(&mut buffer, 4).unwrap().unwrap();
        assert_eq!(response.status, 200);
        assert!(buffer.is_empty());
    }

    #[test]
    fn official_setup_preserves_the_relative_video_control_target() {
        assert_eq!(
            official_video_setup_control("streamid=video/0"),
            "streamid=video/0/0"
        );
        assert_eq!(
            official_video_setup_control("streamid=video/0/0"),
            "streamid=video/0/0"
        );
    }

    #[test]
    fn endpoint_policy_rejects_local_and_private_addresses() {
        assert!(trusted_nvst_host("seat.nvidiagrid.net"));
        assert!(trusted_nvst_host("seat.partner.example"));
        assert!(trusted_nvst_host("8.8.8.8"));
        assert!(!trusted_nvst_host("localhost"));
        assert!(!trusted_nvst_host("127.0.0.1"));
        assert!(!trusted_nvst_host("10.0.0.8"));
        assert!(!trusted_nvst_host("[::1]"));
        assert!(!trusted_nvst_host("fd00::1"));
        assert!(!trusted_nvst_host("seat.local"));
    }

    #[test]
    fn ping_identity_increment_preserves_width_and_carry() {
        assert_eq!(increment_hex("00ff").as_deref(), Some("0100"));
        assert_eq!(increment_hex("ffff").as_deref(), Some("10000"));
        assert_eq!(increment_hex("PING"), None);
        assert_eq!(
            resolve_remote_ufrag(Some("00ff"), Some("described"), 6, None).as_deref(),
            Some("0100")
        );
        assert_eq!(
            resolve_remote_ufrag(None, Some("described"), 5, None).as_deref(),
            Some("described")
        );
    }
}

#[cfg(test)]
#[path = "nvst_rtsp_setup_tests.rs"]
mod setup_tests;
