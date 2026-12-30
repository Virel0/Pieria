//! A video stream's keyframes, with the times they're shown ([`ShownOrder`]).

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};

use crate::{Asf, Format, Shown, ShownOrder, each_frame, read_index};

/// How long before a time the keyframe shown by then is looked for from, in milliseconds: longer
/// than any stream holds a frame back.
const BEFORE: u64 = 2000;

/// One keyframe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keyframe {
    /// Where the data packet it starts in is in the file.
    pub offset: u64,
    /// When it's decoded, in milliseconds from the file's start, as the file stores it.
    pub decode: i64,
    /// When it's shown, likewise.
    pub time: i64,
}

/// The keyframes of the video stream `stream` (its place in [`Asf::streams`]), in decode order.
/// The whole file is read, as its index names a keyframe a second at most. The frames of a stream
/// that isn't video are all keyframes, at their own times.
pub fn keyframes<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    stream: usize,
    limits: &Limits,
) -> Result<Vec<Keyframe>, Error> {
    let video = matches!(
        asf.streams.get(stream).map(|s| &s.format),
        Some(Format::Video(_))
    );
    let mut order = match video {
        true => Some(ShownOrder::new(source, asf, stream, true, limits)?),
        false => None,
    };
    let mut found = Vec::new();
    let mut take = |s: Shown| {
        if s.frame.keyframe {
            found.push(Keyframe {
                offset: s.frame.offset,
                decode: s.stored,
                time: s.time,
            });
        }
        pieria_core::buffers::give(s.frame.data);
        limits
            .elements(found.len() as u64, s.frame.offset)
            .map(|_| ())
    };
    each_frame(source, asf, &[stream], 0, limits, |frame| {
        let time = frame.time;
        match &mut order {
            Some(order) => order.push(frame).into_iter().try_for_each(&mut take)?,
            None => take(Shown {
                frame,
                time,
                stored: time,
            })?,
        }
        Ok(ControlFlow::Continue(()))
    })?;
    let rest = order.as_mut().map(ShownOrder::finish);
    rest.unwrap_or_default().into_iter().try_for_each(take)?;
    Ok(found)
}

/// The last keyframe of the video stream `stream` shown at `ms` milliseconds or before, looked for
/// from the packet the file's index gives a little before that, or, where that finds none, from
/// the file's start. None where no keyframe is shown by then.
pub fn keyframe_before<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    stream: usize,
    ms: i64,
    limits: &Limits,
) -> Result<Option<Keyframe>, Error> {
    let before = u64::try_from(ms).unwrap_or(0).checked_sub(BEFORE);
    let index = read_index(source, asf, limits)?;
    let from = before.zip(index).map_or(0, |(ms, i)| i.packet_before(ms));
    match last_before(source, asf, stream, (from, ms), limits)? {
        None if from > 0 => last_before(source, asf, stream, (0, ms), limits),
        found => Ok(found),
    }
}

/// The last keyframe shown at `ms` or before, of those that begin in data packet number `from` or
/// after it.
fn last_before<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    stream: usize,
    (from, ms): (u64, i64),
    limits: &Limits,
) -> Result<Option<Keyframe>, Error> {
    let mut order = ShownOrder::new(source, asf, stream, from == 0, limits)?;
    let mut began = from == 0;
    let mut last: Option<Keyframe> = None;
    let mut take = |s: &Shown| {
        if s.frame.keyframe && s.time <= ms && last.is_none_or(|l| l.time <= s.time) {
            last = Some(Keyframe {
                offset: s.frame.offset,
                decode: s.stored,
                time: s.time,
            });
        }
    };
    let mut over = false;
    each_frame(source, asf, &[stream], from, limits, |frame| {
        began |= frame.keyframe;
        if !began {
            return Ok(ControlFlow::Continue(()));
        }
        let shown = order.push(frame);
        shown.iter().for_each(&mut take);
        // No frame is shown before it's decoded.
        over = shown.iter().any(|s| s.frame.time > ms);
        Ok(match over {
            true => ControlFlow::Break(()),
            false => ControlFlow::Continue(()),
        })
    })?;
    if !over {
        order.finish().iter().for_each(take);
    }
    Ok(last)
}

/// The time of frame number `n` by `times`, those past the last one going on at the last two's
/// pace.
pub(crate) fn time_of(times: &[i64], n: usize) -> Option<i64> {
    if let Some(&time) = times.get(n) {
        return Some(time);
    }
    let last = *times.last()?;
    let before = times.len().checked_sub(2).and_then(|i| times.get(i));
    let gap = before.map_or(0, |&b| last.saturating_sub(b));
    let past = i64::try_from(n - (times.len() - 1)).unwrap_or(i64::MAX);
    Some(last.saturating_add(gap.saturating_mul(past)))
}

#[cfg(test)]
mod tests;
