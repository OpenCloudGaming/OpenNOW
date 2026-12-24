use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use str0m::rtp::RtpHeader;

const INITIAL_TARGET_MS: u64 = 45;
const MAX_TARGET_MS: u64 = 200;
const UNDERFLOW_INCREASE_MS: u64 = 20;
/// Slack is the time a packet waits between arriving and its deadline. Each window remembers the
/// least slack any packet in it had.
const SLACK_WINDOW: Duration = Duration::from_secs(1);
const SLACK_WINDOWS_REMEMBERED: usize = 5;
/// What a decrease leaves beyond the least slack the remembered windows saw.
const SLACK_MARGIN: Duration = Duration::from_millis(5);
/// The most one window lowers the target, the same step a late burst raises it by. A larger
/// surplus drains over several windows, so the audio a decrease releases at once stays well
/// inside the PCM queue downstream instead of overflowing it.
const MAX_DECREASE_PER_WINDOW_MS: u64 = UNDERFLOW_INCREASE_MS;
const MAX_PACKETS: usize = 80;
const MAX_PAYLOAD_BYTES: usize = 9 * 1275 + 33;

pub(crate) struct AudioPacket {
    pub header: RtpHeader,
    pub payload: Arc<[u8]>,
    pub received_at_us: u64,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct AudioJitterStats {
    pub reordered: u64,
    pub stale: u64,
    pub overflow: u64,
    pub invalid: u64,
    pub source_resets: u64,
    pub underflows: u64,
    pub playout_resyncs: u64,
    pub target_decreases: u64,
}

pub(crate) struct AudioJitterBuffer {
    clock_rate_hz: u32,
    anchor: Option<(u32, u32, Instant)>,
    packets: VecDeque<AudioPacket>,
    last_played: Option<(u32, u16)>,
    target_ms: u64,
    late_burst: bool,
    slack_window: Option<(Instant, Duration)>,
    /// Each completed window's least slack, oldest first.
    recent_least_slack: VecDeque<Duration>,
    pub stats: AudioJitterStats,
}

impl AudioJitterBuffer {
    pub fn new(clock_rate_hz: u32) -> Self {
        assert!(clock_rate_hz > 0);
        Self {
            clock_rate_hz,
            anchor: None,
            packets: VecDeque::with_capacity(MAX_PACKETS),
            last_played: None,
            target_ms: INITIAL_TARGET_MS,
            late_burst: false,
            slack_window: None,
            recent_least_slack: VecDeque::with_capacity(SLACK_WINDOWS_REMEMBERED),
            stats: AudioJitterStats::default(),
        }
    }

    pub fn target_ms(&self) -> u64 {
        self.target_ms
    }

    pub fn len(&self) -> usize {
        self.packets.len()
    }

    fn deadline(&self, timestamp: u32) -> Instant {
        let (_, base_timestamp, base_time) = self.anchor.expect("packet has an anchor");
        let delta = timestamp.wrapping_sub(base_timestamp) as i32;
        let duration = Duration::from_micros(
            u64::from(delta.unsigned_abs()) * 1_000_000 / u64::from(self.clock_rate_hz),
        );
        let base_time = base_time + Duration::from_millis(self.target_ms);
        if delta < 0 {
            base_time.checked_sub(duration).unwrap_or(base_time)
        } else {
            base_time + duration
        }
    }

    pub fn push(&mut self, packet: AudioPacket, now: Instant) {
        if packet.payload.is_empty() || packet.payload.len() > MAX_PAYLOAD_BYTES {
            self.stats.invalid += 1;
            return;
        }
        let ssrc = *packet.header.ssrc;
        let timestamp = packet.header.timestamp;
        if self.anchor.is_none_or(|(source, _, _)| source != ssrc) {
            if self.anchor.is_some() {
                self.stats.source_resets += 1;
            }
            self.packets.clear();
            self.last_played = None;
            self.anchor = Some((ssrc, timestamp, now));
            self.target_ms = INITIAL_TARGET_MS;
            self.late_burst = false;
            self.slack_window = None;
            self.recent_least_slack.clear();
        }
        if self
            .last_played
            .is_some_and(|(played_timestamp, sequence)| {
                let delta = timestamp.wrapping_sub(played_timestamp) as i32;
                delta < 0
                    || packet.header.sequence_number.wrapping_sub(sequence) >= 0x8000
                    || packet.header.sequence_number == sequence
            })
            || self
                .packets
                .iter()
                .any(|queued| queued.header.sequence_number == packet.header.sequence_number)
        {
            self.stats.stale += 1;
            return;
        }
        let mut late = self.last_played.is_some() && now > self.deadline(timestamp);
        let has_newer_queued = self
            .packets
            .back()
            .is_some_and(|newest| (timestamp.wrapping_sub(newest.header.timestamp) as i32) < 0);
        if late && !self.late_burst {
            self.stats.underflows += 1;
            self.target_ms = (self.target_ms + UNDERFLOW_INCREASE_MS).min(MAX_TARGET_MS);
        } else if late && !has_newer_queued {
            // Sustained lateness means the anchor no longer tracks arrivals:
            // a slow sender clock or a delivery pause leaves every packet
            // playable on arrival once the target ceiling is exhausted.
            // Re-anchor on this packet so playout rebuilds the bounded reserve.
            self.anchor = Some((ssrc, timestamp, now));
            self.stats.playout_resyncs += 1;
            late = false;
        }
        self.late_burst = late;
        if self.deadline(timestamp).saturating_duration_since(now)
            > Duration::from_millis(self.target_ms + MAX_TARGET_MS)
        {
            self.stats.overflow += self.packets.len() as u64;
            self.packets.clear();
            self.anchor = Some((ssrc, timestamp, now));
        }
        let slack = if late {
            Duration::ZERO
        } else {
            self.deadline(timestamp).saturating_duration_since(now)
        };
        self.observe_slack(slack, now);
        let index = self
            .packets
            .iter()
            .position(|queued| {
                let delta = timestamp.wrapping_sub(queued.header.timestamp) as i32;
                delta < 0
                    || (delta == 0
                        && (packet
                            .header
                            .sequence_number
                            .wrapping_sub(queued.header.sequence_number)
                            as i16)
                            < 0)
            })
            .unwrap_or(self.packets.len());
        if index < self.packets.len() {
            self.stats.reordered += 1;
        }
        self.packets.insert(index, packet);
        let queued = self.packets.len();
        while self.packets.len() > MAX_PACKETS
            || self
                .packets
                .front()
                .zip(self.packets.back())
                .is_some_and(|(first, last)| {
                    u64::from(last.header.timestamp.wrapping_sub(first.header.timestamp)) * 1_000
                        > u64::from(self.clock_rate_hz) * MAX_TARGET_MS
                })
        {
            self.packets.pop_front();
            self.stats.overflow += 1;
        }
        if self.packets.len() < queued {
            let first = self.packets.front().expect("bounded queue retains audio");
            if now < self.deadline(first.header.timestamp) {
                let next = self.packets.get(1).unwrap_or(first);
                self.anchor = Some((
                    ssrc,
                    next.header.timestamp,
                    now - Duration::from_millis(self.target_ms),
                ));
                self.stats.playout_resyncs += 1;
            }
        }
    }

    /// Lowers the target to what the remembered windows needed once each of them had more slack
    /// than the margin. Every deadline is `anchor + target + media offset`, so queued packets
    /// become due sooner by the same amount, keeping their order and spacing.
    fn observe_slack(&mut self, slack: Duration, now: Instant) {
        let (started, least) = self.slack_window.get_or_insert((now, Duration::MAX));
        *least = (*least).min(slack);
        if now.duration_since(*started) < SLACK_WINDOW {
            return;
        }
        let least = *least;
        self.slack_window = None;
        if self.recent_least_slack.len() == SLACK_WINDOWS_REMEMBERED {
            self.recent_least_slack.pop_front();
        }
        self.recent_least_slack.push_back(least);
        let least_remembered = *self
            .recent_least_slack
            .iter()
            .min()
            .expect("a window was just remembered");
        let unneeded = least_remembered.saturating_sub(SLACK_MARGIN);
        let unneeded = (unneeded.as_millis() as u64).min(MAX_DECREASE_PER_WINDOW_MS);
        let mut decrease = unneeded.min(self.target_ms.saturating_sub(INITIAL_TARGET_MS));
        if decrease > 0 {
            self.target_ms -= decrease;
            self.stats.target_decreases += 1;
        } else if let Some((_, _, anchored_at)) = &mut self.anchor {
            // Re-anchoring after a pause delays playout without raising the target. Slack beyond
            // the whole initial target is that delay, so take it back from the anchor.
            let surplus = (least_remembered.as_millis() as u64)
                .saturating_sub(INITIAL_TARGET_MS)
                .min(MAX_DECREASE_PER_WINDOW_MS);
            if let Some(earlier) = anchored_at.checked_sub(Duration::from_millis(surplus)) {
                *anchored_at = earlier;
                decrease = surplus;
            }
        }
        if decrease == 0 {
            return;
        }
        let decrease = Duration::from_millis(decrease);
        for least in &mut self.recent_least_slack {
            *least = least.saturating_sub(decrease);
        }
    }

    pub fn pop(&mut self, now: Instant) -> Option<AudioPacket> {
        let packet = self.packets.front()?;
        if now < self.deadline(packet.header.timestamp) {
            return None;
        }
        let packet = self.packets.pop_front()?;
        self.last_played = Some((packet.header.timestamp, packet.header.sequence_number));
        Some(packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(sequence: u16, timestamp: u32) -> AudioPacket {
        AudioPacket {
            header: RtpHeader {
                sequence_number: sequence,
                timestamp,
                ssrc: 42.into(),
                ..RtpHeader::default()
            },
            payload: Arc::from([sequence as u8]),
            received_at_us: 1234,
        }
    }

    #[test]
    fn timestamp_ordering_preserves_sequence_payload_and_arrival_metadata() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        buffer.push(packet(10, 2400), origin);
        buffer.push(packet(12, 2880), origin);
        buffer.push(packet(11, 2640), origin + Duration::from_millis(20));
        assert!(buffer.pop(origin + Duration::from_millis(44)).is_none());
        for (offset, sequence) in [(45, 10), (50, 11), (55, 12)] {
            let frame = buffer.pop(origin + Duration::from_millis(offset)).unwrap();
            assert_eq!(frame.header.sequence_number, sequence);
            assert_eq!(frame.header.timestamp, u32::from(sequence) * 240);
            assert_eq!(frame.received_at_us, 1234);
            assert_eq!(&*frame.payload, &[sequence as u8]);
        }
        assert_eq!(buffer.stats.reordered, 1);
    }

    #[test]
    fn wraps_duplicates_and_source_change_remain_bounded() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        buffer.push(packet(65535, u32::MAX - 239), origin);
        buffer.push(packet(1, 240), origin);
        buffer.push(packet(0, 0), origin);
        buffer.push(packet(0, 0), origin);
        for sequence in [65535, 0, 1] {
            assert_eq!(
                buffer
                    .pop(origin + Duration::from_millis(55))
                    .unwrap()
                    .header
                    .sequence_number,
                sequence
            );
        }
        buffer.push(packet(0, 0), origin);
        assert_eq!(buffer.stats.stale, 2);
        let mut replacement = packet(1, 0);
        replacement.header.ssrc = 43.into();
        buffer.push(replacement, origin);
        assert_eq!(buffer.stats.source_resets, 1);
        assert!(buffer.pop(origin + Duration::from_millis(44)).is_none());
        assert_eq!(
            *buffer
                .pop(origin + Duration::from_millis(45))
                .unwrap()
                .header
                .ssrc,
            43
        );
    }

    #[test]
    fn late_bursts_raise_target_in_twenty_millisecond_steps_up_to_ceiling() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        buffer.push(packet(0, 0), origin);
        buffer.pop(origin + Duration::from_millis(45)).unwrap();
        for step in 1..=20 {
            let sequence = step * 2 - 1;
            let timestamp = u32::from(step) * 48_000;
            let late =
                origin + Duration::from_millis(u64::from(step) * 1_000 + buffer.target_ms() + 1);
            buffer.push(packet(sequence, timestamp), late);
            assert_eq!(buffer.target_ms(), (45 + u64::from(step) * 20).min(200));
            buffer.pop(late + Duration::from_millis(20)).unwrap();
            let next = packet(sequence + 1, timestamp + 24_000);
            let timely = origin + Duration::from_millis(u64::from(step) * 1_000 + 500);
            buffer.push(next, timely);
            buffer
                .pop(timely + Duration::from_millis(buffer.target_ms()))
                .unwrap();
        }
        assert_eq!(buffer.target_ms(), 200);
        assert_eq!(buffer.stats.underflows, 20);
    }

    #[test]
    fn clean_network_keeps_the_forty_five_millisecond_floor() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        let mut delivered = 0;
        for tick in 0..=1050_u64 {
            let now = origin + Duration::from_millis(tick);
            if tick <= 1000 && tick % 5 == 0 {
                buffer.push(packet((tick / 5) as u16, tick as u32 * 48), now);
            }
            while let Some(packet) = buffer.pop(now) {
                assert_eq!(tick, u64::from(packet.header.timestamp) / 48 + 45);
                delivered += 1;
            }
            assert_eq!(buffer.target_ms(), 45);
        }
        assert_eq!(delivered, 201);
        assert_eq!(buffer.stats.underflows, 0);
        assert_eq!(buffer.len(), 0);
    }

    /// Plays 5 ms packets (`timestamp = tick * 48` at 48 kHz) with a pop every millisecond. A
    /// packet sent during a pause arrives when the pause ends. Returns each delivery as
    /// `(sequence, arrival tick, delivery tick)`.
    fn play_with_pauses(
        buffer: &mut AudioJitterBuffer,
        ticks: u64,
        pauses: &[(u64, u64)],
        mut on_tick: impl FnMut(u64, &mut AudioJitterBuffer),
    ) -> Vec<(u16, u64, u64)> {
        let origin = Instant::now();
        let mut held = VecDeque::new();
        let mut delivered = Vec::new();
        for tick in 0..=ticks {
            let now = origin + Duration::from_millis(tick);
            if tick % 5 == 0 {
                held.push_back(tick);
            }
            let paused = pauses
                .iter()
                .any(|&(start, length)| tick >= start && tick < start + length);
            if !paused {
                while let Some(sent) = held.pop_front() {
                    let mut frame = packet((sent / 5) as u16, (sent * 48) as u32);
                    frame.received_at_us = tick;
                    buffer.push(frame, now);
                }
            }
            while let Some(frame) = buffer.pop(now) {
                delivered.push((frame.header.sequence_number, frame.received_at_us, tick));
            }
            on_tick(tick, buffer);
        }
        delivered
    }

    #[test]
    fn clean_traffic_after_late_bursts_lowers_the_target_back_toward_the_floor() {
        let mut buffer = AudioJitterBuffer::new(48_000);
        // Each pause is 15 ms longer than the target it meets: 45, 65, 85, 105, 125 ms.
        let pauses: Vec<_> = (0..5).map(|n| (1_000 + n * 1_000, 60 + n * 20)).collect();
        let mut target_after_pauses = None;
        let delivered = play_with_pauses(&mut buffer, 66_000, &pauses, |tick, buffer| {
            if tick == 5_500 {
                target_after_pauses = Some(buffer.target_ms());
            }
        });
        assert_eq!(target_after_pauses, Some(145));
        assert_eq!(buffer.stats.underflows, 5);
        assert!(buffer.target_ms() <= 50, "target={}", buffer.target_ms());
        assert_eq!(delivered.len() + buffer.len(), 66_000 / 5 + 1);
        for &(sequence, arrival, delivery) in delivered.iter().rev().take(200) {
            assert!(
                delivery - arrival <= 50,
                "sequence {sequence} waited {} ms",
                delivery - arrival
            );
        }
    }

    #[test]
    fn one_long_pause_does_not_delay_the_rest_of_the_stream() {
        for pause_ms in [100, 300] {
            let mut buffer = AudioJitterBuffer::new(48_000);
            let delivered = play_with_pauses(&mut buffer, 40_000, &[(1_000, pause_ms)], |_, _| {});
            assert!(buffer.stats.playout_resyncs > 0);
            for &(sequence, arrival, delivery) in delivered.iter().rev().take(200) {
                assert!(
                    delivery - arrival <= INITIAL_TARGET_MS + 5,
                    "pause={pause_ms} sequence {sequence} waited {} ms",
                    delivery - arrival
                );
            }
        }
    }

    #[test]
    fn a_large_surplus_drains_in_steps_rather_than_all_at_once() {
        let mut buffer = AudioJitterBuffer::new(48_000);
        // Eight pauses push the target to the 200 ms ceiling.
        let pauses: Vec<_> = (0..8).map(|n| (1_000 + n * 1_000, 60 + n * 20)).collect();
        let mut last_target: Option<u64> = None;
        let mut largest_drop = 0u64;
        play_with_pauses(&mut buffer, 40_000, &pauses, |_, buffer| {
            let target = buffer.target_ms();
            if let Some(last) = last_target {
                largest_drop = largest_drop.max(last.saturating_sub(target));
            }
            last_target = Some(target);
        });
        assert!(buffer.target_ms() <= 50, "target={}", buffer.target_ms());
        assert!(
            largest_drop <= MAX_DECREASE_PER_WINDOW_MS,
            "largest drop {largest_drop} ms"
        );
    }

    #[test]
    fn repeated_pauses_keep_the_cushion_they_need() {
        for (period_ms, pause_ms) in [(2_000, 100), (2_000, 110), (4_000, 110)] {
            let mut buffer = AudioJitterBuffer::new(48_000);
            let pauses: Vec<_> = (1..60_000 / period_ms)
                .map(|n| (n * period_ms, pause_ms))
                .collect();
            let mut settled_underflows = None;
            let delivered = play_with_pauses(&mut buffer, 60_000, &pauses, |tick, buffer| {
                if tick == 30_000 {
                    settled_underflows = Some(buffer.stats.underflows);
                }
            });
            let stats = &buffer.stats;
            assert!(
                stats.underflows <= 4,
                "period={period_ms} pause={pause_ms} stats={stats:?}"
            );
            assert_eq!(
                settled_underflows,
                Some(stats.underflows),
                "period={period_ms} pause={pause_ms} stats={stats:?}"
            );
            let cushion = delivered
                .iter()
                .rev()
                .take(1_000)
                .map(|&(_, arrival, delivery)| delivery - arrival)
                .max();
            assert!(
                cushion >= Some(pause_ms),
                "period={period_ms} pause={pause_ms} cushion={cushion:?}"
            );
        }
    }

    #[test]
    fn lowering_the_target_releases_queued_packets_in_order_without_a_gap() {
        let mut buffer = AudioJitterBuffer::new(48_000);
        // Queue depth left by the previous tick, for each decrease.
        let mut queued_at_decreases = Vec::new();
        let mut queued = 0;
        let delivered = play_with_pauses(&mut buffer, 10_000, &[], |tick, buffer| {
            if tick == 0 {
                buffer.target_ms = 145;
            }
            if buffer.stats.target_decreases > queued_at_decreases.len() as u64 {
                queued_at_decreases.push(queued);
            }
            queued = buffer.len();
        });
        assert!(
            queued_at_decreases.iter().any(|&queued| queued >= 20),
            "queued={queued_at_decreases:?} stats={:?}",
            buffer.stats
        );
        assert_eq!(buffer.target_ms(), INITIAL_TARGET_MS);
        assert_eq!(delivered.len() + buffer.len(), 10_000 / 5 + 1);
        for (index, pair) in delivered.windows(2).enumerate() {
            let ((previous, _, previous_delivery), (sequence, _, delivery)) = (pair[0], pair[1]);
            assert_eq!(sequence, previous.wrapping_add(1), "delivery {index}");
            assert!(delivery >= previous_delivery && delivery - previous_delivery <= 5);
        }
        assert_eq!(buffer.stats.underflows, 0);
        assert_eq!(buffer.stats.stale, 0);
        assert_eq!(buffer.stats.overflow, 0);
    }

    #[test]
    fn isolated_late_packet_raises_the_target_without_reanchoring_playout() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        let mut delivered = Vec::new();
        for index in 0..40_u64 {
            // Steady 5 ms arrivals until one packet is delayed 60 ms and the
            // stream keeps that shift, so only the delayed packet is late.
            let now = origin + Duration::from_millis(index * 5 + u64::from(index >= 13) * 60);
            buffer.push(packet(index as u16, (index * 240) as u32), now);
            if index < 13 {
                assert_eq!(buffer.target_ms(), 45);
            }
            while let Some(frame) = buffer.pop(now) {
                delivered.push(frame.header.sequence_number);
            }
        }
        let end = origin + Duration::from_millis(39 * 5 + 60 + buffer.target_ms());
        while let Some(frame) = buffer.pop(end) {
            delivered.push(frame.header.sequence_number);
        }
        assert_eq!(
            delivered,
            (0..40_u64).map(|index| index as u16).collect::<Vec<_>>()
        );
        assert_eq!(buffer.target_ms(), 65);
        assert_eq!(buffer.anchor, Some((42, 0, origin)));
        assert_eq!(buffer.stats.underflows, 1);
        assert_eq!(buffer.stats.playout_resyncs, 0);
    }

    #[test]
    fn full_timestamp_span_bursts_preserve_the_anchor_at_floor_and_ceiling() {
        let origin = Instant::now();
        for target_ms in [45, 200] {
            let mut buffer = AudioJitterBuffer::new(48_000);
            buffer.push(packet(0, 0), origin);
            buffer.target_ms = target_ms;
            for sequence in (1..=40).rev() {
                buffer.push(packet(sequence, u32::from(sequence) * 240), origin);
            }
            assert_eq!(buffer.anchor, Some((42, 0, origin)));
            assert_eq!(buffer.len(), 41);
            assert_eq!(buffer.stats.overflow, 0);
            assert_eq!(buffer.stats.underflows, 0);
            for sequence in 0..=40 {
                let deadline = origin + Duration::from_millis(target_ms + u64::from(sequence) * 5);
                assert!(buffer.pop(deadline - Duration::from_micros(1)).is_none());
                let frame = buffer.pop(deadline).unwrap();
                assert_eq!(frame.header.sequence_number, sequence);
                assert_eq!(frame.header.timestamp, u32::from(sequence) * 240);
            }
        }
    }

    #[test]
    fn ceiling_target_preserves_queued_audio_on_a_one_millisecond_early_arrival() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        buffer.push(packet(0, 0), origin);
        buffer.target_ms = 200;
        for tick in 1..=998_u64 {
            let now = origin + Duration::from_millis(tick);
            if tick % 5 == 0 {
                buffer.push(packet((tick / 5) as u16, tick as u32 * 48), now);
            }
            while buffer.pop(now).is_some() {}
        }
        assert_eq!(buffer.len(), 40);
        buffer.push(packet(200, 48_000), origin + Duration::from_millis(999));
        assert_eq!(buffer.anchor, Some((42, 0, origin)));
        assert_eq!(buffer.len(), 41);
        assert_eq!(buffer.stats.overflow, 0);
        assert_eq!(buffer.stats.underflows, 0);
        assert_eq!(
            buffer
                .pop(origin + Duration::from_millis(1000))
                .unwrap()
                .header
                .sequence_number,
            160
        );
    }

    #[test]
    fn media_time_jumps_beyond_the_span_limit_still_reanchor() {
        let origin = Instant::now();
        for target_ms in [45, 200] {
            let mut buffer = AudioJitterBuffer::new(48_000);
            buffer.push(packet(0, 0), origin);
            buffer.target_ms = target_ms;
            buffer.push(packet(1, 2400), origin);
            buffer.push(packet(2, 201 * 48), origin);
            assert_eq!(buffer.anchor, Some((42, 201 * 48, origin)));
            assert_eq!(buffer.len(), 1);
            assert_eq!(buffer.stats.overflow, 2);
            let deadline = origin + Duration::from_millis(target_ms);
            assert!(buffer.pop(deadline - Duration::from_micros(1)).is_none());
            let frame = buffer.pop(deadline).unwrap();
            assert_eq!(frame.header.sequence_number, 2);
            assert_eq!(frame.header.timestamp, 201 * 48);
        }
    }

    #[test]
    fn clock_drift_keeps_playout_moving_across_targets_packet_sizes_and_timestamp_wrap() {
        let origin = Instant::now();
        let start_timestamp = u32::MAX - 47_999;
        for target_ms in [45, 165, 200] {
            for packet_us in [2_500_u64, 5_000] {
                for clock_ratio in [9_999_u64, 10_001] {
                    let mut buffer = AudioJitterBuffer::new(48_000);
                    let mut last_delivery = None;
                    let mut delivered = 0;
                    for index in 0..600_000_000 / packet_us {
                        let media_us = index * packet_us;
                        let now = origin + Duration::from_micros(media_us * clock_ratio / 10_000);
                        let timestamp =
                            start_timestamp.wrapping_add((media_us * 48_000 / 1_000_000) as u32);
                        let mut frame = packet(index as u16, timestamp);
                        frame.received_at_us = media_us;
                        buffer.push(frame, now);
                        if index == 0 {
                            buffer.target_ms = target_ms;
                        }
                        while let Some(frame) = buffer.pop(now) {
                            let media_us = frame.received_at_us;
                            assert_eq!(frame.header.sequence_number, (media_us / packet_us) as u16);
                            assert_eq!(
                                frame.header.timestamp,
                                start_timestamp
                                    .wrapping_add((media_us * 48_000 / 1_000_000) as u32)
                            );
                            assert_eq!(&*frame.payload, &[frame.header.sequence_number as u8]);
                            last_delivery = Some(now);
                            delivered += 1;
                        }
                        if let Some(last) = last_delivery {
                            assert!(
                                now.duration_since(last)
                                    <= Duration::from_millis(MAX_TARGET_MS + 5),
                                "playout stalled: target={target_ms} packet_us={packet_us} clock_ratio={clock_ratio}"
                            );
                        }
                        assert!(buffer.len() <= MAX_PACKETS);
                    }
                    assert!(
                        delivered > 100_000,
                        "target={target_ms} packet_us={packet_us} clock_ratio={clock_ratio} delivered={delivered} stats={:?}",
                        buffer.stats
                    );
                    assert_eq!(buffer.stats.stale, 0);
                    assert!(buffer.stats.overflow < 100);
                    if target_ms >= 165 {
                        // Clean traffic lowers a raised target instead of filling the span limit.
                        assert!(buffer.stats.target_decreases > 0);
                    }
                }
            }
        }
    }

    #[test]
    fn slow_sender_clock_reanchors_playout_to_rebuild_a_bounded_reserve() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        let mut delivered = Vec::new();
        // 5 ms media increments arrive 5.05 ms apart, so lateness grows by
        // 50 µs per packet until the accumulated drift passes MAX_TARGET_MS.
        for index in 0..4_002_u64 {
            let now = origin + Duration::from_micros(index * 5_050);
            buffer.push(packet(index as u16, (index * 240) as u32), now);
            while let Some(frame) = buffer.pop(now) {
                delivered.push(frame.header.sequence_number);
            }
        }
        assert_eq!(
            delivered,
            (0..4_002_u64).map(|index| index as u16).collect::<Vec<_>>()
        );
        assert_eq!(buffer.target_ms(), MAX_TARGET_MS);
        assert_eq!(buffer.stats.underflows, 9);
        // A fixed anchor would release this packet on arrival; the re-anchor
        // holds it behind the rebuilt reserve instead.
        let now = origin + Duration::from_micros(4_002 * 5_050);
        buffer.push(packet(4_002, (4_002 * 240) as u32), now);
        assert!(buffer.pop(now).is_none());
        // The rebuilt reserve absorbs a 10 ms arrival delay.
        let delayed = now + Duration::from_micros(5_050 + 10_000);
        buffer.push(packet(4_003, (4_003 * 240) as u32), delayed);
        assert!(buffer.pop(delayed).is_none());
        let resumed = now + Duration::from_millis(buffer.target_ms() + 10);
        assert_eq!(buffer.pop(resumed).unwrap().header.sequence_number, 4_002);
        assert_eq!(buffer.pop(resumed).unwrap().header.sequence_number, 4_003);
        assert!(buffer.pop(resumed).is_none());
        assert_eq!(buffer.stats.playout_resyncs, 1);
    }

    #[test]
    fn delivery_pause_after_timestamp_wrap_recovers_bounded_ordered_playout() {
        let origin = Instant::now();
        let start_timestamp = u32::MAX - 47_999;
        let mut buffer = AudioJitterBuffer::new(48_000);
        let mut delivered = Vec::new();
        for index in 0..400_u64 {
            // Steady 5 ms media increments wrap the timestamp at packet 200;
            // packet 250 resumes after a 300 ms delivery pause.
            let now = origin + Duration::from_millis(index * 5 + u64::from(index >= 250) * 300);
            buffer.push(
                packet(
                    index as u16,
                    start_timestamp.wrapping_add((index * 240) as u32),
                ),
                now,
            );
            if index == 251 {
                // The pause leaves the packet late; the re-anchored schedule
                // must hold it behind a rebuilt reserve again.
                assert!(buffer.pop(now).is_none());
            }
            while let Some(frame) = buffer.pop(now) {
                delivered.push((frame.header.sequence_number, frame.header.timestamp));
            }
            assert!(buffer.len() <= MAX_PACKETS);
        }
        assert_eq!(buffer.stats.underflows, 1);
        assert_eq!(buffer.stats.playout_resyncs, 1);
        let end = origin + Duration::from_millis(399 * 5 + 300 + buffer.target_ms());
        while let Some(frame) = buffer.pop(end) {
            delivered.push((frame.header.sequence_number, frame.header.timestamp));
        }
        assert_eq!(
            delivered,
            (0..400_u64)
                .map(|index| {
                    (
                        index as u16,
                        start_timestamp.wrapping_add((index * 240) as u32),
                    )
                })
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn reanchoring_resets_late_burst_so_subsequent_jitter_raises_target() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        buffer.push(packet(0, 0), origin);
        buffer.pop(origin + Duration::from_millis(45)).unwrap();

        let pause_end = origin + Duration::from_millis(305);
        buffer.push(packet(1, 240), pause_end);
        assert_eq!(buffer.stats.underflows, 1);
        assert_eq!(buffer.target_ms(), 65);
        assert_eq!(buffer.stats.playout_resyncs, 0);
        assert_eq!(buffer.pop(pause_end).unwrap().header.sequence_number, 1);

        let resync_at = origin + Duration::from_millis(310);
        buffer.push(packet(2, 480), resync_at);
        assert_eq!(buffer.anchor, Some((42, 480, resync_at)));
        assert_eq!(buffer.stats.playout_resyncs, 1);
        assert!(!buffer.late_burst);

        let jitter_spike = origin + Duration::from_millis(390);
        buffer.push(packet(3, 720), jitter_spike);
        assert_eq!(buffer.stats.underflows, 2);
        assert_eq!(buffer.target_ms(), 85);
        assert_eq!(buffer.stats.playout_resyncs, 1);
        assert_eq!(buffer.anchor, Some((42, 480, resync_at)));

        buffer.push(packet(4, 960), origin + Duration::from_millis(395));
        assert_eq!(buffer.stats.underflows, 2);
        assert_eq!(buffer.stats.playout_resyncs, 1);
        assert!(!buffer.late_burst);
    }

    #[test]
    fn delayed_out_of_order_packets_do_not_reanchor_behind_newer_queued_audio() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        buffer.push(packet(0, 0), origin);
        buffer.pop(origin + Duration::from_millis(45)).unwrap();

        for sequence in 30..=40_u16 {
            let now = origin + Duration::from_millis(150 + u64::from(sequence - 30) * 4);
            buffer.push(packet(sequence, u32::from(sequence) * 240), now);
        }
        assert_eq!(buffer.len(), 11);

        let late_arrival = origin + Duration::from_millis(190);
        buffer.push(packet(1, 240), late_arrival);
        buffer.push(packet(2, 480), late_arrival);
        assert_eq!(buffer.anchor, Some((42, 0, origin)));
        assert_eq!(buffer.stats.underflows, 1);
        assert_eq!(buffer.stats.playout_resyncs, 0);
        assert_eq!(buffer.stats.overflow, 0);
        assert_eq!(buffer.pop(late_arrival).unwrap().header.sequence_number, 1);
        assert_eq!(buffer.pop(late_arrival).unwrap().header.sequence_number, 2);
        assert!(buffer.pop(late_arrival).is_none());

        buffer.push(packet(45, 45 * 240), origin + Duration::from_millis(200));
        assert_eq!(buffer.stats.overflow, 0);
        assert_eq!(buffer.stats.playout_resyncs, 0);
        assert_eq!(buffer.anchor, Some((42, 0, origin)));

        assert!(buffer.pop(origin + Duration::from_millis(214)).is_none());
        assert_eq!(
            buffer
                .pop(origin + Duration::from_millis(215))
                .unwrap()
                .header
                .sequence_number,
            30
        );
    }

    #[test]
    fn raising_target_with_early_arrivals_does_not_starve_playout() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        let mut last_delivery = None;
        let mut delivered = 0;
        for tick in 0..=10_000_u64 {
            let now = origin + Duration::from_millis(tick);
            if tick % 5 == 0 {
                let timestamp = if tick == 0 { 0 } else { (tick + 50) * 48 };
                buffer.push(packet((tick / 5) as u16, timestamp as u32), now);
                if tick == 0 {
                    buffer.target_ms = 145;
                }
            }
            // Raised before the first slack window can lower the target again.
            if tick == 500 {
                buffer.target_ms += UNDERFLOW_INCREASE_MS;
            }
            while buffer.pop(now).is_some() {
                last_delivery = Some(now);
                delivered += 1;
            }
            if let Some(last) = last_delivery {
                assert!(now.duration_since(last) <= Duration::from_millis(MAX_TARGET_MS + 5));
            }
        }
        assert!(delivered > 1_900);
        assert_eq!(buffer.stats.underflows, 0);
        assert_eq!(buffer.stats.playout_resyncs, 1);
    }

    #[test]
    fn packet_count_timestamp_span_and_payload_size_are_bounded() {
        let origin = Instant::now();
        let mut buffer = AudioJitterBuffer::new(48_000);
        for sequence in 0..200 {
            buffer.push(packet(sequence, u32::from(sequence) * 120), origin);
            assert!(buffer.len() <= MAX_PACKETS);
        }
        assert!(buffer.stats.overflow > 0);
        buffer.push(packet(200, 48_000), origin);
        assert_eq!(buffer.len(), 1);
        let mut invalid = packet(201, 48_120);
        invalid.payload = Arc::from(vec![0; MAX_PAYLOAD_BYTES + 1]);
        buffer.push(invalid, origin);
        assert_eq!(buffer.stats.invalid, 1);
    }
}
