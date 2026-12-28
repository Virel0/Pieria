//! Prediction from another picture (ITU-T H.265, 8.5.3.3): samples between a reference
//! picture's, and the mean of two predictions.

use std::sync::OnceLock;

use crate::cu::{Motion, Mv};
use crate::mvpred::Lists;
use crate::plane::Strip;
use crate::sample::Sample;
use crate::simd;
use crate::tables::{CHROMA_TAPS, LUMA_TAPS};

/// How far past a block's sides its prediction reads, and a little more, so that chroma's
/// reach is within luma's.
const MARGIN: isize = 8;

/// A reconstructed picture to predict from: its rows of coding tree blocks, those there that
/// are filtered.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reference<'a, T> {
    /// The rows.
    pub(crate) strips: &'a [OnceLock<Strip<T>>],
    /// The coding tree blocks' size.
    pub(crate) ctu_log2: u32,
    /// The picture's lines of luma.
    pub(crate) lines: usize,
    /// The pictures it was predicted from itself.
    pub(crate) lists: Lists,
}

impl<'a, T: Sample> Reference<'a, T> {
    /// Line `y` of plane `p` with its padding, the picture's first or last line for one past
    /// them; nothing if its row isn't there, which callers wait for.
    #[inline(always)]
    pub(crate) fn line(&self, p: usize, y: isize) -> &'a [T] {
        let (lines, log2) = if p == 0 {
            (self.lines, self.ctu_log2)
        } else {
            (self.lines / 2, self.ctu_log2 - 1)
        };
        let y = y.clamp(0, lines as isize - 1) as usize;
        let strip = self.strips.get(y >> log2).and_then(OnceLock::get);
        let plane = strip.and_then(|s| s.planes.get(p));
        plane.map_or(&[][..], |plane| plane.line((y & ((1 << log2) - 1)) + 1))
    }

    /// Plane `p` from line `y` on as far as its lines follow each other there, with their
    /// distance and how many they are: up to `n`, or one above and below the picture, where
    /// [`Reference::line`] repeats the nearest.
    #[inline(always)]
    pub(crate) fn run(&self, p: usize, y: isize, n: usize) -> (&'a [T], usize, usize) {
        let (lines, log2) = if p == 0 {
            (self.lines, self.ctu_log2)
        } else {
            (self.lines / 2, self.ctu_log2 - 1)
        };
        let inside = y.clamp(0, lines as isize - 1) as usize;
        let within = inside & ((1 << log2) - 1);
        let count = if inside as isize == y {
            n.min((1 << log2) - within).min(lines - inside)
        } else {
            1
        };
        let strip = self.strips.get(inside >> log2).and_then(OnceLock::get);
        strip
            .and_then(|s| s.planes.get(p))
            .map_or((&[], 1, count), |plane| {
                let from = plane.data.get((within + 1) * plane.stride..);
                (from.unwrap_or_default(), plane.stride, count)
            })
    }

    /// The motion of its block at luma sample (`x`, `y`), a multiple of 16 each: none for an
    /// intra block.
    pub(crate) fn motion(&self, [x, y]: [usize; 2]) -> Motion {
        let strip = self.strips.get(y >> self.ctu_log2).and_then(OnceLock::get);
        let line = (y & ((1 << self.ctu_log2) - 1)) / 16;
        let motion = strip.and_then(|strip| {
            // Lines as long as the picture has blocks of 16 across, the last one in part.
            let wide = strip.planes.first()?.stride - 2 * crate::plane::PAD;
            strip.motion.get(line * wide.div_ceil(16) + x / 16)
        });
        motion.copied().unwrap_or(Motion::NONE)
    }
}

/// The vectors a block may take: those whose prediction reads only samples that are kept, in
/// rows the block's own row waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reach {
    /// The least of each component, in quarter samples.
    pub(crate) least: Mv,
    /// The most.
    pub(crate) most: Mv,
}

impl Reach {
    /// The reach of the luma block at (`x`, `y`) of `size` in a picture `width` across, when
    /// the reference's lines before `ready` are there.
    pub(crate) fn new([x, y]: [usize; 2], size: usize, width: usize, ready: usize) -> Self {
        let pad = crate::plane::PAD as isize;
        let (x, y, size) = (x as isize, y as isize, size as isize);
        let least = [-(pad - MARGIN) - x, -(size + 64) - y];
        let most = [
            width as isize + pad - MARGIN - x - size,
            ready as isize - MARGIN - y - size,
        ];
        let quarters = |v: isize| (v * 4).clamp(-(1 << 14), (1 << 14) - 1) as i16;
        Self {
            least: least.map(quarters),
            most: most.map(quarters),
        }
    }

    /// Whether `mv` is within reach.
    pub(crate) fn holds(&self, mv: Mv) -> bool {
        let within = |i: usize| {
            let (v, least, most) = (mv.get(i), self.least.get(i), self.most.get(i));
            v >= least && v <= most
        };
        within(0) && within(1)
    }

    /// `mv`, or the nearest vector within reach.
    pub(crate) fn clamp(&self, [x, y]: Mv) -> Mv {
        let [[x0, y0], [x1, y1]] = [self.least, self.most];
        [x.clamp(x0, x1.max(x0)), y.clamp(y0, y1.max(y0))]
    }
}

/// One line through an interpolation filter: each of `out` from eight samples of `from`
/// starting at its own place.
#[inline(always)]
pub(crate) fn across<V: Copy + Into<i32>>(
    from: &[V],
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i16],
) {
    for (o, window) in out.iter_mut().zip(from.windows(8)) {
        let sum: i32 = window.iter().zip(taps).map(|(&v, &t)| v.into() * t).sum();
        *o = (sum >> shift) as i16;
    }
}

/// One line down through a filter: each of `out` from the samples at its place in eight
/// `lines`, each as long as `out`.
#[inline(always)]
pub(crate) fn down<V: Copy + Into<i32>>(
    lines: &[&[V]; 8],
    taps: &[i32; 8],
    shift: u32,
    out: &mut [i16],
) {
    let [a, b, c, d, e, f, g, h] = *lines;
    let [ta, tb, tc, td, te, tf, tg, th] = *taps;
    let first = a.iter().zip(b).zip(c).zip(d);
    let second = e.iter().zip(f).zip(g).zip(h);
    for (o, ((((&a, &b), &c), &d), (((&e, &f), &g), &h))) in out.iter_mut().zip(first.zip(second)) {
        let sum = a.into() * ta
            + b.into() * tb
            + c.into() * tc
            + d.into() * td
            + e.into() * te
            + f.into() * tf
            + g.into() * tg
            + h.into() * th;
        *o = (sum >> shift) as i16;
    }
}

/// A block through a filter across: each line of `out`, `width` samples, by [`across`].
#[inline(always)]
pub(crate) fn across_twin<V: Copy + Into<i32>>(
    lines: &[&[V]],
    taps: &[i32; 8],
    shift: u32,
    width: usize,
    out: &mut [i16],
) {
    for (line, out) in lines.iter().zip(out.chunks_exact_mut(width)) {
        across(line, taps, shift, out);
    }
}

/// A block through a filter down: each line of `out`, `width` samples, by [`down`] from eight
/// of `lines`, starting at its own.
#[inline(always)]
pub(crate) fn down_twin<V: Copy + Into<i32>>(
    lines: &[&[V]],
    taps: &[i32; 8],
    shift: u32,
    width: usize,
    out: &mut [i16],
) {
    for (lines, out) in lines.array_windows::<8>().zip(out.chunks_exact_mut(width)) {
        down(lines, taps, shift, out);
    }
}

/// The same of the lines another filter left in `from`, `width` numbers each.
#[inline(always)]
pub(crate) fn again_twin(from: &[i16], taps: &[i32; 8], width: usize, out: &mut [i16]) {
    for (j, out) in out.chunks_exact_mut(width).enumerate() {
        let line = |k: usize| from.get((j + k) * width..(j + k + 1) * width);
        let lines: [&[i16]; 8] = std::array::from_fn(|k| line(k).unwrap_or_default());
        down(&lines, taps, 6, out);
    }
}

/// What a block is predicted with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct From<'a, T> {
    /// The picture.
    pub(crate) reference: Reference<'a, T>,
    /// The plane.
    pub(crate) plane: usize,
    /// The samples' bits.
    pub(crate) depth: u32,
}

impl<T: Sample> From<'_, T> {
    /// The prediction, at 14 bits (8.5.3.3.3), of the block of `width` by `height` samples at
    /// (`x`, `y`) of the plane moved by `mv`, into `out`, `width` a line. `mv` is within the
    /// block's [`Reach`]. `scratch` is lent.
    pub(crate) fn predict(
        &self,
        [x, y]: [usize; 2],
        mv: Mv,
        [width, height]: [usize; 2],
        scratch: &mut Vec<i16>,
        out: &mut [i16],
    ) {
        let luma = self.plane == 0;
        let (bits, mask) = if luma { (2, 3) } else { (3, 7) };
        let [fx, fy] = mv.map(|v| (v & mask) as usize);
        let taps = |f: usize| -> [i32; 8] {
            if luma {
                LUMA_TAPS.get(f).copied().unwrap_or_default().map(i32::from)
            } else {
                let [a, b, c, d] = CHROMA_TAPS
                    .get(f)
                    .copied()
                    .unwrap_or_default()
                    .map(i32::from);
                [0, 0, a, b, c, d, 0, 0]
            }
        };
        let taps = [(fx != 0).then(|| taps(fx)), (fy != 0).then(|| taps(fy))];
        // The first sample the filters read, in a line with its padding, and the first line.
        let before = |f: usize| if f == 0 { 0 } else { 3 };
        let pad = Strip::<T>::pad(self.plane) as isize;
        let first = pad + x as isize + isize::from(mv[0] >> bits) - before(fx);
        let place = (
            first.max(0) as usize,
            y as isize + isize::from(mv[1] >> bits) - before(fy),
        );
        let out = out.get_mut(..width * height).unwrap_or_default();
        // As many lines as the filters read, or somewhat more.
        match height + if fy == 0 { 0 } else { 7 } {
            ..=16 => self.filter::<16>(place, taps, width, scratch, out),
            17..=32 => self.filter::<32>(place, taps, width, scratch, out),
            _ => self.filter::<73>(place, taps, width, scratch, out),
        }
    }

    /// The block `width` across that the filters `taps`, across and down, make of the samples
    /// from `first` of line `top` on, at 14 bits, into `out`, as many lines as it holds. They
    /// read up to `LINES` lines.
    #[inline]
    fn filter<const LINES: usize>(
        &self,
        (first, top): (usize, isize),
        taps: [Option<[i32; 8]>; 2],
        width: usize,
        scratch: &mut Vec<i16>,
        out: &mut [i16],
    ) {
        // The lines, looked up once.
        let count = out.len() / width + taps[1].map_or(0, |_| 7);
        let mut lines: [&[T]; LINES] = [&[]; LINES];
        let lines = lines.get_mut(..count).unwrap_or_default();
        let (mut rest, mut y) = (&mut *lines, top);
        while !rest.is_empty() {
            let (data, stride, count) = self.reference.run(self.plane, y, rest.len());
            let (now, after) = rest.split_at_mut(count.min(rest.len()));
            let data = data.get(first..).unwrap_or_default();
            for (line, from) in now.iter_mut().zip(data.chunks(stride)) {
                *line = from;
            }
            (rest, y) = (after, y + count as isize);
        }
        let (early, late) = (self.depth - 8, 14 - self.depth);
        match taps {
            [None, None] => {
                for (from, out) in lines.iter().zip(out.chunks_exact_mut(width)) {
                    for (o, &v) in out.iter_mut().zip(*from) {
                        *o = (Into::<i32>::into(v) << late) as i16;
                    }
                }
            }
            [Some(across), None] => T::across(lines, &across, early, width, out),
            [None, Some(down)] => T::down(lines, &down, early, width, out),
            [Some(across), Some(down)] => {
                scratch.resize(width * count, 0);
                T::across(lines, &across, early, width, scratch);
                simd::down_again(simd::level(), scratch, &down, width, out);
            }
        }
    }
}

/// The middle of what predictions at 14 bits reach. Filtered both ways one can come to 33,247,
/// which 16 bits don't hold, and wraps there; none is below -16,880. So this much off, wrapping
/// again, gives each exactly.
const MIDDLE: i16 = 1 << 13;

/// The samples of `depth` bits of a block predicted from one picture, `from` at 14 bits
/// (8.5.3.3.4.2).
pub(crate) fn one(from: &[i16], depth: u32, out: &mut [u16]) {
    // Within 16 bits: a sum past them saturates, and is clipped all the same.
    let (shift, most) = (14 - depth, ((1i32 << depth) - 1) as i16);
    let round = MIDDLE + (1 << (shift - 1));
    for (o, &v) in out.iter_mut().zip(from) {
        let sum = v.wrapping_sub(MIDDLE).saturating_add(round);
        *o = (sum >> shift).clamp(0, most) as u16;
    }
}

/// The samples of a block predicted from two pictures: the mean of `a` and `b`.
pub(crate) fn two(a: &[i16], b: &[i16], depth: u32, out: &mut [u16]) {
    let (shift, most) = (15 - depth, ((1i32 << depth) - 1) as i16);
    let round = 2 * MIDDLE + (1 << (shift - 1));
    for (o, (&a, &b)) in out.iter_mut().zip(a.iter().zip(b)) {
        let sum = a
            .wrapping_sub(MIDDLE)
            .saturating_add(b.wrapping_sub(MIDDLE));
        *o = (sum.saturating_add(round) >> shift).clamp(0, most) as u16;
    }
}

#[cfg(test)]
mod tests;
