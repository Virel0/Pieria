//! The video streams of transport and program streams, and when they start.

use pieria_ts::TransportStream;
use pieria_ts::ps::ProgramStream;

use super::{Codec, TS_TYPES, scaled_ns};
use crate::Failure;

/// A transport stream's video stream `id` of `codec`: its PID and first presentation time in
/// 90 kHz ticks. Refused (status 4): a stream of another type than MPEG-2, H.264 or H.265
/// video, unless the probe named it VC-1, which has no stream type of its own to go by
/// (`docs/decisions/vc1-headers.md`).
pub(super) fn ts_video(ts: &TransportStream, codec: Codec, id: u64) -> Result<(u16, u64), Failure> {
    let pid = u16::try_from(id).map_err(|_| Failure::new(5, "a PID out of range"))?;
    let typed = |stream_type: u8| TS_TYPES.iter().any(|t| t.0 == stream_type);
    let first = ts
        .programs
        .iter()
        .flat_map(|p| &p.streams)
        .find(|s| s.pid == pid && (codec == Codec::Vc1 || typed(s.stream_type)))
        .ok_or(Failure::new(
            4,
            "stills come from MPEG-1, MPEG-2, H.264, H.265 and VC-1 in a transport stream",
        ))?
        .first_pts
        .unwrap_or(0);
    Ok((pid, first))
}

/// A program stream's video stream `id` of `codec`: its number, and its first presentation time
/// in nanoseconds. Refused (status 4): a codec other than MPEG-1 and MPEG-2.
pub(super) fn ps_video(ps: &ProgramStream, codec: Codec, id: u64) -> Result<(u16, i64), Failure> {
    if codec != Codec::Mpeg2 {
        return Err(Failure::new(
            4,
            "stills come from MPEG-1 and MPEG-2 alone in a program stream",
        ));
    }
    let id = u16::try_from(id).map_err(|_| Failure::new(5, "a stream number out of range"))?;
    let stream = ps.streams.iter().find(|s| s.id == id);
    let first = stream.and_then(|s| s.first_pts).unwrap_or(0);
    Ok((id, scaled_ns(first, (1, 90_000))))
}
