use std::collections::HashMap;
use std::time::{Duration, Instant};
use serde_json::{Value, json};
use http::Uri;
use crate::Session;
#[path = "diagnostics.rs"] mod diagnostics;
#[path = "decode_progress.rs"] mod decode_progress;
#[path = "telemetry.rs"] mod telemetry;
#[path = "sdp.rs"] mod sdp;
use decode_progress::*;
use telemetry::*;

#[derive(Debug)]
pub struct Failure { pub code: &'static str, pub message: String }
impl Failure { fn signaling(m: impl Into<String>) -> Self { Self { code: "webrtc-signaling-failed", message: m.into() } } }
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IceCandidate {
    pub candidate: String,
    #[serde(default)] pub sdp_mid: Option<String>,
    #[serde(default)] pub sdp_m_line_index: Option<u16>,
    #[serde(default)] pub username_fragment: Option<String>,
}
pub enum CapturedInput { MouseMove { delta_x: i16, delta_y: i16 }, MouseAbsolute { x: u16, y: u16, width: u16, height: u16 }, Other }
pub struct CapturedInputSample { pub input: CapturedInput, pub captured_at: Instant }
pub enum MediaFeedback { PlaybackStarted { backend: &'static str }, DecodeTimings(DecodeTimingsReport), Other }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeTimingsReport {
    pub last_output_at: Option<Instant>, pub in_flight: usize, pub oldest_in_flight_at: Option<Instant>,
    pub epoch: u64, pub epoch_started_at: Option<Instant>,
}

//ITEMS

fn fail(f: Failure) -> Value { json!({"code": f.code, "message": f.message}) }
fn incoming(i: Option<Incoming>) -> Value {
    match i {
        None => Value::Null,
        Some(Incoming::Offer(s)) => json!(["offer", s]),
        Some(Incoming::Closed(s)) => json!(["closed", s]),
        Some(Incoming::Candidate(c)) => json!(["candidate", c.candidate, c.sdp_mid, c.sdp_m_line_index, c.username_fragment]),
    }
}
fn event(e: Option<DecodeProgressEvent>) -> Value {
    match e {
        None => Value::Null,
        Some(DecodeProgressEvent::KeyframeRequested { idle_for, in_flight }) => json!(["keyframe", idle_for.as_nanos() as u64, in_flight]),
        Some(DecodeProgressEvent::RecoveryNeeded { idle_for, in_flight }) => json!(["recovery", idle_for.as_nanos() as u64, in_flight]),
    }
}

pub fn run(c: &Value) -> Value {
    let base = Instant::now();
    let at = |v: &Value| base + Duration::from_millis(v.as_u64().unwrap());
    let maybe = |v: &Value| v.as_u64().map(|n| base + Duration::from_millis(n));
    let s = |i: usize| c[i].as_str().unwrap();
    match s(0) {
        "transport" => json!(diagnostics::summarize(s(1))),
        "nvst" => {
            let n = |i: usize| c[3][i].as_u64().unwrap() as u32;
            let stream = crate::MediaStreamConfig { width: n(0), height: n(1), fps: n(2), bitrate_bps: n(3), color_quality: crate::Q(n(4) == 10, false), hdr: false };
            sdp::nvst_answer(s(1), s(2), stream).map_or_else(fail, |v| json!(v))
        }
        "signin" => {
            let session = Session { session_id: s(2).to_owned(), extra: c[1].as_object().unwrap().clone() };
            sign_in_url(&session, s(3)).map_or_else(fail, |v| json!(v))
        }
        "signal" => {
            let mut p = Protocol::new(s(1).to_owned());
            let mut out = vec![p.peer_info(1920, 1080)];
            for m in c[2].as_array().unwrap() {
                out.push(match p.receive(m.as_str().unwrap()) { Ok((r, i)) => json!([r, incoming(i)]), Err(f) => fail(f) });
                out.push(p.peer_message(json!({"echo": m})));
            }
            json!(out)
        }
        "progress" => {
            let mut p = Progress::new(at(&json!(1000)), c[1].as_u64());
            json!(c[2].as_array().unwrap().iter().map(|step| {
                let now = at(&step[2]);
                match step[0].as_str().unwrap() {
                    "published" => p.observe_published(step[1].as_u64(), now),
                    "presented" => p.observe_feedback(&MediaFeedback::PlaybackStarted { backend: "x" }, now),
                    _ => p.observe_feedback(&MediaFeedback::DecodeTimings(DecodeTimingsReport { last_output_at: maybe(&step[1]), in_flight: 0, oldest_in_flight_at: None, epoch: 0, epoch_started_at: None }), now),
                }
                p.poll(now).map_or_else(fail, |v| json!(v))
            }).collect::<Vec<_>>())
        }
        "watchdog" => {
            let mut w = DecodeProgressWatchdog::default();
            let policy = DecodeProgressPolicy { stall: Duration::from_millis(8000), keyframe_grace: Duration::from_millis(4000), recovery_grace: Duration::from_millis(8000) };
            json!(c[1].as_array().unwrap().iter().map(|r| {
                let t = DecodeTimingsReport { epoch: r[0].as_u64().unwrap(), epoch_started_at: maybe(&r[1]), in_flight: r[2].as_u64().unwrap() as usize, oldest_in_flight_at: maybe(&r[3]), last_output_at: maybe(&r[4]) };
                let e = event(w.poll(&t, r[5].as_bool().unwrap(), maybe(&r[6]), at(&r[7]), policy));
                json!([e, format!("{:?}", w.stage())])
            }).collect::<Vec<_>>())
        }
        "mouse" => {
            let mut t = MouseInputTimings::default();
            let us = |v: &Value| base + Duration::from_micros(v.as_u64().unwrap());
            let mut out = vec![];
            for r in c[1].as_array().unwrap() {
                let input = match r[0].as_u64().unwrap() { 0 => CapturedInput::MouseMove { delta_x: 1, delta_y: 1 }, _ => CapturedInput::MouseAbsolute { x: 1, y: 1, width: 1, height: 1 } };
                t.record(&CapturedInputSample { input, captured_at: us(&r[1]) }, us(&r[2]));
                if r[3] == true { out.push(json!(t.take_report())); }
            }
            out.push(json!(t.take_report()));
            json!(out)
        }
        "media" => {
            let (mut previous, mut peak) = (0u64, 0f64);
            json!(c[1].as_array().unwrap().iter().map(|r| {
                let v = media_telemetry(Duration::from_millis(r[0].as_u64().unwrap()), r[1].as_u64().unwrap(), r[2].as_u64().unwrap(), r[3].as_u64(), &mut previous, &mut peak);
                json!([v, previous])
            }).collect::<Vec<_>>())
        }
        _ => json!("unknown"),
    }
}
