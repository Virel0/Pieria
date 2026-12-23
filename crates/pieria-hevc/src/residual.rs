//! `residual_coding( )` (ITU-T H.265, 7.3.8.11): a transform block's coefficient levels, with
//! the context selection of 9.3.4.2.3 to 9.3.4.2.7 and sign data hiding, each scaled as it is
//! read (8.6.3).

use crate::cabac::{Contexts, Engine, ctx};
use crate::error::Corrupt;
use crate::scan::{place, positions, sub_block_place, sub_blocks, within};
use crate::slice::SliceDecoder;
use crate::tools::Tool;
use crate::transform::Scale;

/// What picks `sig_coeff_flag`'s context by place in a sub-block (9.3.4.2.5), as [`near`]
/// gives it, for each scan and place in its order: by which of the sub-blocks to the right
/// (1) and below (2) are coded, then for 4x4 blocks `ctxIdxMap` (table 9-50).
static SIG: [[[u8; 16]; 5]; 3] = [near(0), near(1), near(2)];

/// `ctxIdxMap` (table 9-50): `sig_coeff_flag`'s context in a 4x4 block, by `y << 2 | x`.
const SIG_4X4: [u8; 16] = [0, 1, 4, 5, 2, 3, 4, 5, 6, 6, 8, 8, 7, 7, 8, 8];

/// [`SIG`] for one scan.
#[allow(clippy::indexing_slicing, reason = "worked out at compile time")]
const fn near(scan_idx: usize) -> [[u8; 16]; 5] {
    let order = within(scan_idx);
    let mut out = [[0; 16]; 5];
    let mut n = 0;
    while n < 16 {
        let [x, y] = order[n];
        out[0][n] = if x + y == 0 { 2 } else { (x + y < 3) as u8 };
        out[1][n] = 2u8.saturating_sub(y);
        out[2][n] = 2u8.saturating_sub(x);
        out[3][n] = 2;
        out[4][n] = SIG_4X4[(y << 2 | x) as usize];
        n += 1;
    }
    out
}

/// What a transform block's coefficients are, besides their levels.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Coded {
    /// `transform_skip_flag`.
    pub(crate) skip: bool,
    /// The last column and line holding a level that isn't zero.
    pub(crate) extent: [usize; 2],
}

/// `last_sig_coeff_x_prefix` or the y one, from the contexts at `base` (9.3.4.2.3).
#[inline]
fn last_prefix(
    e: &mut Engine<'_>,
    contexts: &mut Contexts,
    base: usize,
    log2: u32,
    c: usize,
) -> u32 {
    let (offset, shift) = if c == 0 {
        (3 * (log2 - 2) + ((log2 - 1) >> 2), (log2 + 1) >> 2)
    } else {
        (15, log2 - 2)
    };
    let most = (log2 << 1) - 1;
    let mut v = 0;
    while v < most && e.decision(contexts, base + (offset + (v >> shift)) as usize) {
        v += 1;
    }
    v
}

/// `LastSignificantCoeffX` or Y from its prefix, reading its suffix if it has one.
#[inline]
fn last_position(e: &mut Engine<'_>, prefix: u32) -> usize {
    if prefix <= 3 {
        return prefix as usize;
    }
    let bits = (prefix >> 1) - 1;
    (((2 + (prefix & 1)) << bits) + e.bypass_bits(bits)) as usize
}

/// `coeff_abs_level_remaining` with Rice parameter `rice` (9.3.3.11).
#[inline(always)]
fn level_remaining(e: &mut Engine<'_>, rice: u32) -> Result<i32, Corrupt> {
    let mut prefix = 0;
    while e.bypass() {
        prefix += 1;
        if prefix > 20 {
            return Err(Corrupt);
        }
    }
    Ok(if prefix <= 3 {
        (prefix << rice) + e.bypass_bits(rice)
    } else {
        let bits = prefix - 3 + rice;
        (((1 << (prefix - 3)) + 2) << rice) + e.bypass_bits(bits)
    } as i32)
}

impl SliceDecoder<'_> {
    /// `residual_coding( )` for a block `1 << log2` samples across of component `c`, scanned
    /// by `scan_idx`: its coefficients, scaled by `scale` or for a lossless coding unit (None)
    /// as they are, go to the scratch coefficients, a line after another, which are all zero
    /// before.
    pub(crate) fn residual_coding(
        &mut self,
        scale: Option<Scale<'_>>,
        log2: u32,
        c: usize,
        scan_idx: usize,
    ) -> Result<Coded, Corrupt> {
        let chroma = usize::from(c > 0);
        let skip = self.pps.transform_skip_enabled
            && scale.is_some()
            && log2 == 2
            && self.cabac.decision(ctx::TRANSFORM_SKIP + chroma);
        // The engine's registers stay in locals until the block is read.
        let mut e = self.cabac.engine;
        let contexts = &mut self.cabac.contexts;
        let px = last_prefix(&mut e, contexts, ctx::LAST_X, log2, c);
        let py = last_prefix(&mut e, contexts, ctx::LAST_Y, log2, c);
        let mut last = [last_position(&mut e, px), 0];
        last[1] = last_position(&mut e, py);
        if scan_idx == 2 {
            last.swap(0, 1);
        }
        let [last_x, last_y] = last;
        let last_sub = sub_block_place(log2, scan_idx, last_x >> 2, last_y >> 2).ok_or(Corrupt)?;
        let last_place = place(scan_idx, last_x & 3, last_y & 3).ok_or(Corrupt)?;
        let mut state = Levels {
            log2,
            chroma,
            scan_idx,
            scale,
            hiding: self.pps.sign_data_hiding_enabled && scale.is_some(),
            greater1_ctx: 1,
            extent: [0, 0],
            hidden: false,
            coeffs: &mut self.scratch.coeffs,
        };
        // For each line of sub-blocks, a bit for each one coded.
        let mut coded_subs = [0u16; 9];
        let subs = sub_blocks(log2, scan_idx);
        for (i, sub) in subs.iter().enumerate().take(last_sub + 1).rev() {
            let [xs, ys] = sub.map(usize::from);
            let [Some(row), Some(below)] = [ys, ys + 1].map(|y| coded_subs.get(y).copied()) else {
                return Err(Corrupt);
            };
            let near = usize::from((row >> (xs + 1) & 1) | (below >> xs & 1) << 1);
            let last = (i == last_sub).then_some(last_place);
            if last.is_none() && i > 0 {
                let inc = usize::from(near != 0) + 2 * chroma;
                if !e.decision(contexts, ctx::CODED_SUB_BLOCK + inc) {
                    continue;
                }
            }
            if let Some(r) = coded_subs.get_mut(ys) {
                *r |= 1 << xs;
            }
            let sig = state.significant(&mut e, contexts, i, near, last);
            if sig != 0 {
                state.levels(&mut e, contexts, sig, i, [xs, ys])?;
            }
        }
        let (extent, hidden) = (state.extent, state.hidden);
        self.cabac.engine = e;
        if hidden {
            self.tools.hit(Tool::SignHidden);
        }
        if skip {
            self.tools.hit(Tool::TransformSkip);
        }
        Ok(Coded { skip, extent })
    }
}

/// What a transform block's sub-blocks share while its levels are read.
struct Levels<'a> {
    log2: u32,
    /// Whether it is chroma's: 0 or 1.
    chroma: usize,
    scan_idx: usize,
    scale: Option<Scale<'a>>,
    /// Whether signs may be hidden.
    hiding: bool,
    /// `greater1Ctx` as the last `coeff_abs_level_greater1_flag` left it (9.3.4.2.6).
    greater1_ctx: usize,
    extent: [usize; 2],
    /// Whether a sign was hidden.
    hidden: bool,
    coeffs: &'a mut [i16],
}

impl Levels<'_> {
    /// The `sig_coeff_flag`s of sub-block `i` in scan order: bit n for the coefficient at place
    /// n. `near` says which sub-blocks beside it are coded, `last` the place of the block's
    /// last significant coefficient if it is in this one.
    #[inline(always)]
    fn significant(
        &self,
        e: &mut Engine<'_>,
        contexts: &mut Contexts,
        i: usize,
        near: usize,
        last: Option<usize>,
    ) -> u32 {
        let (row, base) = if self.log2 == 2 {
            (4, 0)
        } else {
            let base = match (self.chroma, self.log2, self.scan_idx) {
                (0, 3, 0) => 9,
                (0, 3, _) => 15,
                (0, ..) => 21,
                (_, 3, _) => 9,
                _ => 12,
            };
            // Luma's sub-blocks but the first have contexts of their own.
            (near, base + if self.chroma == 0 && i > 0 { 3 } else { 0 })
        };
        let first = ctx::SIG + 27 * self.chroma;
        let base = first + base;
        let incs = SIG.get(self.scan_idx).and_then(|s| s.get(row));
        let incs = incs.copied().unwrap_or_default();
        let (mut sig, from) = match last {
            Some(n) => (1 << n, n),
            None => (0, 16),
        };
        for (n, &inc) in incs.iter().enumerate().take(from).skip(1).rev() {
            sig |= u32::from(e.decision(contexts, base + usize::from(inc))) << n;
        }
        if from == 0 {
            return sig;
        }
        // The first coefficient is there if no other of a sub-block sent as coded is.
        if sig == 0 && i > 0 {
            return 1;
        }
        let inc = if i == 0 {
            first
        } else {
            base + usize::from(incs.first().copied().unwrap_or(0))
        };
        sig | u32::from(e.decision(contexts, inc))
    }

    /// The levels of the significant coefficients `sig` of sub-block `i` at (`xs`, `ys`), after
    /// their flags.
    #[inline(always)]
    fn levels(
        &mut self,
        e: &mut Engine<'_>,
        contexts: &mut Contexts,
        sig: u32,
        i: usize,
        [xs, ys]: [usize; 2],
    ) -> Result<(), Corrupt> {
        let mut set = if i == 0 || self.chroma > 0 { 0 } else { 2 };
        if self.greater1_ctx == 0 {
            set += 1;
        }
        let base = ctx::GREATER1 + set * 4 + 16 * self.chroma;
        let mut ctx1 = 1;
        // Bit n for each coefficient at place n whose level is above 1.
        let mut greater1 = 0u32;
        let mut rest = sig;
        for _ in 0..sig.count_ones().min(8) {
            let n = 31 - rest.leading_zeros();
            rest ^= 1 << n;
            if e.decision(contexts, base + ctx1) {
                greater1 |= 1 << n;
                ctx1 = 0;
            } else if ctx1 > 0 {
                ctx1 = (ctx1 + 1).min(3);
            }
        }
        self.greater1_ctx = ctx1;
        // The coefficients past the first eight sent no flag.
        let unsent = rest;
        let (high, low) = (31 - sig.leading_zeros(), sig.trailing_zeros());
        let hidden = self.hiding && high - low > 3;
        let first_greater1 = greater1.checked_ilog2();
        let greater2 =
            first_greater1.is_some() && e.decision(contexts, ctx::GREATER2 + set + 4 * self.chroma);
        let count = sig.count_ones() - u32::from(hidden);
        // The signs, the first at the top.
        let mut signs = u64::from(e.bypass_bits(count)) << (64 - count);
        let (mut rice, mut sum) = (0, 0);
        let places = positions(self.scan_idx);
        let mut rest = sig;
        while rest != 0 {
            let n = 31 - rest.leading_zeros();
            rest ^= 1 << n;
            let bit = 1 << n;
            // What the flags say of the level, and whether more of it follows.
            let (mut level, more) = if first_greater1 == Some(n) {
                (2 + i32::from(greater2), greater2)
            } else if unsent & bit != 0 {
                (1, true)
            } else {
                let above = greater1 & bit != 0;
                (1 + i32::from(above), above)
            };
            if more {
                level = level.saturating_add(level_remaining(e, rice)?);
                if level > 3 * (1 << rice) {
                    rice = (rice + 1).min(4);
                }
            }
            let mut value = level.min(32768);
            sum += level & 1;
            if hidden && n == low {
                if sum & 1 != 0 {
                    value = -value;
                }
            } else {
                if signs >> 63 != 0 {
                    value = -value;
                }
                signs <<= 1;
            }
            let [px, py] = places.get(n as usize).copied().unwrap_or_default();
            let (x, y) = (xs * 4 + usize::from(px), ys * 4 + usize::from(py));
            self.extent = [self.extent[0].max(x), self.extent[1].max(y)];
            let at = y << self.log2 | x;
            let value = value.clamp(-32768, 32767);
            if let Some(v) = self.coeffs.get_mut(at) {
                *v = match &self.scale {
                    Some(s) => s.of(value, at),
                    None => value as i16,
                };
            }
        }
        self.hidden |= hidden;
        Ok(())
    }
}
