//! A reference frame's sums of absolute differences for the fast motion search: of a block
//! of the picture against the block a vector points at, straight from the planes or from
//! their copies in bytes, with each sample past the frame's edges the frame's nearest.

use super::Reference;
use crate::plane::Plane;
use crate::simd;

impl Reference<'_> {
    /// The sum of absolute differences between the `n` × `n` luma block of `source` at `x`,
    /// `y` and the reference's block `dx`, `dy` whole samples from it, moved a further half
    /// sample right if `half.0` and down if `half.1`, by the mean of the two samples either
    /// side (a guess at the interpolation filter's result, for searching only).
    pub(crate) fn sad(
        &self,
        source: &Plane,
        block: (usize, usize, usize),
        whole: (i64, i64),
        half: (bool, bool),
    ) -> u64 {
        self.sad_until(source, block, (whole, half), u64::MAX)
    }

    /// [`Reference::sad`] for a search that needs the sum only if it is under `stop`: a
    /// block wholly inside the reference may give the sum of its first rows instead, once
    /// that is `stop` or more ([`simd::rows::sad_block`]).
    pub(crate) fn sad_until(
        &self,
        source: &Plane,
        (x, y, n): (usize, usize, usize),
        ((dx, dy), half): ((i64, i64), (bool, bool)),
        stop: u64,
    ) -> u64 {
        let [plane, ..] = self.planes;
        let [pw, ..] = self.widths;
        let [stride, ..] = self.strides;
        let [ph, ..] = self.heights;
        let (rx, ry) = (x as i64 + dx, y as i64 + dy);
        let (ex, ey) = (usize::from(half.0), usize::from(half.1));
        let at = simd::level();
        if rx >= 0 && ry >= 0 && rx as usize + n + ex <= pw && ry as usize + n + ey <= ph {
            let first = ry as usize * stride + rx as usize;
            let pair = simd::rows::Pair {
                block: (source.from(x, y), source.width()),
                against: (plane.get(first..).unwrap_or(&[]), stride),
                mean_with: (ex + ey > 0).then_some(ex + ey * stride),
                n,
            };
            return if self.narrow {
                simd::rows::sad_block_narrow(at, &pair, stop)
            } else {
                simd::rows::sad_block(at, &pair, stop)
            };
        }
        // Rows whose columns all lie in the plane are read whole, from the plane's first or
        // last row where they lie above or below: what the clamp gives sample by sample.
        let across = rx >= 0 && rx as usize + n + ex <= pw;
        let last = (ph as i64 - 1).max(0);
        let mut total = 0u64;
        for i in 0..n {
            let src = source.row(x, y + i, n);
            if across {
                let row = ry + i as i64;
                let start = row.clamp(0, last) as usize * stride + rx as usize;
                let a = plane.get(start..start + n).unwrap_or(&[]);
                if ex + ey == 0 {
                    total += u64::from(simd::rows::sad(at, src, a));
                } else {
                    let below = (row + ey as i64).clamp(0, last) as usize;
                    let other = below * stride + rx as usize + ex;
                    let b = plane.get(other..other + n).unwrap_or(&[]);
                    total += u64::from(simd::rows::sad_mean(at, src, a, b));
                }
            } else {
                // The row and the one its means are taken with, each sample clamped into
                // the plane, gathered once: the same samples, summed as the rows inside.
                let mut rows = [[0u16; 64]; 2];
                let [a, b] = &mut rows;
                let (Some(a), Some(b)) = (a.get_mut(..src.len()), b.get_mut(..src.len())) else {
                    break;
                };
                let cy = ry + i as i64;
                self.clamped(cy, rx, a);
                total += u64::from(if ex + ey == 0 {
                    simd::rows::sad(at, src, a)
                } else {
                    self.clamped(cy + ey as i64, rx + ex as i64, b);
                    simd::rows::sad_mean(at, src, a, b)
                });
            }
        }
        total
    }
}
impl Reference<'_> {
    /// The luma samples of row `y` from column `x` on into `out`, each clamped into the
    /// plane as [`Reference::at`] clamps it: the row's first sample again before it, its
    /// own between, and its last after.
    fn clamped(&self, y: i64, x: i64, out: &mut [u16]) {
        let ([plane, ..], [pw, ..], [ph, ..], [stride, ..]) =
            (self.planes, self.widths, self.heights, self.strides);
        let row = y.clamp(0, (ph as i64 - 1).max(0)) as usize * stride;
        let Some(row) = plane.get(row..row + pw) else {
            return;
        };
        let (first, last) = (row.first().copied(), row.last().copied());
        // How many samples lie left of the plane, and where the rest start in the row.
        let before = (x.min(0).unsigned_abs() as usize).min(out.len());
        let (left, rest) = out.split_at_mut(before);
        left.fill(first.unwrap_or(0));
        let inside = row.get(x.max(0) as usize..).unwrap_or(&[]);
        let held = inside.len().min(rest.len());
        let (middle, right) = rest.split_at_mut(held);
        middle.copy_from_slice(inside.get(..held).unwrap_or(&[]));
        right.fill(last.unwrap_or(0));
    }

    /// [`Reference::sad_until`] from bytes, where the reference comes with a copy of its
    /// luma plane that holds a sample in a byte, `source` is the picture's and holds the
    /// block, and the block it is measured against lies no further past the frame than the
    /// copy reaches: the same sum, with a third of the instructions.
    pub(crate) fn sad_bytes(
        &self,
        source: &crate::coarse::Bytes<'_>,
        (x, y, n): (usize, usize, usize),
        ((dx, dy), half): ((i64, i64), (bool, bool)),
        stop: u64,
    ) -> Option<u64> {
        let against = self.coarse?.bytes()?;
        let pad = crate::coarse::PAD as i64;
        let (ex, ey) = (usize::from(half.0), usize::from(half.1));
        // Where the block lies in the copy, which holds the frame's edges again around it.
        let rx = usize::try_from(x as i64 + dx + pad).ok()?;
        let ry = usize::try_from(y as i64 + dy + pad).ok()?;
        let pair = simd::bytes::Pair {
            block: (source.from((x, y, n))?, source.stride),
            against: (against.from((rx, ry, n + ex.max(ey)))?, against.stride),
            mean_with: (ex + ey > 0).then_some(ex + ey * against.stride),
            n,
        };
        Some(simd::bytes::sad(simd::level(), &pair, stop))
    }

    /// [`Reference::sad`] at whole samples over one sample in sixteen of the block, every
    /// fourth of every fourth row: a guess at the whole sum, for a coarse search.
    pub(crate) fn sad_sparse(
        &self,
        source: &Plane,
        (x, y, n): (usize, usize, usize),
        (dx, dy): (i64, i64),
    ) -> u64 {
        let [plane, ..] = self.planes;
        let [pw, ..] = self.widths;
        let [stride, ..] = self.strides;
        let [ph, ..] = self.heights;
        let (rx, ry) = (x as i64 + dx, y as i64 + dy);
        // As [`Reference::sad`] reads its rows.
        let across = rx >= 0 && rx as usize + n <= pw;
        let last = (ph as i64 - 1).max(0);
        let mut total = 0u32;
        for i in (2..n).step_by(4) {
            let src = source.row(x, y + i, n).iter().skip(2).step_by(4);
            if across {
                let row = (ry + i as i64).clamp(0, last) as usize;
                let start = row * stride + rx as usize;
                let line = plane.get(start..start + n).unwrap_or(&[]);
                for (&s, &r) in src.zip(line.iter().skip(2).step_by(4)) {
                    total += u32::from(s.abs_diff(r));
                }
            } else {
                for (j, &s) in src.enumerate() {
                    let r = self.at(0, rx + 2 + 4 * j as i64, ry + i as i64);
                    total += u32::from(s).abs_diff(r as u32);
                }
            }
        }
        u64::from(total)
    }
}
