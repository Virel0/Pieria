//! From dequantized lines to subband samples (`docs/observations/mp3-synthesis.md`): alias
//! reduction between long blocks' subbands, the inverse MDCT of each subband (18 lines into 36
//! samples, or three short windows of 6 into 12), the window of the block type, the overlap
//! with the granule before, and the negation of odd subbands' odd slots.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::lanes::{C, V, add, cmul, dft3, mul, neg, splat};
use crate::tables::synthesis::ALIAS;

/// Windows and transform tables, made once.
struct Shapes {
    /// The 36-sample windows of block types 0 to 3 (type 2's is unused).
    long: [[f32; 36]; 4],
    short: [f32; 12],
    /// The 18-point DCT-IV's twiddles (`dct4_18`): e^(-i pi (n + 1/4) / 18) before its
    /// nine-point DFT, e^(-2 pi i m / 9) for m of 1, 2 and 4 inside it, e^(-i pi k / 18) after.
    pre: [(f32, f32); 9],
    inner: [(f32, f32); 3],
    post: [(f32, f32); 9],
    /// cos(pi/6 (k + 1/2)(m + 1/2)): the 6-point DCT-IV.
    dct6: [[f32; 6]; 6],
    /// The alias butterflies' (cs, ca).
    alias: [(f32, f32); 8],
}

fn sine(n: usize, t: usize) -> f32 {
    (PI / n as f64 * (t as f64 + 0.5)).sin() as f32
}

fn shapes() -> &'static Shapes {
    static SHAPES: OnceLock<Shapes> = OnceLock::new();
    SHAPES.get_or_init(|| {
        // Start: the long rise, flat, the short window's fall, zeros. Stop: the reverse.
        let window = |f: fn(usize) -> f32| {
            let mut w = [0.0f32; 36];
            for (t, v) in w.iter_mut().enumerate() {
                *v = f(t);
            }
            w
        };
        let long = [
            window(|t| sine(36, t)),
            window(|t| match t {
                0..18 => sine(36, t),
                18..24 => 1.0,
                24..30 => sine(12, t - 18),
                _ => 0.0,
            }),
            window(|t| sine(36, t)),
            window(|t| match t {
                0..6 => 0.0,
                6..12 => sine(12, t - 6),
                12..18 => 1.0,
                _ => sine(36, t),
            }),
        ];
        let mut short = [0.0f32; 12];
        for (t, w) in short.iter_mut().enumerate() {
            *w = sine(12, t);
        }
        let turn = |angle: f64| (angle.cos() as f32, -angle.sin() as f32);
        let pre = std::array::from_fn(|n| turn(PI * (n as f64 + 0.25) / 18.0));
        let inner = [1.0, 2.0, 4.0].map(|m| turn(2.0 * PI * m / 9.0));
        let post = std::array::from_fn(|k| turn(PI * k as f64 / 18.0));
        let mut dct6 = [[0.0f32; 6]; 6];
        for (k, row) in dct6.iter_mut().enumerate() {
            for (m, c) in row.iter_mut().enumerate() {
                *c = (PI / 6.0 * (k as f64 + 0.5) * (m as f64 + 0.5)).cos() as f32;
            }
        }
        let alias = ALIAS.map(|c| {
            let cs = 1.0 / (1.0 + c * c).sqrt();
            (cs as f32, (c * cs) as f32)
        });
        Shapes {
            long,
            short,
            pre,
            inner,
            post,
            dct6,
            alias,
        }
    })
}

/// The long windows of block types 0 to 3 and the short window, for the encoder's forward
/// transform.
pub(crate) fn windows() -> (&'static [[f32; 36]; 4], &'static [f32; 12]) {
    let s = shapes();
    (&s.long, &s.short)
}

/// The alias butterflies' (cs, ca), for the encoder to undo them.
pub(crate) fn butterflies() -> &'static [(f32, f32); 8] {
    &shapes().alias
}

/// Alias reduction across the subband edges below `subbands` (all 32 for long blocks, the
/// first two of a mixed block).
pub(crate) fn alias(lines: &mut [f32; 576], subbands: usize) {
    let butterflies = &shapes().alias;
    for edge in 1..subbands.min(32) {
        let (low, high) = lines.split_at_mut(18 * edge);
        let lower = low.iter_mut().rev().take(8);
        let upper = high.iter_mut().take(8);
        for ((a, b), &(cs, ca)) in lower.zip(upper).zip(butterflies) {
            let (x, y) = (*a, *b);
            *a = x * cs - y * ca;
            *b = y * cs + x * ca;
        }
    }
}

/// One channel's IMDCT state: each subband's second half from the granule before, by groups of
/// four subbands (subband 4g + j is group g's lane j), then by sample.
#[derive(Debug, Clone)]
pub(crate) struct Hybrid {
    overlap: [[V; 18]; 8],
}

impl Default for Hybrid {
    fn default() -> Self {
        Self {
            overlap: [[[0.0; 4]; 18]; 8],
        }
    }
}

/// Odd subbands' odd slots are negated: a group's lanes in an odd slot.
const ODD_SLOT: V = [1.0, -1.0, 1.0, -1.0];

impl Hybrid {
    /// Turns one granule's lines (short blocks' already in subband order: each subband's three
    /// windows of six) into 18 slots of 32 subband samples. `long_subbands` of them are long
    /// blocks of `block_type`'s window; the rest are short. Four subbands go through the long
    /// transform at a time.
    pub(crate) fn granule(
        &mut self,
        lines: &[f32; 576],
        block_type: u8,
        long_subbands: usize,
        out: &mut [[f32; 32]; 18],
    ) {
        let s = shapes();
        let window = s.long.get(usize::from(block_type)).unwrap_or(&s.long[0]);
        let groups = lines
            .as_chunks::<72>()
            .0
            .iter()
            .zip(self.overlap.iter_mut());
        // Each group's first half, every lane written afresh.
        let mut first = [[0.0f32; 4]; 18];
        for (g, (group, overlap)) in groups.enumerate() {
            let [a, b, c, d] = group.as_chunks::<18>().0 else {
                continue;
            };
            let long = long_subbands.saturating_sub(4 * g).min(4);
            let mut x = [[0.0f32; 4]; 18];
            for ((((v, a), b), c), d) in x.iter_mut().zip(a).zip(b).zip(c).zip(d) {
                *v = [*a, *b, *c, *d];
            }
            // Short blocks' lanes need their overlap as it was.
            let before = (long < 4).then_some(*overlap);
            if long > 0 && x.iter().flatten().any(|&v| v != 0.0) {
                imdct36(&x, window, &mut first, overlap);
            } else {
                // Nothing new: the overlap alone, and nothing to carry.
                for (f, o) in first.iter_mut().zip(overlap.iter_mut()) {
                    *f = *o;
                    *o = [0.0; 4];
                }
            }
            if let Some(before) = &before {
                for (j, coefs) in [a, b, c, d].into_iter().enumerate().skip(long) {
                    short_lane(coefs, &s.short, j, before, &mut first, overlap);
                }
            }
            for (t, (slot, &f)) in out.iter_mut().zip(&first).enumerate() {
                if let Some(dst) = slot.as_chunks_mut::<4>().0.get_mut(g) {
                    *dst = if t % 2 == 1 { mul(f, ODD_SLOT) } else { f };
                }
            }
        }
    }
}

/// The 18-point DCT-IV z(k) = sum over m of x(m) cos(pi/18 (m + 1/2)(k + 1/2)) in each lane,
/// through a nine-point complex DFT: c(n) = (x(2n) + i x(17 - 2n)) e^(-i pi (n + 1/4) / 18),
/// Z its DFT (as three-point DFTs of three-point DFTs), Y(k) = Z(k) e^(-i pi k / 18), and z(2k)
/// = Re Y(k), z(17 - 2k) = -Im Y(k).
fn dct4_18(x: &[V; 18]) -> [V; 18] {
    let s = shapes();
    let pairs = x.as_chunks::<2>().0;
    let mut c: [C; 9] = [([0.0; 4], [0.0; 4]); 9];
    for ((c, p), (q, w)) in c.iter_mut().zip(pairs).zip(pairs.iter().rev().zip(&s.pre)) {
        *c = cmul((p[0], q[1]), *w);
    }
    let [c0, c1, c2, c3, c4, c5, c6, c7, c8] = c;
    // n = 3 n1 + n2 and k = k1 + 3 k2: a DFT over n1 for each n2, twiddled by
    // e^(-2 pi i n2 k1 / 9), then a DFT over n2 for each k1.
    let [a0, a3, a6] = dft3(c0, c3, c6);
    let [a1, a4, a7] = dft3(c1, c4, c7);
    let [a2, a5, a8] = dft3(c2, c5, c8);
    let [w1, w2, w4] = s.inner;
    let [z0, z3, z6] = dft3(a0, a1, a2);
    let [z1, z4, z7] = dft3(a3, cmul(a4, w1), cmul(a5, w2));
    let [z2, z5, z8] = dft3(a6, cmul(a7, w2), cmul(a8, w4));
    let mut y = [z0, z1, z2, z3, z4, z5, z6, z7, z8];
    for (y, w) in y.iter_mut().zip(&s.post) {
        *y = cmul(*y, *w);
    }
    let mut out = [[0.0f32; 4]; 18];
    let pairs = out.as_chunks_mut::<2>().0;
    for (p, y) in pairs.iter_mut().zip(&y) {
        p[0] = y.0;
    }
    for (p, y) in pairs.iter_mut().rev().zip(&y) {
        p[1] = neg(y.1);
    }
    out
}

/// The 36-point inverse MDCT y(t) = sum over m of x(m) cos(pi/72 (2t + 19)(2m + 1)) in each
/// lane, windowed, from the 18-point DCT-IV z: y(t) = z(t + 9) below 9, -z(26 - t) to 27, and
/// -z(t - 27) above. The first 18 samples plus `tail` (the granule before's second half) go to
/// `first`, and the second 18 become `tail`.
fn imdct36(x: &[V; 18], window: &[f32; 36], first: &mut [V; 18], tail: &mut [V; 18]) {
    let z = dct4_18(x);
    let (low, high) = z.split_at(9);
    let y1 = high
        .iter()
        .copied()
        .chain(high.iter().rev().map(|&v| neg(v)));
    let y2 = low.iter().rev().chain(low).map(|&v| neg(v));
    let (w1, w2) = window.split_at(18);
    for ((((f, t), a), b), (wa, wb)) in first
        .iter_mut()
        .zip(tail.iter_mut())
        .zip(y1)
        .zip(y2)
        .zip(w1.iter().zip(w2))
    {
        *f = add(mul(a, splat(*wa)), *t);
        *t = mul(b, splat(*wb));
    }
}

/// The windowless long transform of `x` scaled by each of `scales`, one lane each, from no
/// overlap: for `twins.rs`.
pub(crate) fn lanes_transform(x: &[f32; 18], scales: [f32; 4]) -> [[f32; 36]; 4] {
    let lanes: [V; 18] = x.map(|v| scales.map(|s| v * s));
    let (mut first, mut tail) = ([[0.0f32; 4]; 18], [[0.0f32; 4]; 18]);
    imdct36(&lanes, &[1.0; 36], &mut first, &mut tail);
    let mut out = [[0.0f32; 36]; 4];
    for (t, v) in first.iter().chain(&tail).enumerate() {
        for (lane, &s) in out.iter_mut().zip(v) {
            if let Some(o) = lane.get_mut(t) {
                *o = s;
            }
        }
    }
    out
}

/// Lane `j` of a group as short blocks: its overlap from `overlap`, its samples into `first`
/// and `tail`.
fn short_lane(
    coefs: &[f32; 18],
    window: &[f32; 12],
    j: usize,
    overlap: &[V; 18],
    first: &mut [V; 18],
    tail: &mut [V; 18],
) {
    let mut before = [0.0f32; 18];
    for (b, v) in before.iter_mut().zip(overlap) {
        *b = v.get(j).copied().unwrap_or(0.0);
    }
    let mut now = [0.0f32; 18];
    if coefs.iter().any(|&v| v != 0.0) {
        short_blocks(coefs, window, &mut now, &mut before);
    } else {
        now = before;
        before = [0.0; 18];
    }
    for ((f, t), (n, b)) in first
        .iter_mut()
        .zip(tail.iter_mut())
        .zip(now.iter().zip(before))
    {
        if let (Some(f), Some(t)) = (f.get_mut(j), t.get_mut(j)) {
            *f = *n;
            *t = b;
        }
    }
}

/// A subband of short blocks: each of the three windows of six lines through `imdct12`, at
/// samples 6 + 6w of the 36, added to the overlap as `imdct36` does.
fn short_blocks(x: &[f32; 18], window: &[f32; 12], first: &mut [f32; 18], tail: &mut [f32; 18]) {
    let mut y = [0.0f32; 36];
    for (w, part) in x.as_chunks::<6>().0.iter().enumerate() {
        imdct12(
            part,
            window,
            y.get_mut(6 + 6 * w..18 + 6 * w).unwrap_or(&mut []),
        );
    }
    let (y1, y2) = y.split_at(18);
    for ((f, a), b) in first.iter_mut().zip(y1).zip(tail.iter()) {
        *f = a + b;
    }
    tail.copy_from_slice(y2);
}

/// The 12-point inverse MDCT y(t) = sum over m of x(m) cos(pi/24 (2t + 7)(2m + 1)), windowed
/// and added into `y` (12 samples), from the 6-point DCT-IV likewise: z(t + 3) below 3,
/// -z(8 - t) to 9, -z(t - 9) above.
fn imdct12(x: &[f32], window: &[f32; 12], y: &mut [f32]) {
    let mut z = [0.0f32; 6];
    for (&v, column) in x.iter().zip(&shapes().dct6) {
        if v != 0.0 {
            for (zk, c) in z.iter_mut().zip(column) {
                *zk += v * c;
            }
        }
    }
    for (t, (out, w)) in y.iter_mut().zip(window).enumerate() {
        let v = match t {
            0..3 => z.get(t + 3).copied().unwrap_or(0.0),
            3..9 => -z.get(8 - t).copied().unwrap_or(0.0),
            _ => -z.get(t - 9).copied().unwrap_or(0.0),
        };
        *out += v * w;
    }
}

#[cfg(test)]
mod tests;
