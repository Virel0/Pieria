//! Inter sample prediction (ITU-T H.265, 8.5.3.3): fractional sample interpolation from a
//! reference picture, whose samples outside it are its nearest ones, and default or explicit
//! weighting of one or two such predictions.

use pieria_headers::hevc::{PredWeight, PredWeightTable};

use crate::mvpred::Block;
use crate::picture::Motion;
use crate::plane::Plane;
use crate::slice::SliceDecoder;
use crate::tools::Tool;

/// The luma interpolation filter by quarter-sample position (table 8-11).
const LUMA: [[i32; 8]; 4] = [
    [0, 0, 0, 64, 0, 0, 0, 0],
    [-1, 4, -10, 58, 17, -5, 1, 0],
    [-1, 4, -11, 40, 40, -11, 4, -1],
    [0, 1, -5, 17, 58, -10, 4, -1],
];

/// The chroma interpolation filter by eighth-sample position (table 8-12), its four taps in
/// the middle of eight so both filters read alike.
const CHROMA: [[i32; 8]; 8] = [
    [0, 0, 0, 64, 0, 0, 0, 0],
    [0, 0, -2, 58, 10, -2, 0, 0],
    [0, 0, -4, 54, 16, -2, 0, 0],
    [0, 0, -6, 46, 28, -4, 0, 0],
    [0, 0, -4, 36, 36, -4, 0, 0],
    [0, 0, -4, 28, 46, -6, 0, 0],
    [0, 0, -2, 16, 54, -4, 0, 0],
    [0, 0, -2, 10, 58, -2, 0, 0],
];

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
struct Fetch<'a> {
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    fx: Option<&'a [i32; 8]>,
    fy: Option<&'a [i32; 8]>,
}

/// Interpolates `f` from `src` into `out`, a line of `f.w` after another, at 14 bits
/// (8.5.3.3.3); `rows` is room for the lines the vertical filter reads. Says whether the
/// block reached outside the plane.
fn interpolate(
    src: &Plane,
    f: &Fetch<'_>,
    bit_depth: u32,
    out: &mut [i16],
    rows: &mut [i16],
) -> bool {
    let (shift1, shift3) = (bit_depth - 8, 14 - bit_depth);
    let (w, h) = (f.w, f.h);
    let (first, count) = if f.fy.is_some() {
        (f.y - 3, h + 7)
    } else {
        (f.y, h)
    };
    let left = f.x - 3;
    let inside = left >= 0
        && first >= 0
        && left as usize + w + 7 <= src.width
        && first as usize + count <= src.height;
    let mut line = [0u16; 64 + 7];
    for (r, row) in rows.chunks_exact_mut(w).take(count).enumerate() {
        let y = first + r as i32;
        if inside {
            let from = src.row(left as usize, y as usize, w + 7);
            if let Some(to) = line.get_mut(..from.len()) {
                to.copy_from_slice(from);
            }
        } else {
            for (i, s) in line.iter_mut().take(w + 7).enumerate() {
                *s = src.clamped(left + i as i32, y);
            }
        }
        for (v, taps) in row.iter_mut().zip(line.windows(8)) {
            *v = match f.fx {
                Some(fx) => {
                    let sum: i32 = fx.iter().zip(taps).map(|(&c, &s)| c * i32::from(s)).sum();
                    (sum >> shift1) as i16
                }
                None => taps.get(3).copied().unwrap_or(0) as i16,
            };
        }
    }
    let Some(fy) = f.fy else {
        let up = if f.fx.is_some() { 0 } else { shift3 };
        for (o, &v) in out.iter_mut().zip(rows.iter()).take(w * h) {
            *o = v << up;
        }
        return !inside;
    };
    let shift = if f.fx.is_some() { 6 } else { shift1 };
    for (y, line) in out.chunks_exact_mut(w).take(h).enumerate() {
        for (x, o) in line.iter_mut().enumerate() {
            let mut sum = 0i32;
            for (i, &c) in fy.iter().enumerate() {
                sum += c * i32::from(rows.get((y + i) * w + x).copied().unwrap_or(0));
            }
            *o = (sum >> shift) as i16;
        }
    }
    !inside
}

impl SliceDecoder<'_> {
    /// Predicts block `b` with motion `m`, each component from its reference pictures.
    pub(crate) fn predict_inter(&mut self, b: &Block, m: &Motion) {
        let depth = self.p.bit_depth;
        let bi = m.uses(0) && m.uses(1);
        self.tools.hit(if bi { Tool::Bi } else { Tool::Uni });
        for c in 0..3 {
            let sub = usize::from(c > 0);
            let (x, y, w, h) = (b.x >> sub, b.y >> sub, b.w >> sub, b.h >> sub);
            for list in 0..2 {
                if !m.uses(list) {
                    continue;
                }
                let (mv, idx) = m.of(list);
                let entry = self.refs.entry(list, idx);
                let Some(picture) = self.refs.lists.get(list).and_then(|l| l.get(idx)) else {
                    continue;
                };
                let (Some(src), Some(out)) =
                    (picture.planes.get(c), self.scratch.predicted.get_mut(list))
                else {
                    continue;
                };
                let (bits, mask, filters) = if c == 0 {
                    (2, 3, &LUMA[..])
                } else {
                    (3, 7, &CHROMA[..])
                };
                let [fx, fy] =
                    mv.map(|v| filters.get((v & mask) as usize).filter(|_| v & mask != 0));
                let fetch = Fetch {
                    x: x as i32 + (i32::from(mv[0]) >> bits),
                    y: y as i32 + (i32::from(mv[1]) >> bits),
                    w,
                    h,
                    fx,
                    fy,
                };
                let outside = interpolate(src, &fetch, depth, out, &mut self.scratch.rows);
                if outside {
                    self.tools.hit(Tool::OutsideReference);
                }
                if fx.is_some() || fy.is_some() {
                    self.tools.hit(if c == 0 {
                        Tool::LumaFraction
                    } else {
                        Tool::ChromaFraction
                    });
                }
                if entry.long_term {
                    self.tools.hit(Tool::LongTerm);
                }
            }
            self.weight(m, c, [x, y, w, h]);
        }
    }

    /// Writes the block at (`x`, `y`) of component `c` from the predictions of the lists `m`
    /// uses, weighted by default or as the slice says (8.5.3.3.4).
    fn weight(&mut self, m: &Motion, c: usize, [x, y, w, h]: [usize; 4]) {
        let depth = self.p.bit_depth;
        let most = (1i32 << depth) - 1;
        let shift1 = 14 - depth;
        let [p0, p1] = &self.scratch.predicted;
        let Some(plane) = self.pic.planes.get_mut(c) else {
            return;
        };
        let (use0, use1) = (m.uses(0), m.uses(1));
        let one = if use0 { p0 } else { p1 };
        let explicit = self.refs.weights.as_ref().map(|t| {
            let log2 = t.log2_denom.get(usize::from(c > 0)).copied().unwrap_or(0) + shift1;
            (log2, t.of(0, m.of(0).1, c), t.of(1, m.of(1).1, c))
        });
        for line in 0..h {
            let at = line * w;
            let row = plane.row_mut(x, y + line, w);
            let a = one.get(at..at + w).unwrap_or_default();
            let b = p1.get(at..at + w).unwrap_or_default();
            match (explicit, use0 && use1) {
                (None, false) => {
                    for (s, &p) in row.iter_mut().zip(a) {
                        *s = ((i32::from(p) + (1 << (shift1 - 1))) >> shift1).clamp(0, most) as u16;
                    }
                }
                (None, true) => {
                    for (s, (&p, &q)) in row.iter_mut().zip(a.iter().zip(b)) {
                        let sum = i32::from(p) + i32::from(q) + (1 << shift1);
                        *s = (sum >> (shift1 + 1)).clamp(0, most) as u16;
                    }
                }
                (Some((log2, w0, w1)), false) => {
                    let (weight, offset) = if use0 { w0 } else { w1 };
                    for (s, &p) in row.iter_mut().zip(a) {
                        let v = ((i32::from(p) * weight + (1 << (log2 - 1))) >> log2) + offset;
                        *s = v.clamp(0, most) as u16;
                    }
                }
                (Some((log2, w0, w1)), true) => {
                    for (s, (&p, &q)) in row.iter_mut().zip(a.iter().zip(b)) {
                        let v =
                            i32::from(p) * w0.0 + i32::from(q) * w1.0 + ((w0.1 + w1.1 + 1) << log2);
                        *s = (v >> (log2 + 1)).clamp(0, most) as u16;
                    }
                }
            }
        }
        if explicit.is_some() {
            self.tools.hit(if use0 && use1 {
                Tool::WeightedBi
            } else {
                Tool::WeightedUni
            });
        }
    }
}

#[cfg(test)]
mod tests;
