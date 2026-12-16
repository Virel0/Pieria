//! The 64-band synthesis filter bank of X96 (ETSI TS 102 114, 6.2.3 and D.9): each time slot's
//! 64 subband samples become 64 PCM samples at twice the core's rate. The specification gives
//! its 1,024-tap filter but not its algorithm; this is C.3.6's for 32 bands taken to 64, every
//! size and angle doubled, which gives ffmpeg's output (`docs/observations/dts-extensions.md`).

pub(crate) mod coefficients;

/// Subbands, and PCM samples per time slot.
pub(crate) const BANDS: usize = 64;
/// Time slots of history the filter keeps: 1,024 taps over 64 samples a slot.
const SLOTS: usize = 16;
/// Half the bands: the size of the modulation's two halves.
const HALF: usize = BANDS / 2;

/// The 1,024 coefficients: coefficient 1,023 − i is the negative of i.
static TAPS: [f64; 1024] = {
    let mut out = [0.0; 1024];
    let mut i = 0;
    while i < 1024 {
        #[allow(
            clippy::indexing_slicing,
            reason = "a const block can't use get; i or 1,023 − i is under 512"
        )]
        let c = if i < 512 {
            coefficients::PROTOTYPE[i]
        } else {
            -coefficients::PROTOTYPE[1023 - i]
        };
        #[allow(clippy::indexing_slicing, reason = "i is under 1,024")]
        {
            out[i] = c;
        }
        i += 1;
    }
    out
};

/// The taps in the groups the filtering takes them in: group m's first half weighs slot 2m's
/// first sums, its second half slot 2m's second ones (C.3.6's `raZ` loops, by 128s).
type Taps = [[[f32; BANDS]; 2]; SLOTS / 2];

/// The cosine modulation's constants for 64 bands, with the taps. The modulation works in
/// `f64`: in `f32`, its sums stray from ffmpeg's output by up to 2e-5 on loud passages, where in
/// `f64` they keep within its own rounding (`docs/observations/dts-extensions.md`). The
/// filtering after it is as close in `f32`.
///
/// C.3.6 splits the modulation into a 32-point DCT-IV of the pair sums and a 32-point DCT-III of
/// the crossed sums. Each is split again the same way down to 8 points: a DCT-IV of n points into
/// a DCT-IV and a DCT-III of n/2 (C.3.6's own split), a DCT-III into two (Lee's), the same sums as
/// the direct ones (`tests.rs` checks them against C.3.6 as written) in a quarter of the work.
#[derive(Debug, Clone)]
pub(crate) struct Modulation {
    /// The 8-point DCT-IV and DCT-III, by i then k.
    dct4: [[f64; 8]; 8],
    dct3: [[f64; 8]; 8],
    /// By size, 16 and 32: the DCT-IV split's scales 1 / (2cos((2k + 1)π/4n)) and
    /// −1 / (2sin((2k + 1)π/4n)), and Lee's 1 / (2cos((2k + 1)π/2n)).
    sum: [[f64; 16]; 2],
    difference: [[f64; 16]; 2],
    lee: [[f64; 16]; 2],
    /// 0.25 / (2 cos((2k + 1)π/256)) and −0.25 / (2 sin((2k + 1)π/256)).
    outer: [[f64; HALF]; 2],
    taps: Box<Taps>,
}

impl Default for Modulation {
    fn default() -> Self {
        use std::f64::consts::PI;
        let k = |k: usize| (2 * k + 1) as f64;
        let mut taps: Box<Taps> = Box::new([[[0.0; BANDS]; 2]; SLOTS / 2]);
        for (m, group) in taps.iter_mut().enumerate() {
            for (half, row) in group.iter_mut().enumerate() {
                for (i, c) in row.iter_mut().enumerate() {
                    *c = TAPS.get(128 * m + 64 * half + i).copied().unwrap_or(0.0) as f32;
                }
            }
        }
        let by_size = |f: fn(f64, f64) -> f64| -> [[f64; 16]; 2] {
            [16.0, 32.0].map(|n| std::array::from_fn(|kk| f(k(kk), n)))
        };
        Self {
            dct4: std::array::from_fn(|i| {
                std::array::from_fn(|kk| ((2 * i + 1) as f64 * k(kk) * PI / 32.0).cos())
            }),
            dct3: std::array::from_fn(|i| {
                std::array::from_fn(|kk| (i as f64 * k(kk) * PI / 16.0).cos())
            }),
            sum: by_size(|k, n| 1.0 / (2.0 * (k * PI / (4.0 * n)).cos())),
            difference: by_size(|k, n| -1.0 / (2.0 * (k * PI / (4.0 * n)).sin())),
            lee: by_size(|k, n| 1.0 / (2.0 * (k * PI / (2.0 * n)).cos())),
            outer: [
                std::array::from_fn(|kk| 0.25 / (2.0 * (k(kk) * PI / 256.0).cos())),
                std::array::from_fn(|kk| -0.25 / (2.0 * (k(kk) * PI / 256.0).sin())),
            ],
            taps,
        }
    }
}

/// `x` and the sums C.3.6's split takes: of neighbouring pairs, and crossed (each even sample
/// plus the odd one before it).
fn split(x: &[f64]) -> ([f64; 16], [f64; 16]) {
    let (mut pairs, mut crossed) = ([0.0; 16], [0.0; 16]);
    let mut previous = 0.0;
    for ((p, c), two) in pairs.iter_mut().zip(&mut crossed).zip(x.as_chunks::<2>().0) {
        let [x0, x1] = *two;
        *p = x0 + x1;
        *c = x0 + previous;
        previous = x1;
    }
    (pairs, crossed)
}

/// An 8-point transform by `matrix` (by i then k) of `x` into `out`: each input's share added
/// to all eight outputs at once.
fn direct(matrix: &[[f64; 8]; 8], x: &[f64], out: &mut [f64]) {
    let mut acc = [0.0f64; 8];
    for (row, v) in matrix.iter().zip(x) {
        for (a, c) in acc.iter_mut().zip(row) {
            *a += c * v;
        }
    }
    for (o, a) in out.iter_mut().zip(acc) {
        *o = a;
    }
}

/// The row of a table by size, 16 or 32, for `n`.
fn row(table: &[[f64; 16]; 2], n: usize) -> &[f64; 16] {
    let [small, large] = table;
    if n > 16 { large } else { small }
}

impl Modulation {
    /// The DCT-IV of `x`, 8, 16 or 32 points, into `out`.
    fn dct4(&self, x: &[f64], out: &mut [f64]) {
        let n = x.len();
        if n <= 8 {
            return direct(&self.dct4, x, out);
        }
        let half = n / 2;
        let (pairs, crossed) = split(x);
        let (mut s, mut d) = ([0.0; 16], [0.0; 16]);
        self.dct4(pairs.get(..half).unwrap_or_default(), &mut s);
        self.dct3(crossed.get(..half).unwrap_or_default(), &mut d);
        let (sum, difference) = (row(&self.sum, n), row(&self.difference, n));
        let (low, high) = out.split_at_mut(half);
        let parts = s.iter().zip(&d).zip(sum.iter().zip(difference));
        for ((lo, hi), ((s, d), (cs, cd))) in low.iter_mut().zip(high.iter_mut().rev()).zip(parts) {
            *lo = cs * (s + d);
            *hi = cd * (s - d);
        }
    }

    /// The DCT-III of `x`, 8, 16 or 32 points, into `out`.
    fn dct3(&self, x: &[f64], out: &mut [f64]) {
        let n = x.len();
        if n <= 8 {
            return direct(&self.dct3, x, out);
        }
        let half = n / 2;
        let (mut even, mut odd) = ([0.0; 16], [0.0; 16]);
        let mut previous = 0.0;
        for ((e, o), two) in even.iter_mut().zip(&mut odd).zip(x.as_chunks::<2>().0) {
            let [x0, x1] = *two;
            *e = x0;
            *o = x1 + previous;
            previous = x1;
        }
        let (mut g, mut h) = ([0.0; 16], [0.0; 16]);
        self.dct3(even.get(..half).unwrap_or_default(), &mut g);
        self.dct3(odd.get(..half).unwrap_or_default(), &mut h);
        let lee = row(&self.lee, n);
        let (low, high) = out.split_at_mut(half);
        let parts = g.iter().zip(&h).zip(lee);
        for ((lo, hi), ((g, h), c)) in low.iter_mut().zip(high.iter_mut().rev()).zip(parts) {
            *lo = g + c * h;
            *hi = g - c * h;
        }
    }

    /// The cosine modulation of one slot's 64 subband samples. Kept out of line: inlined into
    /// the CLI's decoding, it compiled to code that made 96 kHz decoding half as slow again.
    #[inline(never)]
    fn run(&self, input: &[f32; BANDS]) -> [f64; BANDS] {
        let wide = input.map(f64::from);
        let (pairs, crossed) = {
            let (mut p, mut c) = ([0.0; HALF], [0.0; HALF]);
            let mut previous = 0.0;
            for ((p, c), two) in p.iter_mut().zip(&mut c).zip(wide.as_chunks::<2>().0) {
                let [x0, x1] = *two;
                *p = x0 + x1;
                *c = x0 + previous;
                previous = x1;
            }
            (p, c)
        };
        let (mut a, mut b) = ([0.0; HALF], [0.0; HALF]);
        self.dct4(&pairs, &mut a);
        self.dct3(&crossed, &mut b);
        let mut x = [0.0f64; BANDS];
        let (low, high) = x.split_at_mut(HALF);
        let [sum, difference] = &self.outer;
        let parts = a.iter().zip(&b).zip(sum.iter().zip(difference));
        for ((lo, hi), ((a, b), (cs, cd))) in low.iter_mut().zip(high.iter_mut().rev()).zip(parts) {
            *lo = cs * (a + b);
            *hi = cd * (a - b);
        }
        x
    }
}

/// What the filter takes from one slot's modulated samples x: x[i] − x[63 − i] for the first
/// half of its taps, and −x[i] − x[63 − i] for the second (C.3.6).
type Slot = [[f32; BANDS]; 2];

/// One channel's 64-band filter bank: what the last 16 slots give the filter, the newest at
/// `head`, and the half of the last slot's sums that belongs to the next.
#[derive(Debug, Clone)]
pub(crate) struct Synthesis {
    history: Box<[Slot; SLOTS]>,
    head: usize,
    carry: [f32; BANDS],
}

impl Default for Synthesis {
    fn default() -> Self {
        Self {
            history: Box::new([[[0.0; BANDS]; 2]; SLOTS]),
            head: 0,
            carry: [0.0; BANDS],
        }
    }
}

impl Synthesis {
    /// Turns each time slot of `slots` into 64 PCM samples in `out`, times `scale`.
    pub(crate) fn run(
        &mut self,
        m: &Modulation,
        slots: &[[f32; BANDS]],
        scale: f32,
        out: &mut [f32],
    ) {
        let scale = f64::from(scale);
        for (input, pcm) in slots.iter().zip(out.as_chunks_mut::<BANDS>().0) {
            let x = m.run(input);
            self.head = (self.head + SLOTS - 1) % SLOTS;
            if let Some([first, second]) = self.history.get_mut(self.head) {
                let pairs = x.iter().zip(x.iter().rev());
                for ((f, s), (a, b)) in first.iter_mut().zip(second.iter_mut()).zip(pairs) {
                    *f = (a - b) as f32;
                    *s = (-a - b) as f32;
                }
            }
            let mut now = self.carry;
            let mut next = [0.0f32; BANDS];
            // Only the even slots of history meet the filter: taps 128m to 128m + 127 take slot
            // 2m.
            for (pair, [c0, c1]) in m.taps.iter().enumerate() {
                let Some([first, second]) = self.history.get((self.head + 2 * pair) % SLOTS) else {
                    continue;
                };
                for (z, (c, f)) in now.iter_mut().zip(c0.iter().zip(first)) {
                    *z += c * f;
                }
                for (z, (c, s)) in next.iter_mut().zip(c1.iter().zip(second)) {
                    *z += c * s;
                }
            }
            for (o, z) in pcm.iter_mut().zip(now) {
                *o = (f64::from(z) * scale) as f32;
            }
            self.carry = next;
        }
    }
}

#[cfg(test)]
mod tests;
