//! Frames handed on: the [`Frame`] a decoder gives its sink, and what a stream held besides its
//! frames ([`Stats`]).

use crate::frame;

/// A decoded frame, handed on in output order.
#[derive(Debug)]
pub struct Frame<'a> {
    /// Its width and height: those of the last key frame, whatever size it asks to be shown at.
    pub size: [u32; 2],
    /// Its samples as NV12: the luma plane, then U and V interleaved at half size (rounded up, for
    /// odd sizes), with no padding. Empty where
    /// [`Decoder::set_wanted`](crate::Decoder::set_wanted)'s closure passed the frame over.
    pub data: &'a [u8],
    /// Its number among the frames shown, from 0.
    pub order: i32,
    /// The tag the caller gave the chunk that showed it
    /// ([`Decoder::set_tag`](crate::Decoder::set_tag)), if any.
    pub tag: Option<u64>,
}

/// What a stream held besides the frames decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    /// Frames decoded.
    pub pictures: u64,
    /// Frames handed on.
    pub frames: u64,
    /// Frames dropped as unreadable, and those dropped after one up to the next key frame, which
    /// would have been predicted from them.
    pub dropped_frames: u64,
    /// Of those, the frames dropped after a loss, before the next key frame.
    pub missing_references: u64,
    /// Frames passed over where decoding starts: those before the first key frame.
    pub skipped_frames: u64,
    /// Partitions whose symbols ran past their data: the bits after it are read as zeros, and the
    /// frame is kept.
    pub overrun_partitions: u64,
}

/// Waits for the whole of `frame` and writes it to `out` as NV12, its chroma mid-grey if it has none.
pub(crate) fn write(frame: &frame::Frame, out: &mut Vec<u8>) {
    frame.wait(usize::MAX);
    let [w, h] = frame.size.shown;
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    out.reserve(w * h + 2 * cw * ch);
    let [y, u, v] = [0, 1, 2].map(|i| frame.view(i));
    for line in y.data.chunks(y.stride.max(1)).take(h) {
        out.extend_from_slice(line.get(..w).unwrap_or(line));
    }
    if frame.luma_only {
        out.resize(w * h + 2 * cw * ch, 128);
        return;
    }
    let lines = u.data.chunks(u.stride.max(1));
    let lines = lines.zip(v.data.chunks(v.stride.max(1)));
    let mut pairs = vec![[0; 2]; cw];
    for (u, v) in lines.take(ch) {
        for (pair, (&u, &v)) in pairs.iter_mut().zip(u.iter().zip(v)) {
            *pair = [u, v];
        }
        out.extend_from_slice(pairs.as_flattened());
    }
}
