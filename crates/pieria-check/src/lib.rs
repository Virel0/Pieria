//! One bounded look at a media file, for a host that wants to know what a finished download holds
//! before copying it from the machine it is on: its tracks, from its header; whether its sound is
//! silent, damaged, in there twice or made from a lossy source, from a few seconds at a few places;
//! and whether its subtitles run through the film, from its index and a few of their lines.
//!
//! [`check`] reads any [`Source`], and no more of it, nor for longer, than [`Options`] say. Its
//! [`Report`] is evidence, without a verdict; what it couldn't tell it says, and why.
//! `docs/decisions/check-source.md` has the report field by field, and what its numbers rest on.

#![forbid(unsafe_code)]

mod bounded;
mod clock;
mod cover;
mod likeness;
mod listen;
mod passage;
mod places;
mod report;
pub mod scan;
mod shelf;
mod sound;
mod spectrum;
mod subtitles;
mod whole;

use std::time::{Duration, Instant};

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Container, Details};

pub use report::{
    AudioTrack, Counted, Finds, NotTold, Pair, Passage, Reason, Report, SCHEMA, SubtitleTrack,
};

use bounded::{Bounded, Stop};
use clock::Clock;
use places::{Ends, Places};
use subtitles::Index;

/// How much a check may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// The most bytes it may read from the source, those read and never used included.
    pub max_bytes: u64,
    /// How long it may take. It ends within a moment of this, but for a read that the source
    /// itself doesn't return from, which is the host's to end.
    pub max_time: Duration,
}

impl Default for Options {
    /// 64 MiB and a minute.
    fn default() -> Self {
        Self {
            max_bytes: 64 * 1024 * 1024,
            max_time: Duration::from_secs(60),
        }
    }
}

/// The most audio tracks heard, and attachments and subtitle tracks are as the probe lists them.
const MOST_TRACKS: usize = 32;

/// Checks the file in `source`. Fails as [`pieria_probe::probe`] does for a file it can't describe,
/// and with [`Error::Read`] if the source itself fails; running out of bytes or time is no
/// failure.
pub fn check<S: Source + Sync + ?Sized>(
    source: &S,
    options: &Options,
    limits: &Limits,
) -> Result<Report, Error> {
    let began = Instant::now();
    let bounded = Bounded::new(source, options.max_bytes, options.max_time, began);
    let mut report = Report {
        schema: SCHEMA,
        file: None,
        fonts: Vec::new(),
        audio: Vec::new(),
        alike: Vec::new(),
        subtitles: Vec::new(),
        not_told: Vec::new(),
        max_bytes: options.max_bytes,
        max_ms: u64::try_from(options.max_time.as_millis()).unwrap_or(u64::MAX),
        bytes_read: 0,
        reads: 0,
        elapsed_ms: 0,
    };
    bounded.allow(options.max_bytes / 2);
    let described = describe(&bounded, limits);
    match described {
        Ok(file) => {
            let told = tracks(&bounded, &file, &mut report, limits);
            // Its own failure is given below.
            if !matches!(bounded.stopped(), Some(Stop::Source(..))) {
                told?;
            }
            report.file = Some(file);
        }
        Err(e) => {
            let reason = match bounded.stopped() {
                Some(Stop::Bytes) => Reason::Bytes,
                Some(Stop::Time) => Reason::Time,
                Some(Stop::Source(at, kind)) => return Err(Error::Read { at, kind }),
                None => return Err(e),
            };
            report.not_told.push(NotTold {
                finding: Finds::File,
                streams: Vec::new(),
                reason,
            });
        }
    }
    if let Some(Stop::Source(at, kind)) = bounded.stopped() {
        return Err(Error::Read { at, kind });
    }
    (report.bytes_read, report.reads) = bounded.count();
    report.elapsed_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

/// The probe's report, for a transport stream from its two ends.
fn describe<S: Source + ?Sized>(
    source: &Bounded<'_, S>,
    limits: &Limits,
) -> Result<pieria_probe::Report, Error> {
    let mut start = [0; 5];
    pieria_core::read_exact_at(source, 0, &mut start).or_else(|e| match e {
        Error::Truncated { .. } => Ok(()),
        e => Err(e),
    })?;
    // A sync byte first, or after an arrival time (`.m2ts`).
    let is_ts = start.first() == Some(&0x47) || start.last() == Some(&0x47);
    if let Some(ends) = is_ts.then(|| Ends::of(source)).flatten()
        && let Ok(mut report) = pieria_probe::probe(&ends, limits)
        && report.container == Container::MpegTs
    {
        // Worked out from the two ends' size.
        let size = source.size().unwrap_or(0);
        report.bit_rate = report
            .duration_ns
            .filter(|&d| d > 0)
            .and_then(|d| u64::try_from(u128::from(size) * 8 * 1_000_000_000 / u128::from(d)).ok());
        return Ok(report);
    }
    pieria_probe::probe(source, limits)
}

/// What a part of the file's index reads as, if it's there to be read; if it can't be, why not goes
/// in `lost`. Fails only as the source does.
fn kept<S: Source + ?Sized, T>(
    source: &Bounded<'_, S>,
    read: Option<Result<T, Error>>,
    lost: &mut Option<Reason>,
) -> Result<Option<T>, Error> {
    match read.transpose() {
        Ok(read) => Ok(read),
        Err(e) => {
            lost.get_or_insert(listen::source_failed(source.stopped(), e)?);
            Ok(None)
        }
    }
}

/// Checks the tracks of the file `file` describes.
fn tracks<S: Source + Sync + ?Sized>(
    source: &Bounded<'_, S>,
    file: &pieria_probe::Report,
    report: &mut Report,
    limits: &Limits,
) -> Result<(), Error> {
    let attached = file.attachments.iter().enumerate();
    let fonts = pieria_subs::fonts::fonts(
        attached.map(|(i, a)| (i, a.name.as_str(), a.media_type.as_str(), a.size)),
    );
    report.fonts = fonts.iter().map(|f| f.index).collect();

    source.allow(source.left() / 2);
    let is_mkv = matches!(file.container, Container::Matroska | Container::WebM);
    let is_mp4 = matches!(file.container, Container::Mp4 | Container::QuickTime);
    let mut lost = None;
    let mkv = is_mkv.then(|| pieria_mkv::read(source, limits));
    let mkv = kept(source, mkv, &mut lost)?;
    let cues = mkv
        .as_ref()
        .map(|mkv| pieria_mkv::read_cues(source, mkv, limits));
    let cues = kept(source, cues, &mut lost)?.unwrap_or_default();
    let movie = is_mp4.then(|| pieria_mp4::read(source, limits));
    let movie = kept(source, movie, &mut lost)?;
    let lacks = whole::lacks(source, file.container, mkv.as_ref(), movie.as_ref(), limits)?;
    if cues.is_empty() {
        // They may have been where the file no longer goes.
        lost = lost.or(lacks);
    }
    let index = Index {
        mkv: mkv.as_ref().map(|mkv| (mkv, cues.as_slice())),
        movie: movie.as_ref(),
        lost,
    };
    let share = source.left() / 8;
    source.allow(share);
    let mut lines = subtitles::count(source, file, &index, share, limits)?;
    source.allow(share);
    subtitles::look(source, mkv.as_ref(), &mut lines, limits)?;

    let length_ms = Clock::of(file).length_ms();
    let spoken = subtitles::spoken(&lines, length_ms);
    let tables = movie.as_ref().is_some_and(|m| !m.fragmented);
    let mut places = Places::new(
        file,
        source.size(),
        index.mkv,
        tables,
        spoken.as_ref(),
        lost,
    );
    places.lacks = lacks;
    let audio: Vec<&pieria_probe::Stream> = file
        .streams
        .iter()
        .filter(|s| matches!(s.details, Details::Audio(_)))
        .collect();
    let heard: Vec<usize> = audio.iter().map(|s| s.index).take(MOST_TRACKS).collect();
    let mut tracks = listen::listen(source, &heard, &places, limits, |place| {
        subtitles::pass(source, file, mkv.as_ref(), place, &mut lines, limits)
    })?;
    sound::judge(source, file, &mut tracks, spoken.as_ref(), report);
    for stream in audio.iter().skip(MOST_TRACKS) {
        for finding in [Finds::Silent, Finds::Damaged, Finds::CutOff, Finds::Same] {
            report.not_told.push(NotTold {
                finding,
                streams: vec![stream.index],
                reason: Reason::TooMany,
            });
        }
    }
    for (track, why) in subtitles::judge(&lines, length_ms) {
        for (finding, reason) in [Finds::AfterStart, Finds::Dialogue].into_iter().zip(why) {
            report.not_told.extend(reason.map(|reason| NotTold {
                finding,
                streams: vec![track.stream],
                reason,
            }));
        }
        report.subtitles.push(track);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
