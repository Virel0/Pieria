//! `pieria remux` without `--video`: one audio stream copied alone into MPEG-TS segments, as
//! ffmpeg's HLS muxer copies audio with no video (`docs/decisions/ts-audio-only.md`). Segment n
//! starts at the first frame shown at or after the n-th start; a copy from a later segment
//! reads the file from its start and drops the frames before that segment's, so its segments
//! hold the same frames as a copy from the start. A start that no frame is shown at or after
//! before the next start fails the copy (status 5), as its segment would be missing. Each
//! segment is written as its bytes gather, under a temporary name renamed once it's whole, and
//! the list gives each one's length as ffmpeg's does. The copy runs on one thread: `--threads`
//! changes nothing, and the Dolby Vision options are refused (status 2).

use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_probe::Stream;
use pieria_probe::{Details, Report};
use pieria_remux::{AudioTs, Ended, File, Step, each_audio_packet};

use super::output::{Output, rescale_ns_back, seconds, write_failure};
use super::{Options, unsupported};
use crate::cut::Cut;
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
    let stream = chosen(o, report)?;
    let offset_ns = o.offset_ms.saturating_mul(1_000_000);
    let mut ts =
        AudioTs::new(file, stream.id, stream, &o.starts, o.from, offset_ns).map_err(failure)?;
    crate::locked::create_dir_all(&o.dir).map_err(|e| write_failure(&e))?;
    let mut out = Output::new(&o.dir, o.from, &o.starts, CLOCK, false);
    let mut failed: Option<Failure> = None;
    let ended = each_audio_packet(source, file, stream.id, limits, |packet| {
        let written = match ts.push(&packet) {
            Ok(step) => write(&mut out, &step),
            Err(e) => Err(failure(e)),
        };
        pieria_core::buffers::give(packet.data);
        Ok(match written {
            Ok(()) => ControlFlow::Continue(()),
            Err(f) => {
                failed = Some(f);
                ControlFlow::Break(())
            }
        })
    });
    let cut = Cut::default();
    cut.ends(source, file, ended, limits).map_err(failure)?;
    if let Some(f) = failed {
        return Err(f);
    }
    let last = match cut.at() {
        Some(_) => ts.finish_cut(),
        None => ts.finish(),
    };
    let last = last.map_err(failure)?;
    out.end_last(last.segment, last.bytes, length(&last))?;
    out.finish()?;
    cut.tell(source, file, limits);
    Ok(())
}

/// The audio stream `o` names, refused when it isn't one or the options don't fit a copy of
/// audio alone.
fn chosen<'r>(o: &Options, report: &'r Report) -> Result<&'r Stream, Failure> {
    let stream = o
        .audio
        .and_then(|i| report.streams.get(i))
        .ok_or_else(|| Failure::new(2, "--audio names a stream the file doesn't have"))?;
    if !matches!(stream.details, Details::Audio(_)) {
        return Err(Failure::new(2, "--audio names a stream that isn't audio"));
    }
    if o.dolby_vision {
        return Err(Failure::new(2, "--dolby-vision without --video"));
    }
    if o.fmp4 == Some(true) {
        return Err(unsupported("copying audio alone into fMP4"));
    }
    Ok(stream)
}

/// Writes what a frame gave back: the end of the segment it finished, then bytes for the one
/// now open.
fn write(out: &mut Output<'_>, step: &Step<'_>) -> Result<(), Failure> {
    if let Some(ended) = &step.ended {
        end(out, ended)?;
    }
    if let Some((segment, bytes)) = step.bytes {
        out.append(segment, bytes)?;
    }
    Ok(())
}

fn end(out: &mut Output<'_>, ended: &Ended<'_>) -> Result<(), Failure> {
    out.end(ended.segment, ended.bytes, length(ended))
}

/// How long an ended segment is, in seconds.
fn length(ended: &Ended<'_>) -> f64 {
    seconds(rescale_ns_back(ended.length, CLOCK))
}
