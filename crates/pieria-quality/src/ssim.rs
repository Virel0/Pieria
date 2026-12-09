//! SSIM with the Gaussian window of Wang, Bovik, Sheikh and Simoncelli, "Image Quality
//! Assessment: From Error Visibility to Structural Similarity" (IEEE Transactions on Image
//! Processing, 2004), section III.B: an 11×11 circular-symmetric Gaussian weighting function of
//! standard deviation 1.5 samples, normalized to unit sum, at every place it fits wholly inside
//! the plane, and the mean of the index over those places (equation 17).
//!
//! The weights are a product of one 11-tap Gaussian across and one down, so each weighted sum
//! is taken in two passes of 11 taps rather than one of 121: across each row as it comes, into
//! a ring of the last 11 rows' results, then down those 11 rows.

use crate::constants;

/// The window's side, in samples.
pub(crate) const SIDE: usize = 11;

/// The five weighted sums per place: x, y, x², y² and xy.
const SUMS: usize = 5;

/// Bytes of memory per luma column the ring of rows takes, for [`Layout`](crate::Layout)'s
/// check against the limits.
pub(crate) const WORK_PER_COLUMN: u64 = (SIDE * SUMS * size_of::<f64>()) as u64;

/// The 11 taps of a Gaussian of standard deviation 1.5, `exp(-i² / 4.5)` for `i` from −5 to 5,
/// each divided by their sum, so the 121 weights of the window, the products of two taps, sum
/// to 1 as section III.B asks. `taps_are_the_gaussian` works them out again.
pub(crate) const TAPS: [f64; SIDE] = [
    0.001_028_380_084_479_11,
    0.007_598_758_135_239_185,
    0.036_000_772_128_430_83,
    0.109_360_689_509_700_02,
    0.213_005_537_711_253_7,
    0.266_011_724_861_794_36,
    0.213_005_537_711_253_7,
    0.109_360_689_509_700_02,
    0.036_000_772_128_430_83,
    0.007_598_758_135_239_185,
    0.001_028_380_084_479_11,
];

/// Memory for one plane's work, kept from one frame to the next.
#[derive(Debug, Clone, Default)]
pub(crate) struct Gaussian {
    /// One row's samples and products, five rows of `width` values: x, y, x², y², xy.
    line: Vec<f64>,
    /// The last [`SIDE`] rows' sums across, each five rows of `width − 10` values.
    ring: Vec<f64>,
    /// The sums down for the row of places being scored, five rows of `width − 10` values.
    sums: Vec<f64>,
}

impl Gaussian {
    /// The mean SSIM of the places in a `width` × `height` plane of `bits`-bit samples, `a`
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
        let n = width - (SIDE - 1);
        let (c1, c2) = constants(bits);
        self.line.resize(SUMS * width, 0.0);
        self.ring.resize(SIDE * SUMS * n, 0.0);
        self.sums.resize(SUMS * n, 0.0);
        let mut total = 0.0;
        for (y, (ra, rb)) in a.chunks_exact(width).zip(b.chunks_exact(width)).enumerate() {
            let slot = self
                .ring
                .get_mut((y % SIDE) * SUMS * n..)?
                .get_mut(..SUMS * n)?;
            across(&mut self.line, slot, ra, rb, width, n);
            if y + 1 >= SIDE {
                down(&mut self.sums, &self.ring, y + 1 - SIDE, n);
                total += row_total(&self.sums, n, c1, c2);
            }
        }
        Some(total / (n * (height - (SIDE - 1))) as f64)
    }
}

/// Fills `slot` with one row's five sums across, from its samples `ra` and `rb`.
fn across(line: &mut [f64], slot: &mut [f64], ra: &[u16], rb: &[u16], width: usize, n: usize) {
    let mut rows = line.chunks_exact_mut(width);
    if let (Some(x), Some(y), Some(xx), Some(yy), Some(xy)) = (
        rows.next(),
        rows.next(),
        rows.next(),
        rows.next(),
        rows.next(),
    ) {
        let values = x.iter_mut().zip(y.iter_mut()).zip(xx.iter_mut());
        let products = yy.iter_mut().zip(xy.iter_mut());
        for ((((x, y), xx), (yy, xy)), (&a, &b)) in values.zip(products).zip(ra.iter().zip(rb)) {
            let (a, b) = (f64::from(a), f64::from(b));
            (*x, *y, *xx, *yy, *xy) = (a, b, a * a, b * b, a * b);
        }
    }
    for (from, to) in line.chunks_exact(width).zip(slot.chunks_exact_mut(n)) {
        let taps: [&[f64]; SIDE] = std::array::from_fn(|k| from.get(k..).unwrap_or_default());
        weigh(to, &taps);
    }
}

/// Fills `sums` with the sums down the ring's rows for the row of places `r`.
fn down(sums: &mut [f64], ring: &[f64], r: usize, n: usize) {
    for (q, to) in sums.chunks_exact_mut(n).enumerate() {
        let rows: [&[f64]; SIDE] = std::array::from_fn(|k| {
            let start = (((r + k) % SIDE) * SUMS + q) * n;
            ring.get(start..start + n).unwrap_or_default()
        });
        weigh(to, &rows);
    }
}

/// How many places [`weigh`] sums at once, in registers.
const LANES: usize = 8;

/// Sets each `to[i]` to the sum over `k` of `TAPS[k] · from[k][i]`, adding in order of `k`
/// from 0, so every place's sum is rounded the same way whatever its position. Rows shorter
/// than `to` count as 0 past their end; the callers' never are.
fn weigh(to: &mut [f64], from: &[&[f64]; SIDE]) {
    let (chunks, rest) = to.as_chunks_mut::<LANES>();
    let done = chunks.len() * LANES;
    for (c, chunk) in chunks.iter_mut().enumerate() {
        let at = c * LANES;
        // Summed in a local array, which the compiler keeps in registers.
        let mut sum = [0.0; LANES];
        for (&tap, row) in TAPS.iter().zip(from) {
            let lanes = row
                .get(at..at + LANES)
                .and_then(|r| <&[f64; LANES]>::try_from(r).ok());
            for (s, &v) in sum.iter_mut().zip(lanes.into_iter().flatten()) {
                *s += tap * v;
            }
        }
        *chunk = sum;
    }
    for (i, to) in rest.iter_mut().enumerate() {
        *to = 0.0;
        for (&tap, row) in TAPS.iter().zip(from) {
            *to += tap * row.get(done + i).copied().unwrap_or_default();
        }
    }
}

/// The sum of the SSIM index over a row of places, from their five weighted sums.
fn row_total(sums: &[f64], n: usize, c1: f64, c2: f64) -> f64 {
    let mut rows = sums.chunks_exact(n);
    let (Some(x), Some(y), Some(xx), Some(yy), Some(xy)) = (
        rows.next(),
        rows.next(),
        rows.next(),
        rows.next(),
        rows.next(),
    ) else {
        return 0.0;
    };
    let mut total = 0.0;
    let means = x.iter().zip(y);
    let squares = xx.iter().zip(yy).zip(xy);
    for ((&mx, &my), ((&sxx, &syy), &sxy)) in means.zip(squares) {
        total += crate::index(mx, my, sxx - mx * mx, syy - my * my, sxy - mx * my, c1, c2);
    }
    total
}

#[cfg(test)]
mod tests;
