//! The DCT-IV of 128 lines the inverse MDCT reduces to, `z[m] = Σ x[k]·cos(π/128 (m + ½)(k + ½))`,
//! through a complex FFT of 64 points, for four spectra side by side.
//!
//! Lines 2n and 127 − 2n make the complex value `v[n] = (x[2n] + i·x[127 − 2n])·e^(−iπ(4n + 1)/512)`;
//! the FFT `V[k] = Σ v[n]·e^(−2πink/64)`, turned by `e^(−iπk/128)`, holds `z[2k]` as its real part
//! and `z[127 − 2k]` as its imaginary part negated. The FFT takes its input in bit-reversed
//! order and joins transforms of 1, 2, 4, ... 32 points into ones of twice that, two joins in
//! each pass over the values: the first two with the turn of the input, whose twiddles are 1
//! and −i, and the last two with the turn of the output.
//!
//! Each value is an array of four lanes, one for each spectrum, so that every operation runs on
//! the four at once, which the compiler vectorizes. Every lane goes through the same operations
//! in the same order, and the compiler neither reorders nor fuses floating-point arithmetic
//! unless asked, so a spectrum's lines are the same, bit for bit, whatever runs beside it.

use super::LINES;

/// Points of the complex FFT.
const POINTS: usize = LINES / 2;
/// A quarter of them: the values each pass takes four at a time.
const QUARTER: usize = POINTS / 4;

/// Spectra a transform runs side by side: four fill a vector register of x86-64's SSE2 and of
/// aarch64's NEON.
pub(super) const LANES: usize = 4;

/// A value of each spectrum.
type V = [f32; LANES];
/// A complex value of each spectrum.
type C = (V, V);

/// The transform's tables, and room for its values, which each run fills before it reads them.
#[derive(Debug, Clone)]
pub(super) struct Dct4 {
    /// The tables.
    tables: Tables,
    /// The spectra's lines side by side, then the output's.
    lines: [V; LINES],
    /// The FFT's values.
    re: [V; POINTS],
    im: [V; POINTS],
}

/// The transform's tables.
#[derive(Debug, Clone)]
struct Tables {
    /// For each place of the FFT's input, the pair `n` that goes there (the place with its 6
    /// bits reversed) and `e^(−iπ(4n + 1)/512)`.
    pre: [[(usize, f32, f32); 4]; QUARTER],
    /// `e^(−iπk/128)` for output `k`.
    post: [(f32, f32); POINTS],
    /// From `span` to `2 · span − 1`, the twiddles `e^(−iπj/span)` of the join of transforms of
    /// `span` points.
    twiddles: [(f32, f32); POINTS],
}

/// The cosine and sine of `angle`, rounded to single precision.
fn turn(angle: f64) -> (f32, f32) {
    (angle.cos() as f32, angle.sin() as f32)
}

impl Dct4 {
    /// The tables, from double precision.
    pub(super) fn new() -> Self {
        use std::f64::consts::PI;
        let bits = POINTS.trailing_zeros();
        let pre = std::array::from_fn(|q| {
            std::array::from_fn(|t| {
                let n = (4 * q + t).reverse_bits() >> (usize::BITS - bits);
                let (c, s) = turn(-PI * (4 * n + 1) as f64 / (4 * LINES) as f64);
                (n, c, s)
            })
        });
        let post = std::array::from_fn(|k| turn(-PI * k as f64 / LINES as f64));
        let twiddles = std::array::from_fn(|i| {
            let span = 1usize << i.max(1).ilog2();
            turn(-PI * i.saturating_sub(span) as f64 / span as f64)
        });
        Self {
            tables: Tables {
                pre,
                post,
                twiddles,
            },
            lines: [[0.0; LANES]; LINES],
            re: [[0.0; LANES]; POINTS],
            im: [[0.0; LANES]; POINTS],
        }
    }

    /// The DCT-IV of each of `x`'s spectra into the same one of `z`.
    #[inline]
    pub(super) fn run(&mut self, x: &[[f32; LINES]; LANES], z: &mut [[f32; LINES]; LANES]) {
        let Self {
            tables,
            lines,
            re,
            im,
        } = self;
        // The spectra's lines side by side.
        let [x0, x1, x2, x3] = x;
        let blocks = x0.as_chunks::<4>().0.iter().zip(x1.as_chunks::<4>().0);
        let blocks = blocks.zip(x2.as_chunks::<4>().0.iter().zip(x3.as_chunks::<4>().0));
        for (out, ((a, b), (c, d))) in lines.as_chunks_mut::<4>().0.iter_mut().zip(blocks) {
            *out = transpose([*a, *b, *c, *d]);
        }
        tables.first(lines, re, im);
        tables.middle(re, im);
        tables.last(re, im, lines);
        let [z0, z1, z2, z3] = z;
        let blocks = z0
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(z1.as_chunks_mut::<4>().0);
        let blocks = blocks.zip(
            z2.as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(z3.as_chunks_mut::<4>().0),
        );
        for (block, ((a, b), (c, d))) in lines.as_chunks::<4>().0.iter().zip(blocks) {
            [*a, *b, *c, *d] = transpose(*block);
        }
    }
}

impl Tables {
    /// The input's values, lines 2n and 127 − 2n turned, put in bit-reversed order four at a
    /// time and joined into transforms of 2, then 4 points: `a + b` and `a − b` of each two, then
    /// `p + q` and `p − q` of the sums and of the differences, the second differences turned by
    /// −i first.
    #[inline]
    fn first(&self, lines: &[V; LINES], re: &mut [V; POINTS], im: &mut [V; POINTS]) {
        let quads = re
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(im.as_chunks_mut::<4>().0);
        for ((r, i), pre) in quads.zip(&self.pre) {
            let [(r0, i0), (r1, i1), (r2, i2), (r3, i3)] =
                pre.map(
                    |(n, c, s)| match (lines.get(2 * n), lines.get(LINES - 1 - 2 * n)) {
                        (Some(&a), Some(&b)) => times((a, b), (c, s)),
                        _ => ([0.0; LANES], [0.0; LANES]),
                    },
                );
            let (ar, ai, br, bi) = (add(r0, r1), add(i0, i1), sub(r0, r1), sub(i0, i1));
            let (cr, ci, dr, di) = (add(r2, r3), add(i2, i3), sub(r2, r3), sub(i2, i3));
            *r = [add(ar, cr), add(br, di), sub(ar, cr), sub(br, di)];
            *i = [add(ai, ci), sub(bi, dr), sub(ai, ci), add(bi, dr)];
        }
    }

    /// The joins into transforms of 8, then 16 points.
    #[inline]
    fn middle(&self, re: &mut [V; POINTS], im: &mut [V; POINTS]) {
        const S: usize = 4;
        let (Some(first), Some(low), Some(high)) = (
            self.twiddles.get(S..2 * S),
            self.twiddles.get(2 * S..3 * S),
            self.twiddles.get(3 * S..4 * S),
        ) else {
            return;
        };
        let groups = re.as_chunks_mut::<{ 4 * S }>().0.iter_mut();
        for (re, im) in groups.zip(im.as_chunks_mut::<{ 4 * S }>().0) {
            let [r0, r1, r2, r3] = quarters(re, S);
            let [i0, i1, i2, i3] = quarters(im, S);
            let values = r0
                .iter_mut()
                .zip(i0.iter_mut())
                .zip(r1.iter_mut().zip(i1.iter_mut()));
            let values = values.zip(r2.iter_mut().zip(i2.iter_mut()).zip(r3.iter_mut().zip(i3)));
            let turns = first.iter().zip(low).zip(high);
            for ((((r0, i0), (r1, i1)), ((r2, i2), (r3, i3))), ((&w, &w2), &w3)) in
                values.zip(turns)
            {
                let [a, b, c, d] =
                    joined([(*r0, *i0), (*r1, *i1), (*r2, *i2), (*r3, *i3)], w, w2, w3);
                (*r0, *i0, *r1, *i1, *r2, *i2, *r3, *i3) = (a.0, a.1, b.0, b.1, c.0, c.1, d.0, d.1);
            }
        }
    }

    /// The joins into transforms of 32, then 64 points, and the output: output k turned, its
    /// real part to line 2k and its imaginary part negated to line 127 − 2k, the second of pair
    /// 63 − k. A pass takes outputs j, j + 16, j + 32 and j + 48 together with 15 − j, 31 − j,
    /// 47 − j and 63 − j, which make the same pairs.
    #[inline]
    fn last(&self, re: &[V; POINTS], im: &[V; POINTS], lines: &mut [V; LINES]) {
        let (Some(first), Some(low), Some(high)) = (
            self.twiddles.get(QUARTER..2 * QUARTER),
            self.twiddles.get(2 * QUARTER..3 * QUARTER),
            self.twiddles.get(3 * QUARTER..POINTS),
        ) else {
            return;
        };
        // Outputs j, j + 16, j + 32 and j + 48 of the joins.
        let output = |j: usize| -> Option<[C; 4]> {
            let value = |q: usize| Some((*re.get(q * QUARTER + j)?, *im.get(q * QUARTER + j)?));
            let (w, w2, w3) = (*first.get(j)?, *low.get(j)?, *high.get(j)?);
            Some(joined(
                [value(0)?, value(1)?, value(2)?, value(3)?],
                w,
                w2,
                w3,
            ))
        };
        let (pairs, _) = lines.as_chunks_mut::<2>();
        for j in 0..QUARTER / 2 {
            let (Some(a), Some(b)) = (output(j), output(QUARTER - 1 - j)) else {
                continue;
            };
            let k = [j, j + QUARTER, j + 2 * QUARTER, j + 3 * QUARTER];
            let m = k.map(|k| k + QUARTER - 1 - 2 * j);
            let (a, b) = (self.turned(a, k), self.turned(b, m));
            // Output k[t] pairs with output 63 − k[t] = m[3 − t].
            for (((&(ar, ai), &(br, bi)), &ka), &mb) in
                a.iter().zip(b.iter().rev()).zip(&k).zip(m.iter().rev())
            {
                if let Some(pair) = pairs.get_mut(ka) {
                    *pair = [ar, bi];
                }
                if let Some(pair) = pairs.get_mut(mb) {
                    *pair = [br, ai];
                }
            }
        }
    }

    /// Outputs `k` turned by `e^(−iπk/128)`, the imaginary parts negated.
    #[inline(always)]
    fn turned(&self, v: [C; 4], k: [usize; 4]) -> [C; 4] {
        let mut out = v;
        for (o, k) in out.iter_mut().zip(k) {
            let (c, s) = self.post.get(k).copied().unwrap_or((0.0, 0.0));
            let (r, mut i) = times(*o, (c, s));
            for i in &mut i {
                *i = -*i;
            }
            *o = (r, i);
        }
        out
    }
}

/// Two joins of four values: `a` and `b`, and `c` and `d`, with twiddle `w`, then the first of
/// each with `w2` and the second of each with `w3`.
#[inline(always)]
fn joined([a, b, c, d]: [C; 4], w: (f32, f32), w2: (f32, f32), w3: (f32, f32)) -> [C; 4] {
    let (a, b) = butterfly(a, b, w);
    let (c, d) = butterfly(c, d, w);
    let (a, c) = butterfly(a, c, w2);
    let (b, d) = butterfly(b, d, w3);
    [a, b, c, d]
}

/// `x` plus and minus `y` turned by `w`.
#[inline(always)]
fn butterfly(x: C, y: C, w: (f32, f32)) -> (C, C) {
    let (tr, ti) = times(y, w);
    ((add(x.0, tr), add(x.1, ti)), (sub(x.0, tr), sub(x.1, ti)))
}

/// `x` times `(c, s)`, as complex numbers: `(re·c − im·s, re·s + im·c)`.
#[inline(always)]
fn times(x: C, (c, s): (f32, f32)) -> C {
    (
        sub(scale(x.0, c), scale(x.1, s)),
        add(scale(x.0, s), scale(x.1, c)),
    )
}

/// The 4 × 4 values of `m` with rows and columns swapped.
#[inline(always)]
fn transpose(m: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let [
        [a0, a1, a2, a3],
        [b0, b1, b2, b3],
        [c0, c1, c2, c3],
        [d0, d1, d2, d3],
    ] = m;
    [
        [a0, b0, c0, d0],
        [a1, b1, c1, d1],
        [a2, b2, c2, d2],
        [a3, b3, c3, d3],
    ]
}

/// `data` cut into four parts of `span`.
#[inline(always)]
fn quarters<T>(data: &mut [T], span: usize) -> [&mut [T]; 4] {
    let (a, rest) = data.split_at_mut(span);
    let (b, rest) = rest.split_at_mut(span);
    let (c, d) = rest.split_at_mut(span);
    [a, b, c, d]
}

/// `a` times `c`, lane by lane.
#[inline(always)]
fn scale(mut a: V, c: f32) -> V {
    for a in &mut a {
        *a *= c;
    }
    a
}

/// `a` plus `b`, lane by lane.
#[inline(always)]
fn add(mut a: V, b: V) -> V {
    for (a, b) in a.iter_mut().zip(b) {
        *a += b;
    }
    a
}

/// `a` minus `b`, lane by lane.
#[inline(always)]
fn sub(mut a: V, b: V) -> V {
    for (a, b) in a.iter_mut().zip(b) {
        *a -= b;
    }
    a
}

#[cfg(test)]
mod tests;
