use base64::Engine as _;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const RETRY_INTERVAL: Duration = Duration::from_millis(250);
const MAX_ATTEMPTS: u8 = 8;
const SILENT_HOST_TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) fn valid_cursor_channel_message(bytes: &[u8]) -> bool {
    if bytes.len() < 7 || !matches!(bytes[0], 0 | 1) {
        return false;
    }
    let image_length_offset = 5 + usize::from(bytes[4]);
    let Some(length) = bytes.get(image_length_offset..image_length_offset + 2) else {
        return false;
    };
    let image_length = usize::from(u16::from_le_bytes([length[0], length[1]]));
    let image_end = image_length_offset + 2 + image_length;
    bytes.len() >= image_end
        && matches!(bytes.len() - image_end, 0 | 4 | 6)
        && (bytes[0] != 0 || (bytes[4] == 0 && image_length == 0))
}

const MAX_CACHED_BITMAP_BYTES: usize = 8 * 1024 * 1024;

/// Bitmap cursors of one session. The host sends each image once and afterwards
/// refers to it by ID with an empty image, so all are kept up to a generous size limit;
/// beyond it the least recently shown go first.
#[derive(Debug, Default)]
pub(crate) struct NvstCursorBitmaps {
    cached: VecDeque<(u32, Vec<u8>)>,
}

impl NvstCursorBitmaps {
    /// Turns a 0x0110 payload into the cursor-channel message Qt already reads.
    ///
    /// Payload: ID u32, image length u16; with an image also u16, hotspot x/y u16 and a BMP
    /// file; then optional position x/y u16, a visibility byte and the image scale u16 (percent).
    /// The video no longer contains a pointer, so an unusable image becomes a plain arrow.
    pub(crate) fn normalize(&mut self, payload: &[u8]) -> Option<Vec<u8>> {
        const ARROW: [u8; 7] = [0, 1, 0, 0, 0, 0, 0];
        let header = payload.get(..6)?;
        let id = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let length = usize::from(u16::from_le_bytes([header[4], header[5]]));
        let known = self.cached.iter().position(|(cached, _)| *cached == id);
        let known = known.and_then(|index| self.cached.remove(index));
        let (image, mut rest) = if length == 0 {
            (known.map(|(_, image)| image), &payload[6..])
        } else {
            let hotspot = payload.get(8..12)?;
            let bitmap = payload.get(12..12 + length)?;
            (encode_bitmap(hotspot, bitmap), &payload[12 + length..])
        };
        if let Some(image) = &image {
            self.cached.push_back((id, image.clone()));
            while self
                .cached
                .iter()
                .map(|(_, image)| image.len())
                .sum::<usize>()
                > MAX_CACHED_BITMAP_BYTES
            {
                self.cached.pop_front();
            }
        } else {
            eprintln!("NVST bitmap cursor unusable: id={id} imageBytes={length}; showing an arrow");
        }
        let mut message = image.unwrap_or_else(|| ARROW.to_vec());
        if let Some((position, after)) = rest.split_at_checked(4) {
            message.extend_from_slice(position);
            rest = after;
        }
        message.extend_from_slice(rest.get(1..3).unwrap_or_default());
        Some(message)
    }
}

fn encode_bitmap(hotspot: &[u8], bitmap: &[u8]) -> Option<Vec<u8>> {
    const MIME: &[u8] = b"image/bmp";
    if !bitmap.starts_with(b"BM") {
        return None;
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(bitmap);
    let length = u16::try_from(encoded.len()).ok()?;
    let clamp = |low: u8, high: u8| if high == 0 { low } else { u8::MAX };
    let mut message = vec![
        1,
        0,
        clamp(hotspot[0], hotspot[1]),
        clamp(hotspot[2], hotspot[3]),
        MIME.len() as u8,
    ];
    message.extend_from_slice(MIME);
    message.extend_from_slice(&length.to_le_bytes());
    message.extend_from_slice(encoded.as_bytes());
    Some(message)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorCommand {
    Capture(bool),
    Tracking,
}

#[derive(Debug, Default)]
enum CaptureState {
    #[default]
    Inactive,
    Waiting {
        deadline: Instant,
        retry_at: Instant,
        attempts: u8,
    },
    Disabling {
        retry_at: Instant,
        attempts: u8,
        reason: &'static str,
    },
    Local,
    Exhausted,
}

#[derive(Debug, Default)]
pub(crate) struct NvstCursorCapture {
    state: CaptureState,
}

impl NvstCursorCapture {
    pub(crate) fn activate(&mut self, now: Instant) {
        self.state = CaptureState::Waiting {
            deadline: now + SILENT_HOST_TIMEOUT,
            retry_at: now + RETRY_INTERVAL,
            attempts: 1,
        };
    }

    pub(crate) fn reset(&mut self) {
        self.state = CaptureState::Inactive;
    }

    pub(crate) fn notify(&mut self, now: Instant) {
        if matches!(self.state, CaptureState::Waiting { .. }) {
            self.state = CaptureState::Disabling {
                retry_at: now,
                attempts: 0,
                reason: "cursor-notification",
            };
        }
    }

    pub(crate) fn update(
        &mut self,
        now: Instant,
        mut send: impl FnMut(CursorCommand) -> bool,
    ) -> bool {
        if let CaptureState::Waiting { deadline, .. } = self.state
            && now >= deadline
        {
            self.state = CaptureState::Disabling {
                retry_at: now,
                attempts: 0,
                reason: "silent-host-timeout",
            };
        }
        match &mut self.state {
            CaptureState::Waiting {
                retry_at, attempts, ..
            } if *attempts < MAX_ATTEMPTS && now >= *retry_at => {
                *attempts += 1;
                let capture_sent = send(CursorCommand::Capture(true));
                let tracking_sent = send(CursorCommand::Tracking);
                eprintln!(
                    "NVST cursor feature retry: attempt={attempts} captureSent={capture_sent} trackingSent={tracking_sent}"
                );
                *retry_at = now + RETRY_INTERVAL;
            }
            CaptureState::Disabling {
                retry_at,
                attempts,
                reason,
            } if now >= *retry_at => {
                *attempts += 1;
                let sent = send(CursorCommand::Capture(false));
                eprintln!(
                    "NVST cursor capture tx: command=0x0308 enabled=false reason={reason} attempt={attempts} queued={sent}"
                );
                if sent {
                    self.state = CaptureState::Local;
                    return true;
                }
                if *attempts == MAX_ATTEMPTS {
                    eprintln!(
                        "NVST cursor capture disable retries exhausted; retaining server-composited cursor until reactivation"
                    );
                    self.state = CaptureState::Exhausted;
                } else {
                    *retry_at = now + RETRY_INTERVAL;
                }
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_channel_requires_complete_supported_framing() {
        assert!(valid_cursor_channel_message(&[0, 0, 0, 0, 0, 0, 0]));
        assert!(valid_cursor_channel_message(&[
            0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ]));
        let custom = [
            1, 0, 1, 2, 3, b'p', b'n', b'g', 4, 0, b'a', b'b', b'c', b'd',
        ];
        assert!(valid_cursor_channel_message(&custom));
        for len in 0..custom.len() {
            assert!(!valid_cursor_channel_message(&custom[..len]));
        }
        assert!(!valid_cursor_channel_message(&[2, 1, 0, 0, 0, 0, 0]));
        assert!(!valid_cursor_channel_message(&[0, 1, 0, 0, 0, 1, 0, 42]));
        assert!(!valid_cursor_channel_message(&[0, 1, 0, 0, 0, 0, 0, 0]));
    }

    fn bitmap_payload(id: u32, hotspot: (u16, u16), image: &[u8], trailer: &[u8]) -> Vec<u8> {
        let mut payload = id.to_le_bytes().to_vec();
        payload.extend_from_slice(&(image.len() as u16).to_le_bytes());
        if !image.is_empty() {
            payload.extend_from_slice(&1_u16.to_le_bytes());
            payload.extend_from_slice(&hotspot.0.to_le_bytes());
            payload.extend_from_slice(&hotspot.1.to_le_bytes());
            payload.extend_from_slice(image);
        }
        payload.extend_from_slice(trailer);
        payload
    }

    // Trailers captured from a live host: without and with a pointer position.
    const TRAILER: &[u8] = &[0xff, 0x64, 0x00];
    const POSITION_TRAILER: &[u8] = &[0xf4, 0x91, 0x50, 0x86, 0x01, 0x64, 0x00];

    #[test]
    fn bitmap_cursors_become_cursor_channel_messages_and_are_recalled_by_id() {
        let mut bitmaps = NvstCursorBitmaps::default();
        let message = bitmaps
            .normalize(&bitmap_payload(1000, (3, 300), b"BM-first", TRAILER))
            .unwrap();
        assert_eq!(message[..5], [1, 0, 3, 255, 9]);
        assert_eq!(&message[5..14], b"image/bmp");
        assert_eq!(message[14..16], [12, 0]);
        assert_eq!(&message[16..28], b"Qk0tZmlyc3Q=");
        assert_eq!(message[28..], [0x64, 0x00]);

        bitmaps.normalize(&bitmap_payload(1001, (0, 0), b"BM-second", TRAILER));
        assert_eq!(
            bitmaps.normalize(&bitmap_payload(1000, (0, 0), b"", TRAILER)),
            Some(message.clone())
        );
        let moved = bitmaps
            .normalize(&bitmap_payload(1000, (0, 0), b"", POSITION_TRAILER))
            .unwrap();
        assert_eq!(moved[..28], message[..28]);
        assert_eq!(moved[28..], [0xf4, 0x91, 0x50, 0x86, 0x64, 0x00]);
        assert!(valid_cursor_channel_message(&moved));
    }

    #[test]
    fn unusable_bitmap_cursors_become_an_arrow() {
        let mut bitmaps = NvstCursorBitmaps::default();
        // Too large for the 16-bit image length of the cursor-channel message.
        let mut large = b"BM".to_vec();
        large.resize(50_000, 0);
        for image in [&b"PNG-image"[..], &large, b""] {
            let message = bitmaps
                .normalize(&bitmap_payload(1000, (0, 0), image, TRAILER))
                .unwrap();
            assert_eq!(message[..7], [0, 1, 0, 0, 0, 0, 0]);
        }
    }

    #[test]
    fn truncated_bitmap_cursors_are_ignored() {
        let mut bitmaps = NvstCursorBitmaps::default();
        let payload = bitmap_payload(1000, (0, 0), b"BM-image", &[]);
        for length in 0..payload.len() {
            assert_eq!(bitmaps.normalize(&payload[..length]), None);
        }
        assert!(bitmaps.normalize(&payload).is_some());
    }

    #[test]
    fn bitmap_cursor_cache_is_bounded() {
        let mut bitmaps = NvstCursorBitmaps::default();
        let mut image = b"BM".to_vec();
        image.resize(48_000, 0);
        let mut kind = |id, image: &[u8]| {
            bitmaps
                .normalize(&bitmap_payload(id, (0, 0), image, TRAILER))
                .unwrap()[0]
        };
        for id in 0..200 {
            kind(id, &image);
            // Shown throughout, like a game's default pointer.
            assert_eq!(kind(0, b""), 1);
        }
        assert_eq!((kind(1, b""), kind(199, b"")), (0, 1));
        let bytes: usize = bitmaps.cached.iter().map(|(_, image)| image.len()).sum();
        assert!(bytes <= MAX_CACHED_BITMAP_BYTES);
    }

    #[test]
    fn truncated_native_bitmaps_do_not_trigger_handoff() {
        let now = Instant::now();
        let mut capture = NvstCursorCapture::default();
        capture.activate(now);
        for length in 0..8_u8 {
            let mut bytes = vec![0x10, 0x01, length, 0];
            bytes.resize(4 + usize::from(length), 0);
            assert!(crate::nvst_input::server_cursor_messages(&bytes).is_empty());
        }
        assert!(!capture.update(now, |_| panic!("no valid notification")));
    }

    #[test]
    fn notification_hands_off_once_and_stops_enable_retries() {
        let now = Instant::now();
        let mut capture = NvstCursorCapture::default();
        capture.activate(now);
        capture.notify(now);
        let mut commands = Vec::new();
        assert!(capture.update(now, |command| {
            commands.push(command);
            true
        }));
        capture.notify(now + RETRY_INTERVAL);
        assert!(!capture.update(now + SILENT_HOST_TIMEOUT, |command| {
            commands.push(command);
            true
        }));
        assert_eq!(commands, [CursorCommand::Capture(false)]);
    }

    #[test]
    fn bitmap_notification_hands_off_without_synthesizing_shape_or_mode() {
        let now = Instant::now();
        let mut capture = NvstCursorCapture::default();
        capture.activate(now);
        let messages = crate::nvst_input::server_cursor_messages(&[
            0x10, 0x01, 0x08, 0x00, 0xde, 0xad, 0xbe, 0xef, 0, 0, 0, 0,
        ]);
        assert_eq!(messages.len(), 1);
        for message in messages {
            assert_eq!(message.normalized, None);
            assert_eq!(message.visible, None);
            capture.notify(now);
        }
        assert!(capture.update(now, |command| {
            assert_eq!(command, CursorCommand::Capture(false));
            true
        }));
    }

    #[test]
    fn silent_host_falls_back_after_bounded_enable_retries() {
        let now = Instant::now();
        let mut capture = NvstCursorCapture::default();
        capture.activate(now);
        let mut commands = Vec::new();
        for tick in 0..12 {
            assert!(!capture.update(now + RETRY_INTERVAL * tick, |command| {
                commands.push(command);
                true
            }));
        }
        assert_eq!(commands.len(), usize::from(MAX_ATTEMPTS - 1) * 2);
        assert!(
            commands
                .chunks_exact(2)
                .all(|pair| { pair == [CursorCommand::Capture(true), CursorCommand::Tracking] })
        );
        assert!(capture.update(now + SILENT_HOST_TIMEOUT, |command| {
            assert_eq!(command, CursorCommand::Capture(false));
            true
        }));
    }

    #[test]
    fn failed_disable_is_paced_and_reports_handoff_only_on_success() {
        let now = Instant::now();
        let mut capture = NvstCursorCapture::default();
        capture.activate(now);
        capture.notify(now);
        assert!(!capture.update(now, |command| {
            assert_eq!(command, CursorCommand::Capture(false));
            false
        }));
        capture.notify(now);
        assert!(!capture.update(now, |_| panic!("retry must be paced")));
        assert!(capture.update(now + RETRY_INTERVAL, |command| {
            assert_eq!(command, CursorCommand::Capture(false));
            true
        }));
    }

    #[test]
    fn exhausted_disable_retries_do_not_report_local_composition() {
        let now = Instant::now();
        let mut capture = NvstCursorCapture::default();
        capture.activate(now);
        capture.notify(now);
        let mut attempts = 0;
        for tick in 0..20 {
            capture.notify(now + RETRY_INTERVAL * tick);
            assert!(!capture.update(now + RETRY_INTERVAL * tick, |command| {
                assert_eq!(command, CursorCommand::Capture(false));
                attempts += 1;
                false
            }));
        }
        assert_eq!(attempts, MAX_ATTEMPTS);
        capture.activate(now);
        capture.notify(now);
        assert!(capture.update(now, |_| true));
    }

    #[test]
    fn reset_cancels_retries_and_reactivation_rearms_local_handoff() {
        let now = Instant::now();
        let mut capture = NvstCursorCapture::default();
        capture.notify(now);
        assert!(!capture.update(now, |_| panic!("inactive capture")));
        capture.activate(now);
        capture.notify(now);
        capture.reset();
        assert!(!capture.update(now + SILENT_HOST_TIMEOUT, |_| panic!("closed channel")));
        capture.activate(now);
        capture.notify(now);
        assert!(capture.update(now, |_| true));
        capture.activate(now);
        assert!(capture.update(now + SILENT_HOST_TIMEOUT, |command| {
            assert_eq!(command, CursorCommand::Capture(false));
            true
        }));
    }

    #[test]
    fn failed_enable_retries_do_not_cancel_silent_host_deadline() {
        let now = Instant::now();
        let mut capture = NvstCursorCapture::default();
        capture.activate(now);
        assert!(!capture.update(now + RETRY_INTERVAL, |_| false));
        assert!(capture.update(now + SILENT_HOST_TIMEOUT, |command| {
            assert_eq!(command, CursorCommand::Capture(false));
            true
        }));
    }
}
