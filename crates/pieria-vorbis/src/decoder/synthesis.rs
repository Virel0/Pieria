//! A packet's windowed block (Vorbis I, 4.3.1 and 4.3.7): its mode and window, its spectra, and
//! each channel's inverse MDCT times the window; then the overlap-add with the block before
//! (4.3.8), from the middle of that block to the middle of this one.

use pieria_core::Error;

use super::{Codec, Shape, State, Worker};
use crate::bits::{Bits, ilog};
use crate::setup::invalid;

impl Worker {
    /// Decodes `packet` into its windowed block in `out`, each channel's `n` samples together,
    /// and gives `n`: with AVX2 where the processor has it (`crate::simd`), the same bits either
    /// way.
    pub(crate) fn windowed(
        &mut self,
        codec: &Codec,
        packet: &[u8],
        out: &mut Vec<f32>,
    ) -> Result<usize, Error> {
        crate::simd::windowed(self, codec, packet, out)
    }

    /// [`Worker::windowed`] inlined into its caller, with the spectra, the floors, the residues
    /// and the inverse MDCT, so that a caller compiled for wider instructions compiles all of it
    /// for them: `crate::simd`'s twin.
    #[inline(always)]
    pub(crate) fn windowed_inlined(
        &mut self,
        codec: &Codec,
        packet: &[u8],
        out: &mut Vec<f32>,
    ) -> Result<usize, Error> {
        let mut b = Bits::new(packet);
        let truncated = Error::Truncated {
            at: packet.len() as u64,
        };
        if b.read(1).ok_or(truncated.clone())? != 0 {
            return Err(invalid("a Vorbis packet that isn't audio"));
        }
        let bits = ilog(codec.setup.modes.len() as u32 - 1);
        let number = b.read(bits).ok_or(truncated.clone())? as usize;
        let mode = *codec
            .setup
            .modes
            .get(number)
            .ok_or(invalid("a Vorbis packet of a mode the setup doesn't have"))?;
        let short = codec.sizes[0];
        let n = if mode.long { codec.sizes[1] } else { short };
        let (previous, next) = if mode.long {
            let previous = b.flag().ok_or(truncated.clone())?;
            (previous, b.flag().ok_or(truncated)?)
        } else {
            (false, false)
        };
        let silent = !self.spectra(codec, &mut b, mode.mapping, n)?;
        let shape = Shape::new(n, short, mode.long && !previous, mode.long && !next);
        let half = n / 2;
        out.resize(codec.channels * n, 0.0);
        let imdct = if mode.long {
            &codec.imdct[1]
        } else {
            &codec.imdct[0]
        };
        for (ch, time) in out.chunks_exact_mut(n).enumerate() {
            let spectrum = self
                .spectrum
                .get(ch * half..(ch + 1) * half)
                .unwrap_or_default();
            if silent || spectrum.iter().all(|&v| v == 0.0) {
                time.fill(0.0);
            } else {
                imdct.inverse_inlined(spectrum, time, &mut self.work);
                window(time, shape, &codec.slopes, short / 2);
            }
        }
        Ok(n)
    }
}

impl State {
    /// Overlaps `windowed`, a block of `n` that [`Worker::windowed`] gave, with the block
    /// before, leaving the samples it finishes in `self.out`, and keeps its second half for the
    /// next.
    pub(crate) fn overlap(&mut self, codec: &Codec, n: usize, windowed: &[f32]) {
        let half = n / 2;
        let keep = codec.sizes[1] / 2;
        let previous = self.last.replace(n);
        let len = previous.map_or(0, |p| p / 4 + n / 4);
        self.len = len;
        self.out.resize(codec.channels * len, 0.0);
        for (ch, time) in windowed.chunks_exact(n).enumerate() {
            let overlap = self
                .overlap
                .get_mut(ch * keep..(ch + 1) * keep)
                .unwrap_or_default();
            if let Some(p) = previous {
                let to = self
                    .out
                    .get_mut(ch * len..(ch + 1) * len)
                    .unwrap_or_default();
                overlap_add(
                    to,
                    overlap.get(..p / 2).unwrap_or_default(),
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
#[inline(always)]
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
    let rising = time.get_mut(shape.left..left_end).unwrap_or_default();
    for (t, &w) in rising.iter_mut().zip(slope(shape.left_len)) {
        *t *= w;
    }
    let falling = time.get_mut(shape.right..right_end).unwrap_or_default();
    for (t, &w) in falling.iter_mut().zip(slope(shape.right_len).iter().rev()) {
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
    for (slot, &v) in head.iter_mut().zip(previous) {
        *slot = v;
    }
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
