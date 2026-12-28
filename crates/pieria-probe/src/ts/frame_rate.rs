//! A transport stream video stream's average frame rate, from its codec's timing and its
//! packets' (`docs/observations/frame-rates.md`).

use pieria_ts::Payload;

use super::CLOCK;
use crate::{Codec, video};

/// The average frame rate ffprobe gives: the codec's timing, where the presentation times
/// differ from it too (`docs/observations/frame-rates.md`), else the packets'. H.264 that
/// doesn't say its rate is fixed may carry only a clock for variable-rate pictures, as x264
/// writes one, so its timing counts only where the packets keep to its frames or fields;
/// otherwise none is given.
pub(super) fn average_frame_rate(
    codec: &Codec,
    facts: &video::Facts,
    units: &[&[u8]],
    gap: Option<u64>,
) -> Option<(u64, u64)> {
    let wide = crate::rates::WIDE;
    let from_codec = facts
        .frame_rate
        .and_then(|(n, d)| crate::rates::nearest(n.into(), d.into(), wide));
    let from_packets = gap.and_then(|d| crate::rates::nearest(CLOCK.into(), d.into(), wide));
    if *codec == Codec::H264 && !h264_fixed_rate(units) {
        // The packets keep to the codec's frames, or to its fields, as interlaced frames
        // presented a field apart do.
        let agrees = |(n, d): (u64, u64)| {
            from_packets.is_some_and(|(pn, pd)| {
                let (left, right) = (
                    u128::from(pn) * u128::from(d),
                    u128::from(n) * u128::from(pd),
                );
                left == right || left == right * 2
            })
        };
        return from_codec.filter(|r| agrees(*r));
    }
    from_codec.or(from_packets)
}

/// Whether the first H.264 sequence parameter set among `units` says its timing is a fixed
/// frame rate.
fn h264_fixed_rate(units: &[&[u8]]) -> bool {
    units
        .iter()
        .find(|u| u.first().is_some_and(|b| b & 0x1F == 7))
        .and_then(|u| pieria_headers::h264::parse_sps(u).ok())
        .is_some_and(|sps| sps.fixed_frame_rate)
}

/// A 60000/1001 picture lasts 1501.5 ticks. Neither common integer gap
/// reproduces its rate. Keep exact codec timing only where the first
/// pictures agree with it, allowing the last B pictures to arrive later.
pub(super) fn half_tick_rate(
    facts: &video::Facts,
    own: &[&Payload],
    gap: Option<u64>,
) -> Option<(u64, u64)> {
    let (n, d) = facts.frame_rate?;
    if d == 0 || crate::mkv::reduce(n, d) != (60_000, 1001) || !matches!(gap, Some(1501 | 1502)) {
        return None;
    }
    let first = own.first()?.pts?;
    let (mut odd, mut even) = (false, false);
    for packet in own.iter().skip(1) {
        let ticks = packet.pts?.wrapping_sub(first) & super::CLOCK_MASK;
        let index = (2 * ticks + 1501) / 3003;
        if index == 0 || (index * 3003).div_ceil(2) != ticks {
            return None;
        }
        if index.is_multiple_of(2) {
            even = true;
        } else {
            odd = true;
        }
    }
    (odd && even).then_some((60_000, 1001))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ts::{CLOCK_MASK, packet_duration};

    #[test]
    fn half_ticks_require_the_header_and_both_phases_across_a_wrap() {
        let rate = |header, times: &[u64]| {
            let frames: Vec<_> = times
                .iter()
                .map(|time| Payload {
                    pid: 256,
                    offset: 0,
                    pts: Some((CLOCK_MASK - 2000 + time) & CLOCK_MASK),
                    dts: None,
                    data: Vec::new(),
                })
                .collect();
            let own: Vec<_> = frames.iter().collect();
            let facts = video::Facts {
                frame_rate: header,
                ..Default::default()
            };
            half_tick_rate(&facts, &own, packet_duration(&own))
        };
        let header = Some((120000, 2002));
        let reordered = &[0, 4505, 1502, 3003, 9009, 6006];
        assert_eq!(rate(header, reordered), Some((60000, 1001)));
        assert_eq!(rate(None, reordered), None);
        assert_eq!(rate(Some((60, 1)), reordered), None);
        assert_eq!(rate(header, &[0, 1502]), None);
        assert_eq!(rate(header, &[0, 1502, 3004]), None);
        assert_eq!(rate(header, &[0, 1501, 3002]), None);
        assert_eq!(rate(header, &[0, 1502, 3003, 4504]), None);
    }
}
