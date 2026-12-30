//! Reading a text subtitle stream out of a Matroska or MP4 file, by its place in the probe's
//! report, as `keyframes` picks a video stream.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Container, Details, Subtitle};
use pieria_subs::Subtitles;

use crate::{Failure, failure};

mod timed_text;

/// For the host, optionally require MP4 text mapped onto the movie's timeline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Timeline {
    Media,
    Movie,
}

/// The subtitle stream at `stream` in the file's report, or its first subtitle stream, and
/// whether it's ASS or SSA.
pub(crate) fn read<S: Source + ?Sized>(
    file: &S,
    stream: Option<usize>,
    limits: &Limits,
) -> Result<(Subtitles, bool), Failure> {
    read_limited(file, stream, limits, usize::MAX, Timeline::Media)
}

/// Read the selected track with a separate budget for holding all its samples.
/// Matroska can expand a short stored block into a long subtitle.
pub(crate) fn read_limited<S: Source + ?Sized>(
    file: &S,
    stream: Option<usize>,
    limits: &Limits,
    budget: usize,
    timeline: Timeline,
) -> Result<(Subtitles, bool), Failure> {
    let report = pieria_probe::probe(file, limits).map_err(failure)?;
    let chosen = match stream {
        Some(index) => report.streams.get(index),
        None => report
            .streams
            .iter()
            .find(|s| matches!(s.details, Details::Subtitle(_))),
    }
    .ok_or(Failure::new(4, "the file has no such subtitle stream"))?;
    if !matches!(chosen.details, Details::Subtitle(Subtitle { text: true })) {
        return Err(Failure::new(4, "the stream isn't text subtitles"));
    }
    if timeline == Timeline::Movie
        && (report.container != Container::Mp4 || report.start_ns != Some(0))
    {
        return Err(Failure::new(4, "expected an MP4 movie starting at zero"));
    }
    // Times count from the file's start, as ffmpeg gives them and as Melete plays the file.
    let start = report.start_ns.unwrap_or(0);
    match report.container {
        Container::Matroska | Container::WebM => matroska(file, chosen.id, start, limits, budget),
        Container::Mp4 | Container::QuickTime => {
            mp4(file, chosen.id, start, limits, budget, timeline)
        }
        Container::MpegTs => Err(Error::Unsupported {
            at: 0,
            what: "text subtitles in a transport stream",
        }),
        Container::MpegPs => Err(Error::Unsupported {
            at: 0,
            what: "text subtitles in a program stream",
        }),
        Container::Ogg => Err(Error::Unsupported {
            at: 0,
            what: "text subtitles in an Ogg file",
        }),
        Container::Avi => Err(Error::Unsupported {
            at: 0,
            what: "text subtitles in an AVI file",
        }),
        Container::Asf => Err(Error::Unsupported {
            at: 0,
            what: "text subtitles in an ASF file",
        }),
        Container::Flac
        | Container::Wave
        | Container::Aiff
        | Container::WavPack
        | Container::Ape
        | Container::Musepack
        | Container::Mp3
        | Container::Adts
        | Container::Ac3
        | Container::Eac3
        | Container::Dts
        | Container::TrueHd => Err(Error::Unsupported {
            at: 0,
            what: "text subtitles in a file of one audio stream",
        }),
    }
    .map_err(failure)
}

/// Charge the entry as well as its payload so empty samples cannot bypass the cap.
fn charge<T>(budget: &mut usize, _: &[T], bytes: usize) -> Result<(), Error> {
    *budget = budget
        .checked_sub(std::mem::size_of::<T>())
        .and_then(|left| left.checked_sub(bytes))
        .ok_or(Error::TooLarge {
            at: 0,
            limit: pieria_core::Limit::Allocation,
        })?;
    Ok(())
}

/// The subtitles of the Matroska track numbered `number`, times less `start`, and whether
/// they're ASS or SSA.
fn matroska<S: Source + ?Sized>(
    file: &S,
    number: u64,
    start: i64,
    limits: &Limits,
    mut budget: usize,
) -> Result<(Subtitles, bool), Error> {
    let mkv = pieria_mkv::read(file, limits)?;
    let track = mkv
        .tracks
        .iter()
        .find(|t| t.number == number)
        .ok_or(Error::Invalid {
            at: 0,
            what: "a track the file doesn't have",
        })?;
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(i64::MAX);
    let ns = |ticks: i64| ticks.saturating_mul(scale);
    let mut frames = Vec::new();
    pieria_mkv::each_frame(file, &mkv, &[number], None, limits, |frame| {
        let duration = frame
            .duration
            .map(|d| ns(i64::try_from(d).unwrap_or(i64::MAX)));
        charge(&mut budget, &frames, frame.data.len())?;
        frames.push((
            ns(frame.timestamp).saturating_sub(start),
            duration,
            frame.data,
        ));
        Ok(ControlFlow::Continue(()))
    })?;
    // A block without a BlockDuration lasts as RFC 9559 says, as burning it in takes it.
    let default = track
        .default_duration_ns
        .map(|d| i64::try_from(d).unwrap_or(i64::MAX));
    let times: Vec<(i64, Option<i64>)> = frames.iter().map(|(at, d, _)| (*at, *d)).collect();
    let end = mkv
        .info
        .duration_ns
        .map(|d| i64::try_from(d).unwrap_or(i64::MAX).saturating_sub(start));
    let durations = pieria_subs::durations(&times, default, end);
    let blocks = frames
        .iter()
        .zip(durations)
        .map(|((start_ns, _, data), duration_ns)| pieria_subs::Block {
            start_ns: *start_ns,
            duration_ns,
            data,
        });
    let subtitles =
        pieria_subs::from_matroska(&track.codec_id, &track.codec_private, blocks, limits)?;
    // Of Matroska's text tracks, only ASS and SSA come with a script.
    let ass = subtitles.script.is_some();
    Ok((subtitles, ass))
}

fn mp4<S: Source + ?Sized>(
    file: &S,
    id: u64,
    start: i64,
    limits: &Limits,
    mut budget: usize,
    timeline: Timeline,
) -> Result<(Subtitles, bool), Error> {
    let movie = pieria_mp4::read(file, limits)?;
    let track = movie
        .tracks
        .iter()
        .find(|t| u64::from(t.id) == id)
        .ok_or(Error::Invalid {
            at: 0,
            what: "a track the movie doesn't have",
        })?;
    let entry = track
        .entries
        .first()
        .filter(|e| &e.format.0 == b"tx3g")
        .ok_or(Error::Unsupported {
            at: 0,
            what: "MP4 text subtitles other than 3GPP timed text",
        })?;
    let pieria_mp4::EntryKind::Other { data: description } = &entry.kind else {
        return Err(Error::Unsupported {
            at: 0,
            what: "MP4 text subtitles other than 3GPP timed text",
        });
    };
    let delay = match timeline {
        Timeline::Media => None,
        Timeline::Movie => Some(timed_text::delay(&movie, track)?),
    };
    let timescale = i128::from(track.timescale.max(1));
    let ns = |ticks: i128| i64::try_from(ticks * 1_000_000_000 / timescale).unwrap_or(i64::MAX);
    let mut samples = Vec::new();
    pieria_mp4::each_sample(file, &movie, &[track.id], None, limits, |s| {
        let at = ns(i128::from(s.sample.presentation_time)).saturating_sub(start);
        let at = match delay {
            Some(offset) => timed_text::shift(&s, track, description, at, offset)?,
            None => at,
        };
        charge(&mut budget, &samples, s.data.len())?;
        samples.push((at, ns(i128::from(s.duration)), s.data));
        Ok(ControlFlow::Continue(()))
    })?;
    let samples = samples
        .iter()
        .map(|(start_ns, duration_ns, data)| pieria_subs::Sample {
            start_ns: *start_ns,
            duration_ns: *duration_ns,
            data,
        });
    Ok((pieria_subs::from_tx3g(description, samples, limits)?, false))
}

#[cfg(test)]
mod tests;
