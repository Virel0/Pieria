//! `pieria remux` without `--video`: one audio stream copied alone into MPEG-TS segments, as
//! ffmpeg's HLS muxer copies audio with no video (`docs/decisions/ts-audio-only.md`). Segment n
//! starts at the first frame shown at or after the n-th start; a copy from a later segment
//! reads the file from its start and drops the frames before that segment's, so its segments
//! hold the same frames as a copy from the start. A segment no frame falls in isn't written.
//! The list gives each segment's length from its frames: from its first frame to the next
//! segment's, and for the last, to its last frame's end.

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_probe::{Details, Report};
use pieria_remux::{AudioTs, File, each_audio_packet};

use super::output::{Output, rescale_ns_back, seconds, write_failure};
use super::{Options, unsupported};
use crate::{Failure, failure};

/// The 90 kHz clock segment lengths come in.
const CLOCK: u32 = 90_000;

/// Copies the audio stream `o` names from `file`, read from `source`.
pub(super) fn copy(
    o: &Options,
    source: &std::fs::File,
    file: &File<'_>,
    report: &Report,
    limits: &Limits,
) -> Result<(), Failure> {
    let stream = o
        .audio
        .and_then(|i| report.streams.get(i))
        .ok_or_else(|| Failure::new(2, "--audio names a stream the file doesn't have"))?;
    if !matches!(stream.details, Details::Audio(_)) {
        return Err(Failure::new(2, "--audio names a stream that isn't audio"));
    }
    if o.fmp4 == Some(true) {
        return Err(unsupported("copying audio alone into fMP4"));
    }
    let offset_ns = o.offset_ms.saturating_mul(1_000_000);
    let mut ts =
        AudioTs::new(file, stream.id, stream, &o.starts, o.from, offset_ns).map_err(failure)?;
    std::fs::create_dir_all(&o.dir).map_err(|e| write_failure(&e))?;
    let mut out = Output::new(&o.dir, o.from, &o.starts, CLOCK, false);
    let length = |ticks: i64| seconds(rescale_ns_back(ticks, CLOCK));
    let mut failed: Option<Failure> = None;
    each_audio_packet(source, file, stream.id, limits, |packet| {
        let written = match ts.push(&packet).map_err(failure) {
            Ok(Some(s)) => out.put(s.segment, s.bytes, length(s.length)),
            Ok(None) => Ok(()),
            Err(f) => Err(f),
        };
        pieria_core::buffers::give(packet.data);
        Ok(match written {
            Ok(()) => ControlFlow::Continue(()),
            Err(f) => {
                failed = Some(f);
                ControlFlow::Break(())
            }
        })
    })
    .map_err(failure)?;
    if let Some(f) = failed {
        return Err(f);
    }
    if let Some(s) = ts.finish() {
        out.put(s.segment, s.bytes, length(s.length))?;
    }
    out.finish()
}
