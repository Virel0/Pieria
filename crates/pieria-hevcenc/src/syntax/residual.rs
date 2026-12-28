//! `residual_coding( )` (ITU-T H.265, 7.3.8.11): a transform block's levels as bins, with the
//! contexts of 9.3.4.2.4 to 9.3.4.2.7 and the binarisations of 9.3.3.

use crate::cabac::Bins;
use crate::scan::{positions, sub_blocks, within};
use crate::simd;
use crate::tables::contexts::ctx;

/// `sig_coeff_flag`'s context increments (9.3.4.2.5) by scan, then by which neighbouring
/// sub-blocks are coded (right, below, both), or last for a block of 4x4, then by the
/// coefficient's place in the scan.
static SIG: [[[u8; 16]; 5]; 3] = [near(0), near(1), near(2)];

/// `ctxIdxMap` (9.3.4.2.5), for blocks of 4x4.
const SIG_4X4: [u8; 16] = [0, 1, 4, 5, 2, 3, 4, 5, 6, 6, 8, 8, 7, 7, 8, 8];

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

/// A transform block to write.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Block<'a> {
    /// The levels, line by line, `1 << log2` a line. Not all zero.
    pub(crate) levels: &'a [i16],
    /// Its size.
    pub(crate) log2: u32,
    /// Whether it is of chroma.
    pub(crate) chroma: bool,
    /// `scanIdx`: 0 diagonal, 1 horizontal, 2 vertical.
    pub(crate) scan: usize,
    /// Whether signs are hidden.
    pub(crate) hide: bool,
}

impl Block<'_> {
    /// Sub-block (`xs`, `ys`)'s levels in the scan's order, and a bit for each that isn't zero.
    #[inline]
    fn sub(&self, [xs, ys]: [u8; 2]) -> ([i16; 16], u32) {
        let first = usize::from(ys) << (self.log2 + 2) | usize::from(xs) << 2;
        let mut rest = self.levels.get(first..).unwrap_or_default();
        let lines = std::array::from_fn(|_| {
            let line = rest.first_chunk().unwrap_or(&[0; 4]);
            rest = rest.get(1 << self.log2..).unwrap_or_default();
            line
        });
        simd::gathered(simd::level(), lines, self.scan)
    }
}

/// `last_sig_coeff_x_prefix` or `_y_prefix` (`base`) for position `at`, and the suffix to
/// follow: its bits and how many.
fn last_prefix<B: Bins>(b: &mut B, base: usize, block: &Block<'_>, at: u32) -> (u32, u32) {
    let log2 = block.log2;
    let (prefix, [offset, shift], bits) = last_place(log2, block.chroma, at);
    for v in 0..prefix {
        b.decision(base + (offset + (v >> shift)) as usize, true);
    }
    if prefix < (log2 << 1) - 1 {
        b.decision(base + (offset + (prefix >> shift)) as usize, false);
    }
    (at & ((1 << bits) - 1), bits)
}

/// `coeff_abs_level_remaining` (9.3.3.11) of `value` with Rice parameter `rice`.
fn remaining<B: Bins>(b: &mut B, value: u32, rice: u32) {
    if value < 4 << rice {
        let prefix = value >> rice;
        b.bypass_bits((1 << (prefix + 1)) - 2, prefix + 1);
        b.bypass_bits(value & ((1 << rice) - 1), rice);
        return;
    }
    let mut prefix = 4;
    while prefix < 32 && value >= ((1 << (prefix - 2)) + 2) << rice {
        prefix += 1;
    }
    for _ in 0..prefix {
        b.bypass(true);
    }
    b.bypass(false);
    let rest = value - (((1 << (prefix - 3)) + 2) << rice);
    let bits = prefix - 3 + rice;
    if bits > 16 {
        b.bypass_bits(rest >> 16, bits - 16);
        b.bypass_bits(rest & 0xFFFF, 16);
    } else {
        b.bypass_bits(rest, bits);
    }
}

/// How the place `at` of a block's last level is sent, across or down: the bins of 1 that say
/// about where, the offset and the shift of their contexts, and how many bits follow.
#[inline(always)]
pub(crate) fn last_place(log2: u32, chroma: bool, at: u32) -> (u32, [u32; 2], u32) {
    let contexts = if chroma {
        [15, log2 - 2]
    } else {
        [3 * (log2 - 2) + ((log2 - 1) >> 2), (log2 + 1) >> 2]
    };
    if at < 4 {
        return (at, contexts, 0);
    }
    let bits = at.ilog2() - 1;
    (2 * (bits + 1) + (at >> bits & 1), contexts, bits)
}

/// How many bits [`remaining`] sends `value` in.
#[inline(always)]
pub(crate) fn remaining_bits(value: u32, rice: u32) -> u32 {
    let past = value >> rice;
    if past < 4 {
        return past + 1 + rice;
    }
    // A prefix one longer for each doubling past the first four.
    2 * (past - 2).ilog2() + 4 + rice
}

/// The contexts of the `sig_coeff_flag`s of sub-block `i` in the scan's order, those to its
/// right and below being coded as `near` says.
#[inline(always)]
pub(crate) fn significance(
    chroma: usize,
    log2: u32,
    scan: usize,
    near: usize,
    i: usize,
) -> [usize; 16] {
    let (row, base) = if log2 == 2 {
        (4, 0)
    } else {
        let base = match (chroma, log2, scan) {
            (0, 3, 0) => 9,
            (0, 3, _) => 15,
            (0, ..) => 21,
            (_, 3, _) => 9,
            _ => 12,
        };
        // Luma's sub-blocks but the first have contexts of their own.
        (near, base + if chroma == 0 && i > 0 { 3 } else { 0 })
    };
    let first = ctx::SIG + 27 * chroma;
    let incs = SIG.get(scan).and_then(|s| s.get(row));
    let mut out = incs
        .copied()
        .unwrap_or_default()
        .map(|inc| first + base + usize::from(inc));
    if i == 0 {
        out[0] = first;
    }
    out
}

/// Writes `block`.
pub(crate) fn residual<B: Bins>(b: &mut B, block: &Block<'_>) {
    let subs = sub_blocks(block.log2, block.scan);
    let found = subs.iter().enumerate().rev().find_map(|(i, &at)| {
        let (levels, sig) = block.sub(at);
        (sig != 0).then_some((i, at, levels, sig))
    });
    let Some((last_sub, [xs, ys], mut levels, mut sig)) = found else {
        return;
    };
    let last_place = 31 - sig.leading_zeros();
    let [px, py] = positions(block.scan)
        .get(last_place as usize)
        .copied()
        .unwrap_or_default();
    let mut last = [u32::from(xs * 4 + px), u32::from(ys * 4 + py)];
    if block.scan == 2 {
        last.swap(0, 1);
    }
    let x = last_prefix(b, ctx::LAST_X, block, last[0]);
    let y = last_prefix(b, ctx::LAST_Y, block, last[1]);
    b.bypass_bits(x.0, x.1);
    b.bypass_bits(y.0, y.1);
    let chroma = usize::from(block.chroma);
    let mut state = Levels {
        log2: block.log2,
        chroma,
        scan: block.scan,
        greater1_ctx: 1,
        hide: block.hide,
    };
    // For each line of sub-blocks, a bit for each one coded.
    let mut coded_subs = [0u16; 9];
    for (i, &[xs, ys]) in subs.iter().enumerate().take(last_sub + 1).rev() {
        if i != last_sub {
            (levels, sig) = block.sub([xs, ys]);
        }
        let (xs, ys) = (usize::from(xs), usize::from(ys));
        let row = coded_subs.get(ys).copied().unwrap_or(0);
        let below = coded_subs.get(ys + 1).copied().unwrap_or(0);
        let near = usize::from((row >> (xs + 1) & 1) | (below >> xs & 1) << 1);
        if i != last_sub && i > 0 {
            let inc = usize::from(near != 0) + 2 * chroma;
            b.decision(ctx::CODED_SUB_BLOCK + inc, sig != 0);
            if sig == 0 {
                continue;
            }
        }
        if let Some(r) = coded_subs.get_mut(ys) {
            *r |= 1 << xs;
        }
        let last = (i == last_sub).then_some(last_place);
        state.significant(b, sig, i, near, last);
        if sig != 0 {
            state.levels(b, &levels, sig, i);
        }
    }
}

/// What a block's sub-blocks share.
struct Levels {
    log2: u32,
    chroma: usize,
    scan: usize,
    /// `greater1Ctx` as the sub-block before left it.
    greater1_ctx: usize,
    /// Whether signs are hidden.
    hide: bool,
}

impl Levels {
    /// The `sig_coeff_flag`s of sub-block `i`, whose coefficients `sig` aren't zero: all of them,
    /// or those before the block's `last`.
    #[inline(always)]
    fn significant<B: Bins>(&self, b: &mut B, sig: u32, i: usize, near: usize, last: Option<u32>) {
        let contexts = significance(self.chroma, self.log2, self.scan, near, i);
        let from = last.map_or(16, |n| n as usize);
        for (n, &at) in contexts.iter().enumerate().take(from).skip(1).rev() {
            b.decision(at, sig >> n & 1 != 0);
        }
        if from == 0 {
            return;
        }
        // The first coefficient is there if no other of a sub-block sent as coded is.
        if last.is_none() && i > 0 && sig == 1 {
            return;
        }
        b.decision(contexts[0], sig & 1 != 0);
    }

    /// The levels of sub-block `i` past their `sig_coeff_flag`s: `levels` in the scan's order,
    /// those of `sig` not zero.
    #[inline(always)]
    fn levels<B: Bins>(&mut self, b: &mut B, levels: &[i16; 16], sig: u32, i: usize) {
        let mut set = if i == 0 || self.chroma > 0 { 0 } else { 2 };
        if self.greater1_ctx == 0 {
            set += 1;
        }
        let abs = |n: u32| {
            levels
                .get(n as usize)
                .map_or(0, |l| u32::from(l.unsigned_abs()))
        };
        let base = ctx::GREATER1 + set * 4 + 16 * self.chroma;
        let mut ctx1 = 1;
        let mut first_greater1 = None;
        let mut rest = sig;
        for _ in 0..sig.count_ones().min(8) {
            let n = 31 - rest.leading_zeros();
            rest ^= 1 << n;
            let greater = abs(n) > 1;
            b.decision(base + ctx1, greater);
            if greater {
                ctx1 = 0;
                first_greater1.get_or_insert(n);
            } else if ctx1 > 0 {
                ctx1 = (ctx1 + 1).min(3);
            }
        }
        self.greater1_ctx = ctx1;
        // The coefficients past the first eight send no flag.
        let unsent = rest;
        if let Some(n) = first_greater1 {
            b.decision(ctx::GREATER2 + set + 4 * self.chroma, abs(n) > 2);
        }
        let mut signs = 0;
        let mut rest = sig;
        while rest != 0 {
            let n = 31 - rest.leading_zeros();
            rest ^= 1 << n;
            signs = signs << 1 | u32::from(levels.get(n as usize).is_some_and(|&l| l < 0));
        }
        // The parity of the levels is the first one's sign where the two ends are far apart.
        let ends = 31 - sig.leading_zeros() - sig.trailing_zeros();
        if self.hide && ends > 3 {
            debug_assert!(
                (levels
                    .iter()
                    .map(|&l| u32::from(l.unsigned_abs()))
                    .sum::<u32>()
                    ^ signs)
                    & 1
                    == 0,
                "a hidden sign isn't the levels' parity"
            );
            b.bypass_bits(signs >> 1, sig.count_ones() - 1);
        } else {
            b.bypass_bits(signs, sig.count_ones());
        }
        let mut rice = 0;
        let mut rest = sig;
        while rest != 0 {
            let n = 31 - rest.leading_zeros();
            rest ^= 1 << n;
            let least = if first_greater1 == Some(n) {
                3
            } else if unsent >> n & 1 != 0 {
                1
            } else {
                2
            };
            let level = abs(n);
            if level >= least {
                remaining(b, level - least, rice);
                if level > 3 * (1 << rice) {
                    rice = (rice + 1).min(4);
                }
            }
        }
    }
}
