//! Where a file's video ends, beyond which no silence is made for its audio's times.

use std::fs::File;

use pieria_core::Limits;
use pieria_probe::{Container, Details, Report};

use crate::{Failure, failure};

/// How much longer than the video its audio may be: a file's audio rarely ends with its last
/// picture.
const LONGER_NS: i64 = 1_000_000_000;

/// Where the video of `source` ends, or the file without one, in nanoseconds on its timeline,
/// with [`LONGER_NS`] to spare; none where the file doesn't say.
pub(super) fn of(source: &File) -> Result<Option<i64>, Failure> {
    let limits = Limits::default();
    let report = pieria_probe::probe(source, &limits).map_err(failure)?;
    let videos = report
        .streams
        .iter()
        .filter(|s| matches!(s.details, Details::Video(_)));
    let end = match report.container {
        Container::MpegTs => {
            let ts = pieria_ts::read(source, &limits).map_err(failure)?;
            let ends = videos.filter_map(|s| {
                let from = pieria_remux::transport_time(&ts, s.id)?;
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

fn whole(report: &Report) -> Option<i64> {
    let lasts = i64::try_from(report.duration_ns?).ok()?;
    lasts.checked_add(report.start_ns.unwrap_or(0).max(0))
}
