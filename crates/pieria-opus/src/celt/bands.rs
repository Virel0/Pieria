//! Every band's shape in turn (RFC 6716, 4.3.4), with the folding source each band takes from
//! the bands below; then anti-collapse (4.3.5) and the energies put back (4.3.6).

use super::alloc::{Allocation, start_bin, width};
use super::band::{Band, MAX_BAND, Part, SPREAD_AGGRESSIVE, lcg};
use super::pvq::{self, Scratch};
use super::{BANDS, MAX_BINS};
use crate::range::{BITRES, RangeDecoder};

/// What [`shapes`] needs besides the bins it fills.
pub(super) struct Shapes<'a> {
    pub start: usize,
    pub end: usize,
    pub alloc: &'a Allocation,
    pub tf_res: &'a [i32; BANDS],
    pub short_blocks: bool,
    pub spread: u32,
    /// All the frame's bits, in eighths, less the anti-collapse reservation.
    pub total_bits: i32,
    pub channels: usize,
    pub lm: usize,
    /// Whether the decoder's output is mono.
    pub mono_output: bool,
}

/// What carries from band to band while decoding the shapes.
struct Walk {
    /// The normalized shapes so far, which later bands fold from, for each channel.
    norm: [[f32; MAX_BINS]; 2],
    /// Each channel's copy of the current band's folding source.
    lowband: [[f32; MAX_BAND]; 2],
    lowband_offset: usize,
    update_lowband: bool,
    dual_stereo: bool,
    balance: i32,
}

/// Decodes every band's shape into `x` (and `y` for stereo), and each band's collapse masks
/// into `masks`; `seed` is the noise generator's state (`quant_all_bands`).
pub(super) fn shapes(
    rd: &mut RangeDecoder<'_>,
    s: &Shapes<'_>,
    x: &mut [f32],
    mut y: Option<&mut [f32]>,
    masks: &mut [[u8; 2]; BANDS],
    seed: &mut u32,
    scratch: &mut Scratch,
) {
    let mut walk = Walk {
        norm: [[0.0; MAX_BINS]; 2],
        lowband: [[0.0; MAX_BAND]; 2],
        lowband_offset: 0,
        update_lowband: true,
        dual_stereo: s.alloc.dual_stereo,
        balance: s.alloc.balance,
    };
    let bands = s.alloc.pulses.iter().zip(s.tf_res.iter()).enumerate();
    for (i, (&pulses, &tf_change)) in bands.take(s.end).skip(s.start) {
        let tell = rd.tell_frac() as i32;
        if i != s.start {
            walk.balance -= tell;
        }
        let remaining = s.total_bits - tell - 1;
        let b = if i < s.alloc.coded {
            let curr_balance = walk.balance / 3.min((s.alloc.coded - i) as i32);
            (remaining + 1).min(pulses + curr_balance).clamp(0, 16383)
        } else {
            0
        };
        let mut band = Band {
            rd: &mut *rd,
            band: i,
            intensity: s.alloc.intensity,
            spread: s.spread,
            tf_change,
            remaining,
            seed: *seed,
            scratch: &mut *scratch,
            mono_output: s.mono_output,
        };
        let cm = walk.band(&mut band, s, b, (&mut *x, y.as_deref_mut()), masks);
        *seed = band.seed;
        if let Some(m) = masks.get_mut(i) {
            *m = cm;
        }
        walk.balance += pulses + tell;
    }
}

impl Walk {
    /// Decodes band `band.band` with `b` bits, and gives its collapse masks.
    fn band(
        &mut self,
        band: &mut Band<'_, '_>,
        s: &Shapes<'_>,
        b: i32,
        (x, y): (&mut [f32], Option<&mut [f32]>),
        masks: &[[u8; 2]; BANDS],
    ) -> [u8; 2] {
        let i = band.band;
        let m = 1usize << s.lm;
        let bin = |band: usize| m * usize::try_from(start_bin(band)).unwrap_or(0);
        let n = bin(i + 1) - bin(i);
        let blocks = if s.short_blocks { m } else { 1 };
        if (bin(i) >= bin(s.start) + n || i == s.start + 1)
            && (self.update_lowband || self.lowband_offset == 0)
        {
            self.lowband_offset = i;
        }
        if i == s.start + 1 {
            widen_first_fold(&mut self.norm, bin(s.start), m as i32, s.start, s.channels);
        }
        let (effective_lowband, mut x_cm, mut y_cm) = self.folding(s, i, n, blocks, masks);
        if self.dual_stereo && i == s.alloc.intensity {
            self.dual_stereo = false;
            let [n0, n1] = &mut self.norm;
            for (a, b) in n0.iter_mut().zip(n1.iter()).take(bin(i)).skip(bin(s.start)) {
                *a = 0.5 * (*a + *b);
            }
        }
        if let Some(eff) = effective_lowband {
            for (low, norm) in self.lowband.iter_mut().zip(self.norm.iter()) {
                let src = norm.get(eff..eff + n).unwrap_or_default();
                low.get_mut(..src.len())
                    .unwrap_or_default()
                    .copy_from_slice(src);
            }
        }
        let range = bin(i)..bin(i) + n;
        let xs = x.get_mut(range.clone()).unwrap_or_default();
        let ys = y.and_then(|y| y.get_mut(range.clone()));
        let [norm0, norm1] = &mut self.norm;
        let [low0, low1] = &mut self.lowband;
        let low0 = effective_lowband.and_then(|_| low0.get_mut(..n));
        let low1 = effective_lowband.and_then(|_| low1.get_mut(..n));
        let part = |x, y, b, lowband, lowband_out, fill| Part {
            x,
            y,
            b,
            blocks,
            lowband,
            lm: s.lm as i32,
            lowband_out,
            level: 0,
            gain: 1.0,
            fill,
        };
        if self.dual_stereo {
            x_cm = band.decode(part(
                xs,
                None,
                b / 2,
                low0,
                norm0.get_mut(range.clone()),
                x_cm,
            ));
            if let Some(ys) = ys {
                y_cm = band.decode(part(ys, None, b / 2, low1, norm1.get_mut(range), y_cm));
            }
        } else {
            x_cm = band.decode(part(xs, ys, b, low0, norm0.get_mut(range), x_cm | y_cm));
            y_cm = x_cm;
        }
        self.update_lowband = b > (n as i32) << BITRES;
        [x_cm as u8, y_cm as u8]
    }

    /// Where band `i` folds from, if anywhere, and the collapse masks of the bands it folds
    /// from, which say which of its blocks could get energy.
    fn folding(
        &self,
        s: &Shapes<'_>,
        i: usize,
        n: usize,
        blocks: usize,
        masks: &[[u8; 2]; BANDS],
    ) -> (Option<usize>, u32, u32) {
        let tf_change = s.tf_res.get(i).copied().unwrap_or(0);
        let all = (1u32 << blocks) - 1;
        if self.lowband_offset == 0
            || (s.spread == SPREAD_AGGRESSIVE && blocks == 1 && tf_change >= 0)
        {
            return (None, all, all);
        }
        let m = 1usize << s.lm;
        let bin = |band: usize| m * usize::try_from(start_bin(band)).unwrap_or(0);
        let eff = bin(s.start).max(bin(self.lowband_offset).saturating_sub(n));
        let mut fold_start = self.lowband_offset;
        loop {
            fold_start -= 1;
            if bin(fold_start) <= eff || fold_start == 0 {
                break;
            }
        }
        let mut fold_end = self.lowband_offset - 1;
        loop {
            fold_end += 1;
            if fold_end >= i || bin(fold_end) >= eff + n {
                break;
            }
        }
        let (mut x_cm, mut y_cm) = (0, 0);
        for mask in masks.iter().take(fold_end).skip(fold_start) {
            x_cm |= u32::from(mask[0]);
            y_cm |= u32::from(mask[1]);
        }
        (Some(eff), x_cm, y_cm)
    }
}

/// Repeats part of the first band's shape so the second can fold from it, when the second is
/// the wider (RFC 8251, section 9: in hybrid frames, band 17 is narrower than band 18).
fn widen_first_fold(
    norm: &mut [[f32; MAX_BINS]; 2],
    offset: usize,
    m: i32,
    start: usize,
    c: usize,
) {
    let n1 = usize::try_from(m * width(start)).unwrap_or(0);
    let n2 = usize::try_from(m * width(start + 1)).unwrap_or(0);
    if n2 <= n1 {
        return;
    }
    for channel in norm.iter_mut().take(c) {
        let src = offset + 2 * n1 - n2;
        if offset + n2 <= channel.len() {
            channel.copy_within(src..src + n2 - n1, offset + n1);
        }
    }
}

/// The energies anti-collapse compares: this frame's and the two before.
pub(super) struct History<'a> {
    pub energy: &'a [[f32; BANDS]; 2],
    pub prev1: &'a [[f32; BANDS]; 2],
    pub prev2: &'a [[f32; BANDS]; 2],
}

/// Fills the blocks of short-block bands that got no pulses with noise at about the level of
/// the frames before, so transients don't leave holes (4.3.5).
pub(super) fn anti_collapse(
    x: &mut [f32],
    channels: usize,
    masks: &[[u8; 2]; BANDS],
    s: &Shapes<'_>,
    history: &History<'_>,
    mut seed: u32,
) {
    let lm = s.lm;
    let size = x.len() / channels.max(1);
    let bands = masks.iter().zip(s.alloc.pulses.iter()).enumerate();
    for (i, (masks, &pulses)) in bands.take(s.end).skip(s.start) {
        let n0 = usize::try_from(width(i)).unwrap_or(0);
        let depth = (1 + pulses) / ((width(i) << lm).max(1));
        let thresh = 0.5 * (-0.125 * depth as f32).exp2();
        let sqrt_1 = 1.0 / ((n0 << lm) as f32).sqrt();
        let at = |e: &[[f32; BANDS]; 2], c: usize| {
            e.get(c).and_then(|e| e.get(i)).copied().unwrap_or(0.0)
        };
        for (c, &mask) in masks.iter().enumerate().take(channels) {
            let mut p1 = at(history.prev1, c);
            let mut p2 = at(history.prev2, c);
            if channels == 1 {
                p1 = p1.max(at(history.prev1, 1));
                p2 = p2.max(at(history.prev2, 1));
            }
            let ediff = (at(history.energy, c) - p1.min(p2)).max(0.0);
            let mut r = 2.0 * (-ediff).exp2();
            if lm == 3 {
                r *= std::f32::consts::SQRT_2;
            }
            let r = r.min(thresh) * sqrt_1;
            let start = c * size + (usize::try_from(start_bin(i)).unwrap_or(0) << lm);
            let Some(band) = x.get_mut(start..start + (n0 << lm)) else {
                continue;
            };
            let mut renormalize = false;
            for k in 0..1usize << lm {
                if mask & (1 << k) == 0 {
                    for v in band.iter_mut().skip(k).step_by(1 << lm) {
                        seed = lcg(seed);
                        *v = if seed & 0x8000 != 0 { r } else { -r };
                    }
                    renormalize = true;
                }
            }
            if renormalize {
                pvq::renormalise(band, 1.0);
            }
        }
    }
}
