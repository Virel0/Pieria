//! A block's samples (Vorbis I, 4.3.7 and 4.3.8): each channel's inverse MDCT, windowed, then
//! overlapped and added with the block before, from the middle of that block to the middle of
//! this one.

use super::{Decoder, Shape};

impl Decoder {
    /// Turns the spectra of a block of `n` into samples in `self.out`, `silent` if every channel
    /// is.
    pub(super) fn synthesize(&mut self, n: usize, shape: Shape, silent: bool) {
        let half = n / 2;
        let channels = self.channels;
        let long = usize::from(n != self.sizes[0] || self.sizes[0] == self.sizes[1]);
        let previous = self.last.replace(n).map(|p| p / 2);
        let len = previous.map_or(0, |p| p / 2 + half / 2);
        self.len = len;
        self.out.resize(channels * len, 0.0);
        let stride = self.sizes[1] / 2;
        for ch in 0..channels {
            let time = self.time.get_mut(..n).unwrap_or_default();
            let spectrum = self
                .spectrum
                .get(ch * half..(ch + 1) * half)
                .unwrap_or_default();
            if silent || spectrum.iter().all(|&v| v == 0.0) {
                time.fill(0.0);
            } else if let Some(imdct) = self.imdct.get(long) {
                imdct.inverse(spectrum, time, &mut self.work);
                window(time, shape, &self.slopes, self.sizes[0] / 2);
            }
            let overlap = self
                .overlap
                .get_mut(ch * stride..(ch + 1) * stride)
                .unwrap_or_default();
            if let Some(p) = previous {
                let out = self
                    .out
                    .get_mut(ch * len..(ch + 1) * len)
                    .unwrap_or_default();
                overlap_add(
                    out,
                    overlap.get(..p).unwrap_or_default(),
                    time.get(..half).unwrap_or_default(),
                );
            }
            if let (Some(keep), Some(second)) = (overlap.get_mut(..half), time.get(half..n)) {
                keep.copy_from_slice(second);
            }
        }
    }
}

/// Multiplies a block's samples by its window: zero before the left slope, the slope rising,
/// one up to the right slope, the slope falling, zero after.
fn window(time: &mut [f32], shape: Shape, slopes: &[Vec<f32>; 2], short_half: usize) {
    let slope = |len: usize| {
        let i = usize::from(len != short_half);
        slopes.get(i).map(Vec::as_slice).unwrap_or_default()
    };
    let n = time.len();
    let (left_end, right_end) = (shape.left + shape.left_len, shape.right + shape.right_len);
    if let Some(before) = time.get_mut(..shape.left) {
        before.fill(0.0);
    }
    for (t, &w) in time
        .get_mut(shape.left..left_end)
        .unwrap_or_default()
        .iter_mut()
        .zip(slope(shape.left_len))
    {
        *t *= w;
    }
    for (t, &w) in time
        .get_mut(shape.right..right_end)
        .unwrap_or_default()
        .iter_mut()
        .zip(slope(shape.right_len).iter().rev())
    {
        *t *= w;
    }
    if let Some(after) = time.get_mut(right_end.min(n)..) {
        after.fill(0.0);
    }
}

/// Overlaps the previous block's windowed second half `previous` with this block's windowed
/// first half `current` into `out`, `previous.len() / 2 + current.len() / 2` samples: the
/// previous half's flat part, the two slopes added, then the current half's flat part.
fn overlap_add(out: &mut [f32], previous: &[f32], current: &[f32]) {
    let (p, c) = (previous.len(), current.len());
    let o = p.min(c);
    let (flat_p, flat_c) = (p / 2 - o / 2, c / 2 - o / 2);
    let (head, rest) = out.split_at_mut(flat_p.min(out.len()));
    head.copy_from_slice(
        previous
            .get(..flat_p)
            .unwrap_or_default()
            .get(..head.len())
            .unwrap_or_default(),
    );
    let (middle, tail) = rest.split_at_mut(o.min(rest.len()));
    let from_p = previous.get(flat_p..flat_p + o).unwrap_or_default();
    let from_c = current.get(flat_c..flat_c + o).unwrap_or_default();
    for ((slot, &a), &b) in middle.iter_mut().zip(from_p).zip(from_c) {
        *slot = a + b;
    }
    let rest_c = current.get(flat_c + o..).unwrap_or_default();
    for (slot, &v) in tail.iter_mut().zip(rest_c) {
        *slot = v;
    }
}
