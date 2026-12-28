//! Where a file's video ends, beyond which no silence is made for its audio's times.

use pieria_core::{Error, Limits};
use pieria_probe::{Container, Details, Report};
use pieria_remux::{File, cut_short};

use crate::transcode::reading::Read;
use crate::{Failure, failure};

/// How much longer than the video its audio may be: a file's audio rarely ends with its last
/// picture.
const LONGER_NS: i64 = 1_000_000_000;

/// Where the video of `source` ends, or the file without one, in nanoseconds on its timeline,
/// with [`LONGER_NS`] to spare; none where the file doesn't say.
pub(super) fn of(source: &std::fs::File) -> Result<Option<i64>, Failure> {
    let limits = Limits::default();
    let report = pieria_probe::probe(source, &limits).map_err(failure)?;
    let videos = report
        .streams
        .iter()
        .filter(|s| matches!(s.details, Details::Video(_)));
    let end = match report.container {
        Container::MpegTs | Container::MpegPs => {
            let read = Read::open(source, &report.container, &limits)?;
            let ends = videos.filter_map(|s| {
                let from = match read.file() {
                    File::Ts(ts) => pieria_remux::transport_time(ts, s.id)?,
                    File::Ps(ps) => pieria_remux::program_time(ps, s.id)?,
                    _ => return None,
                };
                let from = super::super::video::nanoseconds(from, (1, 90_000));
                from.checked_add(i64::try_from(s.duration_ns?).ok()?)
            });
            ends.max().or_else(|| whole(&report))
        }
        // Their lengths count from the timeline's start.
        _ => {
            let ends = videos.filter_map(|s| i64::try_from(s.duration_ns?).ok());
            ends.max().or_else(|| whole(&report))
        }
    };
    Ok(end.map(|end| end.saturating_add(LONGER_NS)))
}

/// How reading the audio of `source` `ended`: a file cut short is heard to its end, and fails
/// where it's to be `whole`.
pub(super) fn or_cut<T>(
    source: &std::fs::File,
    ended: Result<T, Error>,
    whole: bool,
) -> Result<(), Failure> {
    let ended = ended.map(drop);
    if !whole && matches!(ended, Err(Error::Truncated { .. })) {
        let limits = Limits::default();
        let report = pieria_probe::probe(source, &limits).map_err(failure)?;
        let read = Read::open(source, &report.container, &limits)?;
        if cut_short(source, &read.file(), &ended, &limits).is_some() {
            return Ok(());
        }
    }
    ended.map_err(failure)
}

fn whole(report: &Report) -> Option<i64> {
    let lasts = i64::try_from(report.duration_ns?).ok()?;
    lasts.checked_add(report.start_ns.unwrap_or(0).max(0))
}
