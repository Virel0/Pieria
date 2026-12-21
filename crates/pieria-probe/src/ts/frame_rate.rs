//! A transport stream video stream's average frame rate, from its codec's timing and its
//! packets' (`docs/observations/frame-rates.md`).

use pieria_ts::Payload;

use super::{CLOCK, packet_duration};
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
    own: &[&Payload],
) -> Option<(u64, u64)> {
    let wide = crate::rates::WIDE;
    let from_codec = facts
        .frame_rate
        .and_then(|(n, d)| crate::rates::nearest(n.into(), d.into(), wide));
    let from_packets =
        packet_duration(own).and_then(|d| crate::rates::nearest(CLOCK.into(), d.into(), wide));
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
