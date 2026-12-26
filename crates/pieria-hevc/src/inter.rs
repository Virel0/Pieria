//! Inter sample prediction (ITU-T H.265, 8.5.3.3): fractional sample interpolation from a
//! reference picture, whose samples outside it are its nearest ones, and default or explicit
//! weighting of one or two such predictions.

use pieria_headers::hevc::{PredWeight, PredWeightTable};

use crate::finished::{Picture, View};
use crate::mvpred::Block;
use crate::picture::Motion;
use crate::plane::{Part, Plane, Sample, Samples, of_either};
use crate::simd;
use crate::slice::SliceDecoder;
use crate::tools::Tool;

pub(crate) mod interp;
pub(crate) mod put;

use interp::{Source, Taps, strips};
use put::{Explicit, Target};

/// The luma interpolation filter by quarter-sample position (table 8-11).
pub(crate) const LUMA: [[i32; 8]; 4] = [
    [0, 0, 0, 64, 0, 0, 0, 0],
    [-1, 4, -10, 58, 17, -5, 1, 0],
    [-1, 4, -11, 40, 40, -11, 4, -1],
    [0, 1, -5, 17, 58, -10, 4, -1],
];

/// The chroma interpolation filter by eighth-sample position (table 8-12), its four taps in
/// the middle of eight so both filters read alike.
pub(crate) const CHROMA: [[i32; 8]; 8] = [
    [0, 0, 0, 64, 0, 0, 0, 0],
    [0, 0, -2, 58, 10, -2, 0, 0],
    [0, 0, -4, 54, 16, -2, 0, 0],
    [0, 0, -6, 46, 28, -4, 0, 0],
    [0, 0, -4, 36, 36, -4, 0, 0],
    [0, 0, -4, 28, 46, -6, 0, 0],
    [0, 0, -2, 16, 54, -4, 0, 0],
    [0, 0, -2, 10, 58, -2, 0, 0],
];

/// The taps of the filters for luma's fractions, and those for chroma's; none for a whole place.
static LUMA_TAPS: [Option<Taps>; 4] = taps(&LUMA);
static CHROMA_TAPS: [Option<Taps>; 8] = taps(&CHROMA);

const fn taps<const N: usize>(filters: &[[i32; 8]; N]) -> [Option<Taps>; N] {
    let mut out = [None; N];
    let mut i = 1;
    while i < N {
        #[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
        {
            out[i] = Some(Taps::of(&filters[i]));
        }
        i += 1;
    }
    out
}

/// A slice's explicit prediction weights (7.4.7.3): for each list, entry and component, the
/// weight and the offset at the samples' bit depth; and luma's and chroma's denominators.
#[derive(Debug, Clone, Default)]
pub(crate) struct Weights {
    log2_denom: [u32; 2],
    entries: [[[(i32, i32); 3]; 16]; 2],
}

impl Weights {
    /// The weights `table` gives at `bit_depth`.
    pub(crate) fn new(table: &PredWeightTable, bit_depth: u32) -> Self {
        let luma = u32::from(table.luma_log2_weight_denom);
        let chroma = (luma as i32 + i32::from(table.delta_chroma_log2_weight_denom)).clamp(0, 7);
        let chroma = chroma as u32;
        let up = bit_depth - 8;
        let entry = |w: &PredWeight| {
            let mut e = [(1 << luma, 0), (1 << chroma, 0), (1 << chroma, 0)];
            if let Some((weight, offset)) = w.luma {
                e[0] = ((1 << luma) + i32::from(weight), offset << up);
            }
            if let Some(pairs) = w.chroma {
                for (to, (weight, delta)) in e.iter_mut().skip(1).zip(pairs) {
                    let weight = (1 << chroma) + i32::from(weight);
                    let offset = (128 + delta - ((128 * weight) >> chroma)).clamp(-128, 127);
                    *to = (weight, offset << up);
                }
            }
            e
        };
        let mut entries = [[[(0, 0); 3]; 16]; 2];
        for (to, from) in entries.iter_mut().zip([&table.l0, &table.l1]) {
            for (to, w) in to.iter_mut().zip(from) {
                *to = entry(w);
            }
        }
        Self {
            log2_denom: [luma, chroma],
            entries,
        }
    }

    /// The weight and offset of entry `ref_idx` of `list` for component `c`.
    fn of(&self, list: usize, ref_idx: usize, c: usize) -> (i32, i32) {
        self.entries
            .get(list)
            .and_then(|l| l.get(ref_idx))
            .and_then(|e| e.get(c))
            .copied()
            .unwrap_or((1, 0))
    }
}

/// A block to interpolate: where its top-left sample falls in the reference plane, in whole
/// samples, its size, and the filters for its fractional position, if it has one.
struct Fetch {
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    fx: Option<Taps>,
    fy: Option<Taps>,
}

/// The most samples across, or lines, a block and what its filters read around it take.
const WINDOW: usize = 64 + 7;

/// Samples after each line of a window that nothing is worked out from, so that vectors, which
/// take whole registers, find samples there, and whole registers can be written.
const SPARE: usize = 32;

/// Interpolates `f` from `src` into `out`, a line of `f.w` after another, at 14 bits
/// (8.5.3.3.3); `rows` is room for the lines the vertical filter reads, and `window` for the
/// samples of a block that reaches outside the plane. Says whether it did.
fn interpolate(
    src: View<'_>,
    f: &Fetch,
    bit_depth: u32,
    out: &mut [i16],
    rows: &mut [i16],
    window: &mut Samples,
) -> bool {
    let taps = [f.fx, f.fy];
    let [before, around] =
        [Taps::before, Taps::around].map(|n| taps.map(|t| t.as_ref().map_or(0, n)));
    let (x, y) = (f.x - before[0] as i32, f.y - before[1] as i32);
    let (w, h) = (f.w + around[0], f.h + around[1]);
    let inside = x >= 0 && y >= 0 && x as usize + w <= src.width && y as usize + h <= src.height;
    let wh = [f.w, f.h];
    if inside {
        of_either!(part src.samples, d => {
            let from = Source { data: d, at: src.at(x as usize, y as usize), stride: src.width };
            interp::block(from, wh, taps, bit_depth, out, rows);
        });
        return false;
    }
    let stride = w + SPARE;
    let bits = match src.samples {
        Part::Bytes(_) => 8,
        Part::Words(_) => 16,
    };
    window.make((WINDOW + SPARE) * WINDOW, bits);
    match (src.samples, window) {
        (Part::Bytes(d), Samples::Bytes(data)) => {
            surround(d, src, [x, y], [w, h], stride, data);
            let from = Source {
                data,
                at: 0,
                stride,
            };
            interp::block(from, wh, taps, bit_depth, out, rows);
        }
        (Part::Words(d), Samples::Words(data)) => {
            surround(d, src, [x, y], [w, h], stride, data);
            let from = Source {
                data,
                at: 0,
                stride,
            };
            interp::block(from, wh, taps, bit_depth, out, rows);
        }
        _ => {}
    }
    true
}

/// Copies the `w` by `h` samples from (`x`, `y`) of `src`, whose samples are `data`, to
/// `window`, lines `stride` apart, the nearest samples of the plane standing for those outside
/// it (8.5.3.3.3).
fn surround<S: Sample>(
    data: &[S],
    src: View<'_>,
    [x, y]: [i32; 2],
    [w, h]: [usize; 2],
    stride: usize,
    window: &mut [S],
) {
    let (last_x, last_y) = (src.width as i32 - 1, src.height as i32 - 1);
    // The columns left of the plane, and those before the ones right of it.
    let left = (-x).clamp(0, w as i32) as usize;
    let right = (last_x + 1 - x).clamp(0, w as i32) as usize;
    let start = x.clamp(0, last_x) as usize;
    for (line, to) in window.chunks_exact_mut(stride).take(h).enumerate() {
        let line = (y + line as i32).clamp(0, last_y) as usize;
        let from = src.at(0, line);
        let Some(from) = data.get(from..from + src.width) else {
            return;
        };
        if left > 0 {
            pad(to, left, from.first());
        }
        let inside = to.get_mut(left..right.max(left)).unwrap_or_default();
        if let Some(from) = from.get(start..start + inside.len()) {
            inside.copy_from_slice(from);
        }
        if right < w {
            let to = to.get_mut(right..).unwrap_or_default();
            pad(to, w - right, from.last());
        }
    }
}

/// Fills the first `n` of `to` with `value`, and as many after them as make the count a multiple of
/// sixteen.
#[inline(always)]
fn pad<S: Sample>(to: &mut [S], n: usize, value: Option<&S>) {
    let sixteen = [value.copied().unwrap_or_default(); 16];
    for to in to.as_chunks_mut::<16>().0.iter_mut().take(n.div_ceil(16)) {
        *to = sixteen;
    }
}

impl SliceDecoder<'_> {
    /// Predicts block `b` with motion `m`, each component from its reference pictures.
    pub(crate) fn predict_inter(&mut self, b: &Block, m: &Motion) {
        let bi = m.uses(0) && m.uses(1);
        self.wait_for(b, m);
        self.tools.hit(if bi { Tool::Bi } else { Tool::Uni });
        // Each list's picture and vector, the same for all three components.
        let refs = self.refs;
        let from = [0, 1].map(|list| {
            let (mv, idx) = m.of(list);
            let picture = refs.lists.get(list)?.get(idx).filter(|_| m.uses(list))?;
            Some((&**picture, mv, refs.entry(list, idx).long_term))
        });
        for c in 0..3 {
            let sub = usize::from(c > 0);
            let area = [b.x >> sub, b.y >> sub, b.w >> sub, b.h >> sub];
            if let [Some((p, mv, false)), Some((q, other, false))] = from
                && self.mean_of(&[(p, mv), (q, other)], c, area)
            {
                continue;
            }
            let mut copied = false;
            for (list, from) in from.iter().enumerate() {
                if let Some((picture, mv, long_term)) = *from {
                    if long_term {
                        self.tools.hit(Tool::LongTerm);
                    }
                    copied = self.predict_from(picture, mv, list, c, area, !bi);
                }
            }
            if !copied {
                self.weight(m, c, area);
            }
        }
    }

    /// Waits for the lines of its reference pictures that predicting `b` with motion `m` reads,
    /// where other threads are still decoding them.
    fn wait_for(&self, b: &Block, m: &Motion) {
        for (list, pictures) in self.refs.lists.iter().enumerate() {
            let ([_, down], idx) = m.of(list);
            if m.uses(list)
                && let Some(picture) = pictures.get(idx)
            {
                // The luma filter reads four lines past the block, and chroma's two of its own.
                let end = (b.y + b.h + 4) as i32 + (i32::from(down) >> 2);
                // A block above the picture reads its first line.
                picture.wait(end.max(1) as usize);
            }
        }
    }

    /// Predicts component `c` of the block at `area` with vector `mv` of `list` from `picture`,
    /// into the scratch predictions; or, where the block is the picture's samples as they are, with whole
    /// vectors, no weights and as the `only` prediction, copies them to their place and says so.
    fn predict_from(
        &mut self,
        picture: &Picture,
        mv: [i16; 2],
        list: usize,
        c: usize,
        [x, y, w, h]: [usize; 4],
        only: bool,
    ) -> bool {
        let Some(out) = self.scratch.predicted.get_mut(list) else {
            return false;
        };
        let src = picture.view(c);
        let (bits, mask, filters) = if c == 0 {
            (2, 3, &LUMA_TAPS[..])
        } else {
            (3, 7, &CHROMA_TAPS[..])
        };
        let [fx, fy] = mv.map(|v| filters.get((v & mask) as usize).copied().flatten());
        let fetch = Fetch {
            x: x as i32 + (i32::from(mv[0]) >> bits),
            y: y as i32 + (i32::from(mv[1]) >> bits),
            w,
            h,
            fx,
            fy,
        };
        if fx.is_some() || fy.is_some() {
            self.tools.hit(if c == 0 {
                Tool::LumaFraction
            } else {
                Tool::ChromaFraction
            });
        }
        if only
            && fx.is_none()
            && fy.is_none()
            && self.refs.weights.is_none()
            && let Some(plane) = self.pic.planes.get_mut(c)
            && copy(src, &fetch, plane, [x, y])
        {
            return true;
        }
        let (rows, window) = (&mut self.scratch.rows, &mut self.scratch.window);
        if interpolate(src, &fetch, self.p.bit_depth, out, rows, window) {
            self.tools.hit(Tool::OutsideReference);
        }
        false
    }

    /// Writes component `c` of the block at `area` where both its predictions are the samples of
    /// a picture as they are, with whole vectors and no weights, whose mean of 14 bits (8-263) is
    /// that of the samples; or says it can't, with nothing written.
    fn mean_of(
        &mut self,
        from: &[(&Picture, [i16; 2]); 2],
        c: usize,
        [x, y, w, h]: [usize; 4],
    ) -> bool {
        let (bits, mask) = if c == 0 { (2, 3) } else { (3, 7) };
        let fraction = from.iter().any(|(_, [a, b])| (a | b) & mask != 0);
        if fraction || self.refs.weights.is_some() {
            return false;
        }
        let [p, q] = from.map(|(picture, mv)| {
            let src = picture.view(c);
            let x = usize::try_from(x as i32 + (i32::from(mv[0]) >> bits)).ok()?;
            let y = usize::try_from(y as i32 + (i32::from(mv[1]) >> bits)).ok()?;
            let inside = x + w <= src.width && y + h <= src.height;
            inside.then(|| (src.samples, src.at(x, y), src.width))
        });
        let (Some(p), Some(q), Some(plane)) = (p, q, self.pic.planes.get_mut(c)) else {
            return false;
        };
        let (at, stride) = (plane.at(x, y), plane.width);
        match (p.0, q.0, &mut plane.samples) {
            (Part::Bytes(a), Part::Bytes(b), Samples::Bytes(data)) => {
                let from = [(a, p.1, p.2), (b, q.1, q.2)];
                put::of_samples(Target { data, at, stride }, from.map(source), [w, h]);
            }
            (Part::Words(a), Part::Words(b), Samples::Words(data)) => {
                let from = [(a, p.1, p.2), (b, q.1, q.2)];
                put::of_samples(Target { data, at, stride }, from.map(source), [w, h]);
            }
            _ => return false,
        }
        true
    }

    /// Writes the block at (`x`, `y`) of component `c` from the predictions of the lists `m`
    /// uses, weighted by default or as the slice says (8.5.3.3.4).
    fn weight(&mut self, m: &Motion, c: usize, [x, y, w, h]: [usize; 4]) {
        let depth = self.p.bit_depth;
        let [p0, p1] = &self.scratch.predicted;
        let Some(plane) = self.pic.planes.get_mut(c) else {
            return;
        };
        let (Some(p0), Some(p1)) = (p0.get(..w * h), p1.get(..w * h)) else {
            return;
        };
        let explicit = self.refs.weights.as_ref().map(|t| Explicit {
            log2: t.log2_denom.get(usize::from(c > 0)).copied().unwrap_or(0) + 14 - depth,
            lists: [t.of(0, m.of(0).1, c), t.of(1, m.of(1).1, c)],
        });
        let (at, stride) = (plane.at(x, y), plane.width);
        of_either!(&mut plane.samples, data => {
            let to = Target { data, at, stride };
            match (explicit, m.uses(0), m.uses(1)) {
                (None, true, true) => simd::put_mean(to, p0, p1, w, depth),
                (None, true, _) => simd::put_one(to, p0, w, depth),
                (None, ..) => simd::put_one(to, p1, w, depth),
                (Some(e), true, true) => simd::put_weighted_mean(to, p0, p1, w, depth, e),
                (Some(e), true, _) => simd::put_weighted(to, p0, w, depth, e.log2, e.lists[0]),
                (Some(e), ..) => simd::put_weighted(to, p1, w, depth, e.log2, e.lists[1]),
            }
        });
        if explicit.is_some() {
            self.tools.hit(if m.uses(0) && m.uses(1) {
                Tool::WeightedBi
            } else {
                Tool::WeightedUni
            });
        }
    }
}

/// The samples of `data` from `at` on, lines `stride` apart.
fn source<S>((data, at, stride): (&[S], usize, usize)) -> Source<'_, S> {
    Source { data, at, stride }
}

/// Copies the block `f`, at whole places of `src`, to (`x`, `y`) of `plane`; false, with nothing
/// copied, if it reaches outside `src`.
fn copy(src: View<'_>, f: &Fetch, plane: &mut Plane, [x, y]: [usize; 2]) -> bool {
    fn copy<S: Sample>(from: Source<'_, S>, to: Target<'_, S>, w: usize, h: usize) {
        // Widths known when compiled, so that no line takes a call.
        strips!(w, x, L => {
            let mut out = to.data.get_mut(to.at + x..).unwrap_or_default();
            let mut rest = from.from(0, x);
            for _ in 0..h {
                let (Some(line), Some(near)) = (out.first_chunk_mut::<L>(), rest.first_chunk())
                else {
                    break;
                };
                *line = *near;
                out = out.get_mut(to.stride..).unwrap_or_default();
                rest = rest.get(from.stride..).unwrap_or_default();
            }
        });
    }
    let (Ok(fx), Ok(fy)) = (usize::try_from(f.x), usize::try_from(f.y)) else {
        return false;
    };
    if fx + f.w > src.width || fy + f.h > src.height {
        return false;
    }
    let (at, stride) = (src.at(fx, fy), src.width);
    let (to, to_stride) = (plane.at(x, y), plane.width);
    match (src.samples, &mut plane.samples) {
        (Part::Bytes(from), Samples::Bytes(data)) => copy(
            Source {
                data: from,
                at,
                stride,
            },
            Target {
                data,
                at: to,
                stride: to_stride,
            },
            f.w,
            f.h,
        ),
        (Part::Words(from), Samples::Words(data)) => copy(
            Source {
                data: from,
                at,
                stride,
            },
            Target {
                data,
                at: to,
                stride: to_stride,
            },
            f.w,
            f.h,
        ),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests;
