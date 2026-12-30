//! The video streams of transport and program streams, and when they start.

use pieria_ts::TransportStream;
use pieria_ts::ps::ProgramStream;

use super::{Codec, TS_TYPES, scaled_ns};
use crate::Failure;

/// A transport stream's video stream `id`: its PID and first presentation time in 90 kHz
/// ticks. Refused (status 4): a stream of another type than MPEG-2, H.264 or H.265 video.
pub(super) fn ts_video(ts: &TransportStream, id: u64) -> Result<(u16, u64), Failure> {
    let pid = u16::try_from(id).map_err(|_| Failure::new(5, "a PID out of range"))?;
    let first = ts
        .programs
        .iter()
        .flat_map(|p| &p.streams)
        .find(|s| s.pid == pid && TS_TYPES.iter().any(|t| t.0 == s.stream_type))
        .ok_or(Failure::new(
            4,
            "stills come from MPEG-1, MPEG-2, H.264 and H.265 in a transport stream",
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
