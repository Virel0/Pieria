//! SSIM over 8×8 blocks, as tools commonly report it and as ffmpeg's `ssim` filter was found to
//! (`docs/observations/ssim.md`): the paper's equations 4 to 6 over a uniform 8×8 window,
//! means over its 64 samples and variances and covariance over 63, placed every 4 samples
//! across and down wherever it fits wholly inside the plane, and the mean of the index over
//! those places.
//!
//! Each window is four 4×4 blocks, so each block's sums are taken once and shared by the four
//! windows that hold it. Sums are whole numbers and exact; the index is worked out from them.

use crate::constants;

/// The window's side, in samples.
pub(crate) const SIDE: usize = 8;

/// A 4×4 block's sums: x, y, x², y² and xy.
type Sums = [u64; 5];

/// Memory for one plane's work, kept from one frame to the next.
#[derive(Debug, Clone, Default)]
pub(crate) struct Blocks {
    /// The sums of the row of blocks above, and of the row being summed.
    above: Vec<Sums>,
    row: Vec<Sums>,
}

impl Blocks {
    /// The mean SSIM over the windows of a `width` × `height` plane of `bits`-bit samples, `a`
    /// from the reference and `b` from the copy, each row after row; `None` if the window
    /// doesn't fit in the plane, or the planes aren't that size.
    pub(crate) fn plane(
        &mut self,
        a: &[u16],
        b: &[u16],
        width: usize,
        height: usize,
        bits: u32,
    ) -> Option<f64> {
        if width < SIDE || height < SIDE || a.len() != width * height || b.len() != a.len() {
            return None;
        }
        let (c1, c2) = constants(bits);
        let columns = width / 4;
        let mut total = 0.0;
        let rows_a = a.chunks_exact(4 * width);
        for (i, (ra, rb)) in rows_a.zip(b.chunks_exact(4 * width)).enumerate() {
            self.row.clear();
            self.row.resize(columns, [0; 5]);
            for (la, lb) in ra.chunks_exact(width).zip(rb.chunks_exact(width)) {
                sum_line(&mut self.row, la, lb);
            }
            if i > 0 {
                total += row_total(&self.above, &self.row, c1, c2);
            }
            std::mem::swap(&mut self.above, &mut self.row);
        }
        let places = (columns - 1) * (height / 4 - 1);
        Some(total / places as f64)
    }
}

/// Adds one line of samples to its row of blocks' sums.
fn sum_line(row: &mut [Sums], la: &[u16], lb: &[u16]) {
    let (xs, ys) = (la.as_chunks::<4>().0, lb.as_chunks::<4>().0);
    for ((sums, xs), ys) in row.iter_mut().zip(xs).zip(ys) {
        for (&x, &y) in xs.iter().zip(ys) {
            let (x, y) = (u64::from(x), u64::from(y));
            let [sx, sy, sxx, syy, sxy] = sums;
            *sx += x;
            *sy += y;
            *sxx += x * x;
            *syy += y * y;
            *sxy += x * y;
        }
    }
}

/// The sum of the index over the windows whose top half is in `above` and bottom in `row`.
fn row_total(above: &[Sums], row: &[Sums], c1: f64, c2: f64) -> f64 {
    let mut total = 0.0;
    for (top, bottom) in above.windows(2).zip(row.windows(2)) {
        let mut s = [0u64; 5];
        for block in top.iter().chain(bottom) {
            for (s, v) in s.iter_mut().zip(block) {
                *s += v;
            }
        }
        total += window(s, c1, c2);
    }
    total
}

/// The index for one window from its sums. With 64 samples, `64·Σx² − (Σx)²` is 64·63 times
/// the variance over 63, a whole number, held exactly for samples of up to 16 bits.
fn window([sx, sy, sxx, syy, sxy]: Sums, c1: f64, c2: f64) -> f64 {
    let n = (SIDE * SIDE) as u64;
    let scale = (n * (n - 1)) as f64;
    // Never below 0 (Cauchy–Schwarz); saturating all the same.
    let vx = (n * sxx).saturating_sub(sx * sx) as f64 / scale;
    let vy = (n * syy).saturating_sub(sy * sy) as f64 / scale;
    let cxy = (i128::from(n * sxy) - i128::from(sx * sy)) as f64 / scale;
    let (mx, my) = (sx as f64 / n as f64, sy as f64 / n as f64);
    crate::index(mx, my, vx, vy, cxy, c1, c2)
}
