//! Splitting a band in two (RFC 6716, 4.3.4.4): the angle between the halves, or between mid
//! and side for stereo, then each half decoded with its share of the bits.

use super::band::{Band, Part};
use super::tables::LOG_N;
use crate::range::BITRES;

/// The values of the split decision a band's halves share.
struct Split {
    itheta: i32,
    mid: f32,
    side: f32,
    inv: bool,
    delta: i32,
    qalloc: i32,
    fill: u32,
}

/// The cosine `bitexact_cos` gives: an approximation that every decoder computes alike, since
/// the allocation depends on it.
pub(super) fn bitexact_cos(x: i32) -> i32 {
    let tmp = (4096 + x * x) >> 13;
    let x2 = tmp;
    let x2 = (32767 - x2) + frac_mul16(x2, -7651 + frac_mul16(x2, 8277 + frac_mul16(-626, x2)));
    1 + x2
}

/// `log2(isin / icos)` in Q11, as every decoder computes it.
pub(super) fn bitexact_log2tan(isin: i32, icos: i32) -> i32 {
    let lc = crate::range::ilog(icos as u32) as i32;
    let ls = crate::range::ilog(isin as u32) as i32;
    let icos = icos << (15 - lc);
    let isin = isin << (15 - ls);
    (ls - lc) * (1 << 11) + frac_mul16(isin, frac_mul16(isin, -2597) + 7932)
        - frac_mul16(icos, frac_mul16(icos, -2597) + 7932)
}

/// Multiplies two Q15 values held in 16 bits, rounding (`FRAC_MUL16`).
pub(super) fn frac_mul16(a: i32, b: i32) -> i32 {
    (16384 + i32::from(a as i16) * i32::from(b as i16)) >> 15
}

/// The resolution of the split angle (`compute_qn`).
pub(super) fn compute_qn(n: i32, b: i32, offset: i32, pulse_cap: i32, stereo: bool) -> i32 {
    const EXP2: [i32; 8] = [16384, 17866, 19483, 21247, 23170, 25267, 27554, 30048];
    let mut n2 = 2 * n - 1;
    if stereo && n == 2 {
        n2 -= 1;
    }
    let qb = (b - pulse_cap - (4 << BITRES)).min((b + n2 * offset) / n2);
    let qb = qb.min(8 << BITRES);
    if qb < (1 << BITRES >> 1) {
        1
    } else {
        let qn = EXP2.get((qb & 7) as usize).copied().unwrap_or(0) >> (14 - (qb >> BITRES));
        ((qn + 1) >> 1) << 1
    }
}

impl Band<'_, '_> {
    /// Decodes the split angle (4.3.4.4) and what follows from it.
    fn angle(&mut self, p: &Part<'_>, n: i32, b0: usize, stereo: bool) -> Split {
        let pulse_cap =
            i32::from(LOG_N.get(self.band).copied().unwrap_or(0)) + p.lm * (1 << BITRES);
        let offset = (pulse_cap >> 1) - if stereo && n == 2 { 16 } else { 4 };
        let mut qn = compute_qn(n, p.b, offset, pulse_cap, stereo);
        if stereo && self.band >= self.intensity {
            qn = 1;
        }
        let tell = self.rd.tell_frac() as i32;
        let mut itheta = 0;
        let mut inv = false;
        if qn != 1 {
            itheta = if stereo && n > 2 {
                self.step_angle(qn)
            } else if b0 > 1 || stereo {
                self.rd.uint(qn as u32 + 1) as i32
            } else {
                self.triangular_angle(qn)
            };
            itheta = itheta * 16384 / qn;
        } else if stereo {
            inv = p.b > 2 << BITRES && self.remaining > 2 << BITRES && self.rd.bit_logp(2);
            // Mixed down to mono, an inverted side would cancel the mid: RFC 8251, section 10,
            // lets the decoder leave the inversion out.
            inv &= !self.mono_output;
        }
        let qalloc = self.rd.tell_frac() as i32 - tell;
        let mut fill = p.fill;
        let blocks_mask = (1u32 << p.blocks.min(31)) - 1;
        let (imid, iside, delta) = match itheta {
            0 => {
                fill &= blocks_mask;
                (32767, 0, -16384)
            }
            16384 => {
                fill &= blocks_mask << p.blocks.min(31);
                (0, 32767, 16384)
            }
            _ => {
                let imid = bitexact_cos(itheta);
                let iside = bitexact_cos(16384 - itheta);
                let delta = frac_mul16((n - 1) << 7, bitexact_log2tan(iside, imid));
                (imid, iside, delta)
            }
        };
        Split {
            itheta,
            mid: imid as f32 / 32768.0,
            side: iside as f32 / 32768.0,
            inv,
            delta,
            qalloc,
            fill,
        }
    }

    /// The stereo angle's step distribution: three times as likely up to the middle.
    fn step_angle(&mut self, qn: i32) -> i32 {
        let p0 = 3;
        let x0 = qn / 2;
        let ft = (p0 * (x0 + 1) + x0) as u32;
        let fs = self.rd.decode(ft) as i32;
        let x = if fs < (x0 + 1) * p0 {
            fs / p0
        } else {
            x0 + 1 + (fs - (x0 + 1) * p0)
        };
        let (fl, fh) = if x <= x0 {
            (p0 * x, p0 * (x + 1))
        } else {
            ((x - 1 - x0) + (x0 + 1) * p0, (x - x0) + (x0 + 1) * p0)
        };
        self.rd.update(fl as u32, fh as u32, ft);
        x
    }

    /// The time split's triangular distribution.
    fn triangular_angle(&mut self, qn: i32) -> i32 {
        let half = qn >> 1;
        let ft = ((half + 1) * (half + 1)) as u32;
        let fm = self.rd.decode(ft);
        let (itheta, fs, fl);
        if fm < ((half * (half + 1)) >> 1) as u32 {
            itheta = ((isqrt(8 * fm + 1) - 1) >> 1) as i32;
            fs = itheta + 1;
            fl = (itheta * (itheta + 1)) >> 1;
        } else {
            itheta = ((2 * (qn as u32 + 1)).wrapping_sub(isqrt(8 * (ft - fm - 1) + 1)) >> 1) as i32;
            fs = qn + 1 - itheta;
            fl = ft as i32 - (((qn + 1 - itheta) * (qn + 2 - itheta)) >> 1);
        }
        self.rd.update(fl as u32, (fl + fs) as u32, ft);
        itheta
    }

    /// Decodes a part split in two: a mono band in halves (`mono`), or a stereo band in mid and
    /// side. Gives the collapse mask, the mid's gain and whether the side is inverted.
    pub(super) fn split(&mut self, p: &mut Part<'_>, b0: usize, mono: bool) -> (u32, f32, bool) {
        let stereo = !mono;
        let mut n = p.x.len();
        if mono {
            n >>= 1;
            p.lm -= 1;
            if p.blocks == 1 {
                p.fill = (p.fill & 1) | (p.fill << 1);
            }
            p.blocks = (p.blocks + 1) >> 1;
        }
        let orig_fill = p.fill;
        let s = self.angle(p, n as i32, b0, stereo);
        let b = p.b - s.qalloc;
        if n == 2 && stereo {
            return self.split_two(p, &s, b, orig_fill);
        }
        let (x, y): (&mut [f32], &mut [f32]) = match p.y.as_deref_mut() {
            Some(y) => (&mut *p.x, y),
            None => p.x.split_at_mut(n),
        };
        let mut delta = s.delta;
        if b0 > 1 && !stereo && s.itheta & 0x3fff != 0 {
            if s.itheta > 8192 {
                delta -= delta >> (4 - p.lm);
            } else {
                delta = (delta + (((n as i32) << BITRES) >> (5 - p.lm))).min(0);
            }
        }
        let mut mbits = b.min((b - delta) / 2).max(0);
        let mut sbits = b - mbits;
        self.remaining -= s.qalloc;
        let level = if stereo { 0 } else { p.level + 1 };
        let mid_gain = if stereo { 1.0 } else { p.gain * s.mid };
        let side_gain = p.gain * s.side;
        let shift = if stereo { 0 } else { b0 >> 1 };
        let (blocks, lm, fill) = (p.blocks, p.lm, s.fill);
        let mut rebalance = self.remaining;
        let low = &mut p.lowband;
        let out = &mut p.lowband_out;
        let mid_part = |this: &mut Self,
                        x: &mut [f32],
                        bits,
                        low: &mut Option<&mut [f32]>,
                        out: &mut Option<&mut [f32]>| {
            this.decode(Part {
                x,
                y: None,
                b: bits,
                blocks,
                lowband: low.as_deref_mut(),
                lm,
                lowband_out: if stereo { out.as_deref_mut() } else { None },
                level,
                gain: mid_gain,
                fill,
            })
        };
        let side_part = |this: &mut Self, y: &mut [f32], bits, low: &mut Option<&mut [f32]>| {
            let lowband = if stereo {
                None
            } else {
                low.as_deref_mut().and_then(|l| l.get_mut(n..))
            };
            this.decode(Part {
                x: y,
                y: None,
                b: bits,
                blocks,
                lowband,
                lm,
                lowband_out: None,
                level,
                gain: side_gain,
                fill: fill >> blocks.min(31),
            }) << shift
        };
        let mut cm;
        if mbits >= sbits {
            cm = mid_part(self, x, mbits, low, out);
            rebalance = mbits - (rebalance - self.remaining);
            if rebalance > 3 << BITRES && s.itheta != 0 {
                sbits += rebalance - (3 << BITRES);
            }
            cm |= side_part(self, y, sbits, low);
        } else {
            cm = side_part(self, y, sbits, low);
            rebalance = sbits - (rebalance - self.remaining);
            if rebalance > 3 << BITRES && s.itheta != 16384 {
                mbits += rebalance - (3 << BITRES);
            }
            cm |= mid_part(self, x, mbits, low, out);
        }
        (cm, s.mid, s.inv)
    }

    /// A stereo band of two bins: the mid coded as a part, the side as one sign bit, since it
    /// is orthogonal to the mid.
    fn split_two(
        &mut self,
        p: &mut Part<'_>,
        s: &Split,
        b: i32,
        orig_fill: u32,
    ) -> (u32, f32, bool) {
        let (x, y): (&mut [f32], &mut [f32]) = match p.y.as_deref_mut() {
            Some(y) => (&mut *p.x, y),
            None => return (0, s.mid, s.inv),
        };
        let sbits = if s.itheta != 0 && s.itheta != 16384 {
            1 << BITRES
        } else {
            0
        };
        self.remaining -= s.qalloc + sbits;
        let swap = s.itheta > 8192;
        let negative = sbits != 0 && self.rd.bits(1) == 1;
        let sign = if negative { -1.0 } else { 1.0 };
        let (x2, y2) = if swap {
            (&mut *y, &mut *x)
        } else {
            (&mut *x, &mut *y)
        };
        let cm = self.decode(Part {
            x: &mut *x2,
            y: None,
            b: b - sbits,
            blocks: p.blocks,
            lowband: p.lowband.as_deref_mut(),
            lm: p.lm,
            lowband_out: p.lowband_out.as_deref_mut(),
            level: p.level,
            gain: p.gain,
            fill: orig_fill,
        });
        if let ([a, b, ..], [c, d, ..]) = (&*x2, &mut *y2) {
            *c = -sign * *b;
            *d = sign * *a;
        }
        if let ([x0, x1, ..], [y0, y1, ..]) = (x, y) {
            let (m0, m1) = (s.mid * *x0, s.mid * *x1);
            let (s0, s1) = (s.side * *y0, s.side * *y1);
            *x0 = m0 - s0;
            *y0 = m0 + s0;
            *x1 = m1 - s1;
            *y1 = m1 + s1;
        }
        (cm, s.mid, s.inv)
    }
}

/// The integer square root, rounded down.
fn isqrt(v: u32) -> u32 {
    let mut r = f64::from(v).sqrt() as u32;
    while u64::from(r) * u64::from(r) > u64::from(v) {
        r -= 1;
    }
    while u64::from(r + 1) * u64::from(r + 1) <= u64::from(v) {
        r += 1;
    }
    r
}
