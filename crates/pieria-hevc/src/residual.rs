//! `residual_coding( )` (ITU-T H.265, 7.3.8.11): a transform block's coefficient levels, with
//! the context selection of 9.3.4.2.3 to 9.3.4.2.7 and sign data hiding.

use crate::cabac::ctx;
use crate::error::Corrupt;
use crate::scan::{positions, sub_blocks};
use crate::slice::SliceDecoder;
use crate::tools::Tool;

/// `ctxIdxMap` (table 9-50): `sig_coeff_flag`'s context in a 4x4 block, by `y << 2 | x`.
const SIG_4X4: [u8; 16] = [0, 1, 4, 5, 2, 3, 4, 5, 6, 6, 8, 8, 7, 7, 8, 8];

/// What a transform block's coefficients are, besides their levels.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Coded {
    /// `transform_skip_flag`.
    pub(crate) skip: bool,
    /// The last column and line holding a level that isn't zero.
    pub(crate) extent: [usize; 2],
}

/// `sig_coeff_flag`'s `ctxInc` (9.3.4.2.5) at (`x`, `y`) of the block, in sub-block `sub`,
/// with `prev` telling which of the sub-blocks to the right (1) and below (2) are coded.
#[inline]
fn sig_ctx(
    log2: u32,
    c: usize,
    scan_idx: usize,
    [x, y]: [usize; 2],
    sub: [u8; 2],
    prev: u8,
) -> usize {
    let sig = if log2 == 2 {
        usize::from(SIG_4X4.get(y << 2 | x).copied().unwrap_or(0))
    } else if x + y == 0 {
        0
    } else {
        let (xp, yp) = (x & 3, y & 3);
        let by = |p: usize| 2usize.saturating_sub(p);
        let mut s = match prev {
            0 if xp + yp == 0 => 2,
            0 => usize::from(xp + yp < 3),
            1 => by(yp),
            2 => by(xp),
            _ => 2,
        };
        if c == 0 {
            if sub != [0, 0] {
                s += 3;
            }
            s += match (log2, scan_idx) {
                (3, 0) => 9,
                (3, _) => 15,
                _ => 21,
            };
        } else {
            s += if log2 == 3 { 9 } else { 12 };
        }
        s
    };
    if c == 0 { sig } else { 27 + sig }
}

impl SliceDecoder<'_> {
    /// Reads `last_sig_coeff_x_prefix` or the y one, from the contexts at `base` (9.3.4.2.3).
    fn last_prefix(&mut self, base: usize, log2: u32, c: usize) -> u32 {
        let (offset, shift) = if c == 0 {
            (3 * (log2 - 2) + ((log2 - 1) >> 2), (log2 + 1) >> 2)
        } else {
            (15, log2 - 2)
        };
        let most = (log2 << 1) - 1;
        let mut v = 0;
        while v < most && self.cabac.decision(base + (offset + (v >> shift)) as usize) {
            v += 1;
        }
        v
    }

    /// `LastSignificantCoeffX` or Y from its prefix, reading its suffix if it has one.
    fn last_position(&mut self, prefix: u32) -> usize {
        if prefix <= 3 {
            return prefix as usize;
        }
        let bits = (prefix >> 1) - 1;
        (((2 + (prefix & 1)) << bits) + self.cabac.bypass_bits(bits)) as usize
    }

    /// `coeff_abs_level_remaining` with Rice parameter `rice` (9.3.3.11).
    #[inline]
    fn level_remaining(&mut self, rice: u32) -> Result<i32, Corrupt> {
        let mut prefix = 0;
        while self.cabac.bypass() {
            prefix += 1;
            if prefix > 20 {
                return Err(Corrupt);
            }
        }
        Ok(if prefix <= 3 {
            (prefix << rice) + self.cabac.bypass_bits(rice)
        } else {
            let bits = prefix - 3 + rice;
            (((1 << (prefix - 3)) + 2) << rice) + self.cabac.bypass_bits(bits)
        } as i32)
    }

    /// `residual_coding( )` for a block `1 << log2` samples across of component `c`, scanned
    /// by `scan_idx`: its levels go to the scratch coefficients, a line after another.
    pub(crate) fn residual_coding(
        &mut self,
        bypass: bool,
        log2: u32,
        c: usize,
        scan_idx: usize,
    ) -> Result<Coded, Corrupt> {
        let n = 1usize << log2;
        self.scratch.coeffs.get_mut(..n * n).ok_or(Corrupt)?.fill(0);
        let skip = self.pps.transform_skip_enabled
            && !bypass
            && log2 == 2
            && self
                .cabac
                .decision(ctx::TRANSFORM_SKIP + usize::from(c > 0));
        let px = self.last_prefix(ctx::LAST_X, log2, c);
        let py = self.last_prefix(ctx::LAST_Y, log2, c);
        let mut last = [self.last_position(px), 0];
        last[1] = self.last_position(py);
        if scan_idx == 2 {
            last.swap(0, 1);
        }
        let subs = sub_blocks(log2, scan_idx);
        let places = positions(scan_idx);
        let find = |list: &[[u8; 2]], x: usize, y: usize| {
            list.iter()
                .position(|&[a, b]| usize::from(a) == x && usize::from(b) == y)
        };
        let last_sub = find(subs, last[0] >> 2, last[1] >> 2).ok_or(Corrupt)?;
        let last_place = find(places, last[0] & 3, last[1] & 3).ok_or(Corrupt)?;
        let mut state = Levels {
            log2,
            c,
            scan_idx,
            bypass,
            coded_subs: [0; 8],
            greater1_ctx: 1,
            extent: [0, 0],
        };
        for i in (0..=last_sub).rev() {
            let sub = subs.get(i).copied().ok_or(Corrupt)?;
            let first = (i == last_sub).then_some(last_place);
            self.sub_block(&mut state, sub, i, first)?;
        }
        if skip {
            self.tools.hit(Tool::TransformSkip);
        }
        Ok(Coded {
            skip,
            extent: state.extent,
        })
    }

    /// One 4x4 sub-block's levels: `sub` its place among the block's, `i` its place in scan
    /// order, `last` the place of the block's last significant coefficient if it is in it.
    fn sub_block(
        &mut self,
        s: &mut Levels,
        sub: [u8; 2],
        i: usize,
        last: Option<usize>,
    ) -> Result<(), Corrupt> {
        let [xs, ys] = sub.map(usize::from);
        let row = |y: usize| s.coded_subs.get(y).copied().unwrap_or(0);
        let prev = ((row(ys) >> (xs + 1) & 1) | (row(ys + 1) >> xs & 1) << 1) as u8;
        let chroma = usize::from(s.c > 0);
        let sent = last.is_none() && i > 0;
        let inc = usize::from(prev != 0) + 2 * chroma;
        if sent && !self.cabac.decision(ctx::CODED_SUB_BLOCK + inc) {
            return Ok(());
        }
        if let Some(r) = s.coded_subs.get_mut(ys) {
            *r |= 1 << xs;
        }
        let places = positions(s.scan_idx);
        let at = |n: usize| {
            let [px, py] = places.get(n).copied().unwrap_or_default().map(usize::from);
            [xs * 4 + px, ys * 4 + py]
        };
        // sig_coeff_flag: bit n of `sig` for the coefficient at place n.
        let mut sig = 0u32;
        let mut infer_dc = sent;
        let mut from = 16;
        if let Some(n) = last {
            sig = 1 << n;
            from = n;
        }
        for n in (0..from).rev() {
            if n > 0 || !infer_dc {
                let inc = sig_ctx(s.log2, s.c, s.scan_idx, at(n), sub, prev);
                if self.cabac.decision(ctx::SIG + inc) {
                    sig |= 1 << n;
                    infer_dc = false;
                }
            } else {
                sig |= 1;
            }
        }
        if sig == 0 {
            return Ok(());
        }
        self.levels(s, sig, i, at)
    }

    /// The levels of a sub-block's significant coefficients `sig`, after their flags.
    fn levels(
        &mut self,
        s: &mut Levels,
        sig: u32,
        i: usize,
        at: impl Fn(usize) -> [usize; 2],
    ) -> Result<(), Corrupt> {
        let chroma = usize::from(s.c > 0);
        let mut set = if i == 0 || s.c > 0 { 0 } else { 2 };
        if s.greater1_ctx == 0 {
            set += 1;
        }
        s.greater1_ctx = 1;
        let mut abs = [0i32; 16];
        let mut first_greater1 = None;
        let mut sent = 0;
        let coefficients = |sig: u32| (0..16usize).rev().filter(move |n| sig >> n & 1 != 0);
        for n in coefficients(sig) {
            let mut level = 1;
            if sent < 8 {
                sent += 1;
                let inc = set * 4 + s.greater1_ctx.min(3) + 16 * chroma;
                if self.cabac.decision(ctx::GREATER1 + inc) {
                    level = 2;
                    s.greater1_ctx = 0;
                    first_greater1.get_or_insert(n);
                } else if s.greater1_ctx > 0 {
                    s.greater1_ctx += 1;
                }
            }
            if let Some(a) = abs.get_mut(n) {
                *a = level;
            }
        }
        let (high, low) = (31 - sig.leading_zeros(), sig.trailing_zeros());
        let hidden = self.pps.sign_data_hiding_enabled && !s.bypass && high - low > 3;
        if let Some(n) = first_greater1
            && self.cabac.decision(ctx::GREATER2 + set + 4 * chroma)
            && let Some(a) = abs.get_mut(n)
        {
            *a = 3;
        }
        let count = sig.count_ones() - u32::from(hidden);
        let mut signs = self.cabac.bypass_bits(count) << ((32 - count) % 32);
        if count == 0 {
            signs = 0;
        }
        let (mut seen, mut rice, mut sum) = (0, 0u32, 0i32);
        let n_log2 = s.log2;
        for n in coefficients(sig) {
            let mut level = abs.get(n).copied().unwrap_or(1);
            let threshold = match (seen < 8, first_greater1 == Some(n)) {
                (true, true) => 3,
                (true, false) => 2,
                _ => 1,
            };
            seen += 1;
            if level == threshold {
                level = level.saturating_add(self.level_remaining(rice)?);
                if level > 3 * (1 << rice) {
                    rice = (rice + 1).min(4);
                }
            }
            let mut value = level.min(32768);
            let last_hidden = hidden && n as u32 == low;
            if !last_hidden {
                if signs >> 31 != 0 {
                    value = -value;
                }
                signs <<= 1;
            }
            if hidden {
                sum += level & 1;
                if last_hidden && sum & 1 != 0 {
                    value = -value;
                }
            }
            let [x, y] = at(n);
            s.extent = [s.extent[0].max(x), s.extent[1].max(y)];
            if let Some(v) = self.scratch.coeffs.get_mut(y << n_log2 | x) {
                *v = value.clamp(-32768, 32767);
            }
        }
        if hidden {
            self.tools.hit(Tool::SignHidden);
        }
        Ok(())
    }
}

/// What a transform block's sub-blocks share while its levels are read.
struct Levels {
    log2: u32,
    c: usize,
    scan_idx: usize,
    bypass: bool,
    /// For each line of sub-blocks, a bit for each one coded.
    coded_subs: [u16; 8],
    /// `greater1Ctx` as the last `coeff_abs_level_greater1_flag` left it (9.3.4.2.6).
    greater1_ctx: usize,
    extent: [usize; 2],
}
