//! Reading a text subtitle stream out of a Matroska or MP4 file, by its place in the probe's
//! report, as `keyframes` picks a video stream.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Container, Details, Subtitle};
use pieria_subs::Subtitles;

use crate::{Failure, failure};

/// The subtitle stream at `stream` in the file's report, or its first subtitle stream, and
/// whether it's ASS or SSA.
pub(crate) fn read<S: Source + ?Sized>(
    file: &S,
    stream: Option<usize>,
    limits: &Limits,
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
    // Times count from the file's start, as ffmpeg gives them and as Melete plays the file.
    let start = report.start_ns.unwrap_or(0);
    match report.container {
        Container::Matroska | Container::WebM => matroska(file, chosen.id, start, limits),
        Container::Mp4 | Container::QuickTime => mp4(file, chosen.id, start, limits),
        Container::MpegTs => Err(Error::Unsupported {
            at: 0,
            what: "text subtitles in a transport stream",
        }),
        Container::Ogg => Err(Error::Unsupported {
            at: 0,
            what: "text subtitles in an Ogg file",
        }),
        Container::Avi => Err(Error::Unsupported {
            at: 0,
            what: "text subtitles in an AVI file",
        }),
    }
    .map_err(failure)
}

fn matroska<S: Source + ?Sized>(
    file: &S,
    number: u64,
    start: i64,
    limits: &Limits,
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
    let default = track
        .default_duration_ns
        .and_then(|d| i64::try_from(d).ok())
        .unwrap_or(0);
    let mut frames = Vec::new();
    pieria_mkv::each_frame(file, &mkv, &[number], None, limits, |frame| {
        let duration = frame
            .duration
            .and_then(|d| i64::try_from(d).ok())
            .map_or(default, ns);
        frames.push((
            ns(frame.timestamp).saturating_sub(start),
            duration,
            frame.data,
        ));
        Ok(ControlFlow::Continue(()))
    })?;
    let blocks = frames
        .iter()
        .map(|(start_ns, duration_ns, data)| pieria_subs::Block {
            start_ns: *start_ns,
            duration_ns: *duration_ns,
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
    let timescale = i128::from(track.timescale.max(1));
    let ns = |ticks: i128| i64::try_from(ticks * 1_000_000_000 / timescale).unwrap_or(i64::MAX);
    let mut samples = Vec::new();
    pieria_mp4::each_sample(file, &movie, &[track.id], None, limits, |s| {
        let at = ns(i128::from(s.sample.presentation_time)).saturating_sub(start);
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
