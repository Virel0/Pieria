//! The 32-band synthesis filter bank (ETSI TS 102 114, C.3.6): each time slot's 32 subband
//! samples become 32 PCM samples, through a cosine modulation and one of the two 512-tap
//! interpolation filters of D.8, perfect reconstruction or not, as `FILTS` chooses.

mod coefficients;

/// Subbands, and PCM samples per time slot.
pub(crate) const BANDS: usize = 32;
/// Time slots of history the filter keeps: 512 taps over 32 samples a slot.
const SLOTS: usize = 16;

/// A filter's 512 coefficients as `f32`, in the 16 groups of 32 the filtering takes them in.
type Taps = [[f32; BANDS]; SLOTS];

/// The 512 coefficients of a filter from the first 256 that D.8 prints, as `f32`, in the 16
/// groups of 32 the filtering takes them in: coefficient 511 − i is the negative of i.
#[allow(
    clippy::indexing_slicing,
    reason = "a const fn can't use get; i runs over 0 to 511, and i or 511 − i is under 256"
)]
const fn taps(printed: &[f64; 256]) -> Taps {
    let mut out = [[0.0; BANDS]; SLOTS];
    let mut i = 0;
    while i < 512 {
        let c = if i < 256 {
            printed[i]
        } else {
            -printed[511 - i]
        };
        out[i / BANDS][i % BANDS] = c as f32;
        i += 1;
    }
    out
}

/// The perfect reconstruction filter (`FILTS` 1).
static PERFECT: Taps = taps(&coefficients::PERFECT);
/// The non-perfect reconstruction filter (`FILTS` 0).
static NON_PERFECT: Taps = taps(&coefficients::NON_PERFECT);

/// The cosine modulation's constants (C.3.6's `PreCalCosMod`).
#[derive(Debug, Clone)]
pub(crate) struct Modulation {
    /// cos((2i + 1)(2k + 1)π/64), by i then k.
    odd: [[f32; 16]; 16],
    /// cos(i(2k + 1)π/32), by i then k.
    even: [[f32; 16]; 16],
    /// 0.25 / (2 cos((2k + 1)π/128)), for the sums.
    sum: [f32; 16],
    /// −0.25 / (2 sin((2k + 1)π/128)), for the differences.
    difference: [f32; 16],
}

impl Default for Modulation {
    fn default() -> Self {
        use std::f64::consts::PI;
        let k = |k: usize| (2 * k + 1) as f64;
        Self {
            odd: std::array::from_fn(|i| {
                std::array::from_fn(|kk| ((2 * i + 1) as f64 * k(kk) * PI / 64.0).cos() as f32)
            }),
            even: std::array::from_fn(|i| {
                std::array::from_fn(|kk| (i as f64 * k(kk) * PI / 32.0).cos() as f32)
            }),
            sum: std::array::from_fn(|kk| (0.25 / (2.0 * (k(kk) * PI / 128.0).cos())) as f32),
            difference: std::array::from_fn(|kk| {
                (-0.25 / (2.0 * (k(kk) * PI / 128.0).sin())) as f32
            }),
        }
    }
}

/// What the filter takes from one slot's modulated samples x: x[i] − x[31 − i] for the first
/// half of its taps, and −x[i] − x[31 − i] for the second (C.3.6).
#[derive(Debug, Clone, Copy)]
struct Slot {
    first: [f32; BANDS],
    second: [f32; BANDS],
}

/// One channel's filter bank: what the last 16 time slots give the filter, and the half of the
/// last slot's filtering that belongs to the next.
#[derive(Debug, Clone)]
pub(crate) struct Synthesis {
    /// The last [`SLOTS`] slots; the newest is at `head`.
    history: [Slot; SLOTS],
    head: usize,
    /// The second half of the last slot's sums.
    carry: [f32; BANDS],
}

impl Default for Synthesis {
    fn default() -> Self {
        let slot = Slot {
            first: [0.0; BANDS],
            second: [0.0; BANDS],
        };
        Self {
            history: [slot; SLOTS],
            head: 0,
            carry: [0.0; BANDS],
        }
    }
}

impl Synthesis {
    /// Turns each time slot of `slots` into 32 PCM samples in `out`, times `scale`, with the
    /// perfect reconstruction filter if `perfect`. Where the processor has wider vector
    /// instructions, the same code runs compiled for them (`crate::simd`), giving the same
    /// samples.
    pub(crate) fn run(
        &mut self,
        m: &Modulation,
        perfect: bool,
        slots: &[[f32; BANDS]],
        scale: f32,
        out: &mut [f32],
    ) {
        crate::simd::synthesis(self, m, perfect, slots, scale, out);
    }

    /// [`Synthesis::run`] as plain Rust, inlined into its caller: `crate::simd`'s twin, and
    /// what it compiles for wider instructions.
    #[inline(always)]
    pub(crate) fn run_scalar(
        &mut self,
        m: &Modulation,
        perfect: bool,
        slots: &[[f32; BANDS]],
        scale: f32,
        out: &mut [f32],
    ) {
        for (input, pcm) in slots.iter().zip(out.as_chunks_mut::<BANDS>().0) {
            let mut block = [0.0; BANDS];
            self.slot(m, perfect, input, &mut block);
            for (o, x) in pcm.iter_mut().zip(block) {
                *o = x * scale;
            }
        }
    }

    /// Turns one time slot's subband samples into 32 PCM samples, with the perfect
    /// reconstruction filter if `perfect`.
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    pub(crate) fn slot(
        &mut self,
        m: &Modulation,
        perfect: bool,
        input: &[f32; BANDS],
        out: &mut [f32; BANDS],
    ) {
        self.head = (self.head + SLOTS - 1) % SLOTS;
        let x = modulate(m, input);
        if let Some(newest) = self.history.get_mut(self.head) {
            for ((f, s), (a, b)) in newest
                .first
                .iter_mut()
                .zip(&mut newest.second)
                .zip(x.iter().zip(x.iter().rev()))
            {
                *f = a - b;
                *s = -a - b;
            }
        }
        let taps = if perfect { &PERFECT } else { &NON_PERFECT };
        let mut now = self.carry;
        let mut next = [0.0f32; BANDS];
        // Only the even slots of history meet the filter: taps 64m to 64m + 63 take slot 2m.
        for (pair, half) in taps.as_chunks::<2>().0.iter().enumerate() {
            let [c0, c1] = half;
            let Some(x) = self.history.get((self.head + 2 * pair) % SLOTS) else {
                continue;
            };
            for (z, (c, f)) in now.iter_mut().zip(c0.iter().zip(&x.first)) {
                *z += c * f;
            }
            for (z, (c, s)) in next.iter_mut().zip(c1.iter().zip(&x.second)) {
                *z += c * s;
            }
        }
        *out = now;
        self.carry = next;
    }
}

/// The cosine modulation of one time slot's subband samples.
#[cfg_attr(target_arch = "x86_64", inline(always))]
fn modulate(m: &Modulation, input: &[f32; BANDS]) -> [f32; BANDS] {
    // A sums x[2i] + x[2i + 1] by the odd cosines, B sums x[2i] + x[2i − 1], with x[−1] = 0,
    // by the even ones.
    let mut a = [0.0f32; 16];
    let mut b = [0.0f32; 16];
    let mut previous = 0.0f32;
    for ((two, odd), even) in input.as_chunks::<2>().0.iter().zip(&m.odd).zip(&m.even) {
        let [x0, x1] = two;
        let (pair, straddle) = (x0 + x1, x0 + previous);
        previous = *x1;
        for (acc, c) in a.iter_mut().zip(odd) {
            *acc += pair * c;
        }
        for (acc, c) in b.iter_mut().zip(even) {
            *acc += straddle * c;
        }
    }
    let mut x = [0.0f32; BANDS];
    let (low, high) = x.split_at_mut(16);
    for (k, ((lo, hi), (cs, cd))) in low
        .iter_mut()
        .zip(high.iter_mut().rev())
        .zip(m.sum.iter().zip(&m.difference))
        .enumerate()
    {
        let (ak, bk) = (
            a.get(k).copied().unwrap_or(0.0),
            b.get(k).copied().unwrap_or(0.0),
        );
        *lo = cs * (ak + bk);
        *hi = cd * (ak - bk);
    }
    x
}

#[cfg(test)]
mod tests;
