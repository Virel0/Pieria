//! ASF files, which say how large they are and how long they play.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};

use super::{Found, framed::after, ns};
use crate::report::Depth;
use crate::stray::Stray;

/// How much of the file's end is read for the times of its last frames.
const TAIL: u64 = 8 << 20;

/// The size and length the header gives, against the file's size and its last frames' times.
pub(super) fn whole<S: Source + ?Sized>(
    source: &S,
    depth: Depth,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let asf = pieria_asf::read(source, limits)?;
    let held = source.size().unwrap_or(0);
    // A file written to a pipe has no size of its own.
    let size = Some(asf.file.size).filter(|&size| size > 0 && !asf.file.unfinished);
    if let Some(size) = size {
        after(source, size, stray)?;
    }
    // No fewer packets than this come before the end, as none is larger.
    let from = match depth {
        Depth::Everything => 0,
        Depth::StartAndEnd => held
            .saturating_sub(TAIL)
            .checked_div(asf.file.packet_size.into())
            .unwrap_or(0),
    };
    let all: Vec<usize> = (0..asf.streams.len()).collect();
    let mut last = vec![None; all.len()];
    pieria_asf::each_frame(source, &asf, &all, from, limits, |frame| {
        if let Some(last) = last.get_mut(frame.stream) {
            *last = (*last).max(u64::try_from(frame.time).ok());
        }
        pieria_core::buffers::give(frame.data);
        Ok(ControlFlow::Continue(()))
    })?;
    let ends = last.into_iter().enumerate();
    Ok(Found {
        cut_short: size.map(|size| held < size),
        expected_size: size,
        duration_ns: asf.file.duration_ms(None).and_then(|ms| ns(ms, 1000)),
        ends: ends
            .filter_map(|(i, ms)| Some((i, ns(ms?, 1000)?)))
            .collect(),
        ..Found::default()
    })
}
