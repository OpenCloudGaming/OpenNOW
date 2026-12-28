//! Answers one SDP or fmtp case per input line. run.py adds this file to a copy of the vendored str0m as a module.

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::format::{CodecConfig, FormatParams, PayloadParams};
use crate::media::MediaKind;
use crate::rtp_::Direction;
use crate::sdp::{FormatParam, MediaAttribute, MediaLine, Sdp, SdpError, SdpOffer, SessionAttribute, Setup};
use crate::{Candidate, IceCreds};

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\r', "\\r").replace('\n', "\\n")
}

fn option<T: ToString>(v: Option<T>) -> String {
    v.map_or("none".to_string(), |v| format!("some({})", v.to_string()))
}

fn list<T: ToString>(v: impl IntoIterator<Item = T>) -> String {
    let parts: Vec<_> = v.into_iter().map(|v| v.to_string()).collect();
    format!("[{}]", parts.join(","))
}

fn error_text(input: &str, e: SdpError) -> String {
    let text = e.to_string();
    let Some((head, rest)) = text.split_once("0x") else { return text };
    let end = rest.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(rest.len());
    let at = usize::from_str_radix(&rest[..end], 16).unwrap() - input.as_ptr() as usize;
    format!("{head}{at}{}", &rest[end..])
}

fn param(p: &FormatParam) -> String {
    if matches!(p, FormatParam::Unknown) { "?".into() } else { p.to_string() }
}

fn candidate(c: &Candidate) -> String {
    format!("{} local {}", c.to_sdp_string(), c.local())
}

fn session_attribute(a: &SessionAttribute) -> String {
    use SessionAttribute::*;
    match a {
        Group { .. } => "group".into(),
        MsidSemantic { semantic, stream_ids } => format!("semantic({semantic}){}", list(stream_ids)),
        AllowMixedExts => "mixed".into(),
        IceLite => "lite".into(),
        IceUfrag(_) => "ufrag".into(),
        IcePwd(_) => "pwd".into(),
        IceOptions(_) => "options".into(),
        Fingerprint(_) => "fingerprint".into(),
        Setup(_) => "setup".into(),
        Candidate(c) => candidate(c),
        EndOfCandidates => "end".into(),
        Unused(_) => "unused".into(),
    }
}

fn media_attribute(a: &MediaAttribute) -> String {
    use MediaAttribute::*;
    match a {
        Rtcp(_) => "rtcp".into(),
        IceUfrag(_) => "ufrag".into(),
        IcePwd(_) => "pwd".into(),
        IceOptions(_) => "options".into(),
        Fingerprint(_) => "fingerprint".into(),
        Setup(_) => "setup".into(),
        Mid(_) => "mid".into(),
        SctpPort(_) => "port".into(),
        MaxMessageSize(_) => "size".into(),
        SctpInit(_) => "init".into(),
        ExtMap { .. } => "ext".into(),
        RecvOnly | SendRecv | SendOnly | Inactive => "direction".into(),
        Msid(m) => format!("msid({})({})", m.stream_id, m.track_id),
        RtcpMux => "mux".into(),
        RtcpMuxOnly => "muxonly".into(),
        RtcpRsize => "rsize".into(),
        Candidate(c) => candidate(c),
        EndOfCandidates => "end".into(),
        RtpMap { value, .. } => format!("map({:?})", value.codec),
        RtcpFb { .. } => "fb".into(),
        Fmtp { values, .. } => format!("fmtp<{}>", values.iter().map(param).collect::<Vec<_>>().join(";")),
        Rid { id, pt, restriction, .. } => format!(
            "rid({},{}){}{}", id.0, id.1, list(pt), list(restriction.iter().map(|(k, v)| format!("{k}={v}")))
        ),
        Simulcast(s) => format!(
            "simulcast({}){}{}", s.is_munged,
            list(s.send.iter().map(|l| format!("{}", l.restriction_id.1))), list(s.recv.iter().map(|l| format!("{}", l.restriction_id.1)))
        ),
        SsrcGroup { .. } => "ssrcgroup".into(),
        Ssrc { .. } => "ssrc".into(),
        Unused(_) => "unused".into(),
    }
}

fn structure(sdp: &Sdp) -> String {
    let mut s = list(sdp.session.attrs.iter().map(session_attribute));
    for m in &sdp.media_lines {
        s += &format!("{}{}", m.disabled, list(m.attrs.iter().map(media_attribute)));
    }
    s
}

fn payload(p: &PayloadParams) -> String {
    format!(
        "{}/{}/{:?}/{}/{}/{}/{}{}{}{}{}",
        p.pt(), option(p.resend()), p.spec().codec, p.spec().clock_rate, option(p.spec().channels), p.spec().format,
        p.fb_transport_cc() as u8, p.fb_nack() as u8, p.fb_pli() as u8, p.fb_fir() as u8, p.fb_remb() as u8,
    )
}

fn payloads(params: &[PayloadParams]) -> String {
    list(params.iter().map(payload))
}

fn creds(c: Option<IceCreds>) -> String {
    option(c.map(|c| format!("{} {}", c.ufrag, c.pass)))
}

fn setup(s: Option<Setup>) -> String {
    let others = [Setup::ActPass, Setup::Active, Setup::Passive];
    let fits = s.map(|s| list(others.iter().map(|o| option(s.compare_to_remote(*o).map(|v| v.setup_line().to_string())))));
    option(s.map(|s| s.setup_line().to_string())) + &fits.unwrap_or_default()
}

fn line(l: &MediaLine) -> String {
    let ssrcs = l.ssrc_info().into_iter().map(|i| {
        format!("{}/{}/{}/{}/{}", i.ssrc, option(i.repairs), option(i.cname), option(i.stream_id), option(i.track_id))
    });
    let mut s = [
        l.mid().to_string(), format!("{}", l.direction()), option(l.msid().map(|m| format!("{} {}", m.stream_id, m.track_id))),
        payloads(&l.rtp_params()), setup(l.setup()), creds(l.ice_creds()), option(l.fingerprint()),
        list(l.ice_candidates().map(candidate)), l.end_of_candidates().to_string(),
        list(l.extmaps().iter().map(|(id, e)| format!("{id} {}", e.as_uri()))), list(l.rids()),
        option(l.simulcast().map(|s| MediaAttribute::Simulcast(s.invert()).to_string())),
        list(ssrcs), option(l.max_message_size()), option(l.sctp_init()),
    ]
    .join("~");
    if l.attrs.iter().any(|a| a.is_direction()) {
        let mut turned = l.clone();
        turned.set_direction(l.direction().invert());
        s += &format!("~{}", turned.direction());
    }
    s
}

fn config(mask: u32) -> CodecConfig {
    let mut c = CodecConfig::new_with_defaults();
    c.enable_pcmu(mask & 1 != 0);
    c.enable_pcma(mask & 2 != 0);
    c.enable_g722(mask & 4 != 0);
    c.enable_comfort_noise(mask & 8 != 0);
    c.enable_opus(mask & 16 != 0);
    c.enable_vp8(mask & 32 != 0);
    c.enable_h264(mask & 64 != 0);
    c.enable_h265(mask & 128 != 0);
    c.enable_h266(mask & 256 != 0);
    c.enable_vp9(mask & 512 != 0);
    c.enable_av1(mask & 1024 != 0);
    c
}

const DIRECTIONS: [Direction; 4] = [Direction::SendOnly, Direction::RecvOnly, Direction::SendRecv, Direction::Inactive];

fn negotiate(mask: u32, sdp: &Sdp, fixed: Option<Direction>) -> String {
    let mut c = config(mask);
    let mut out = String::new();
    for l in &sdp.media_lines {
        let remote = l.rtp_params();
        let dir = fixed.unwrap_or(l.direction());
        for r in &remote {
            let scores = c.params().iter().map(|p| option(p.match_score(r)));
            out += &format!("{}{}{}", option(c.match_params(*r).map(payload)), option(c.sdp_match_remote(*r, dir)), list(scores));
        }
        if let Err(e) = catch_unwind(AssertUnwindSafe(|| c.update_params(&remote, dir))) {
            let message = e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string()));
            return out + "!refused " + &message.unwrap_or_default();
        }
        out += &format!("{}{}", payloads(c.params()), list(c.params().iter().map(|p| p.locked as u8)));
    }
    for kind in [MediaKind::Audio, MediaKind::Video] {
        let mut attrs = vec![];
        for p in c.all_for_kind(kind) {
            p.as_media_attrs(&mut attrs);
        }
        for a in &attrs {
            out += &a.to_string();
        }
    }
    out
}

fn sdp_case(mask: u32, input: &str) -> String {
    let sdp = match SdpOffer::from_sdp_string(input) {
        Ok(sdp) => sdp,
        Err(e) => return format!("E {}", error_text(input, e)),
    };
    let text = sdp.to_sdp_string();
    let again = match SdpOffer::from_sdp_string(&text) {
        Ok(again) => format!("{}|{}", structure(&again), again.to_sdp_string()),
        Err(e) => error_text(&text, e),
    };
    let mut candidates: Vec<_> = sdp.ice_candidates().map(candidate).collect();
    candidates.sort();
    let mut parts = vec![
        "O".to_string(), structure(&sdp), text, again, option(sdp.bundle_mids().map(list)),
        sdp.assert_consistency().map_or_else(|e| e.to_string(), |()| "consistent".into()),
        option(sdp.fingerprint()), creds(sdp.ice_creds()), setup(sdp.setup()), list(candidates), option(sdp.sctp_init()),
        format!("{}{}", sdp.session.ice_lite(), sdp.session.end_of_candidates()),
    ];
    parts.extend(sdp.media_lines.iter().map(line));
    parts.extend(DIRECTIONS.iter().map(|d| negotiate(mask, &sdp, Some(*d))));
    parts.push(negotiate(mask, &sdp, None));
    parts.join("|")
}

fn answer(case: &str) -> String {
    let (kind, hex) = case.split_once(' ').unwrap();
    let bytes = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
    let text = String::from_utf8(bytes).unwrap();
    let answer = if kind == "f" {
        let params = FormatParams::parse_line(&text);
        params.to_string()
    } else {
        sdp_case(kind.parse().unwrap(), &text)
    };
    escape(&answer)
}

/// Reads the cases on stdin and writes the answers.
pub fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let cases = std::io::read_to_string(std::io::stdin()).unwrap();
    let mut out = String::new();
    for case in cases.lines() {
        out += &catch_unwind(|| answer(case)).unwrap_or("PANIC".into());
        out.push('\n');
    }
    print!("{out}");
}
