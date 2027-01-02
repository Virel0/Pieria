//! `residual_block_cabac()` (ITU-T H.264, 7.3.5.3.3): a block's significance map and its levels
//! from the highest frequency down (9.3.2.3 and 9.3.3.1.3).

use super::{Cabac, State};
use crate::blocks::last_level;

/// `ctxIdxInc` of `significant_coeff_flag` in a frame 8x8 block by `levelListIdx` (table 9-43).
const SIG_8X8: [u8; 63] = [
    0, 1, 2, 3, 4, 5, 5, 4, 4, 3, 3, 4, 4, 4, 5, 5, 4, 4, 4, 4, 3, 3, 6, 7, 7, 7, 8, 9, 10, 9, 8,
    7, 7, 6, 11, 12, 13, 11, 6, 7, 8, 9, 14, 10, 9, 8, 6, 11, 12, 13, 11, 6, 9, 14, 10, 9, 11, 12,
    13, 11, 14, 10, 12,
];

/// `ctxIdxInc` of `last_significant_coeff_flag` in an 8x8 block by `levelListIdx` (table 9-43).
const LAST_8X8: [u8; 63] = [
    0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8,
];

/// A block category (table 9-42), numbered as `ctxBlockCat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Category {
    LumaDc,
    LumaAc,
    Luma4x4,
    ChromaDc,
    ChromaAc,
    Luma8x8,
}

impl Category {
    /// Where its contexts start (tables 9-34 and 9-40): `coded_block_flag`'s, the significance
    /// flags', the last flags' and the levels'.
    fn contexts(self) -> [usize; 4] {
        match self {
            Self::LumaDc => [85, 105, 166, 227],
            Self::LumaAc => [85 + 4, 105 + 15, 166 + 15, 227 + 10],
            Self::Luma4x4 => [85 + 8, 105 + 29, 166 + 29, 227 + 20],
            Self::ChromaDc => [85 + 12, 105 + 44, 166 + 44, 227 + 30],
            Self::ChromaAc => [85 + 16, 105 + 47, 166 + 47, 227 + 39],
            Self::Luma8x8 => [0, 402, 417, 426],
        }
    }
}

impl Cabac {
    /// Codes `coded_block_flag` with `ctxIdxInc` `inc` (9.3.3.1.1.9).
    pub(super) fn coded_block_flag(&mut self, category: Category, inc: usize, coded: bool) {
        let [base, ..] = category.contexts();
        self.decision(base + inc, coded);
    }

    /// Codes the significance map and levels of a block whose `coded_block_flag` is 1 or
    /// inferred: `levels` in scan order, one of them at least not 0.
    pub(super) fn residual_block(&mut self, category: Category, levels: &[i16]) {
        let Some(last) = last_level(levels) else {
            debug_assert!(false, "a block coded without a level");
            return;
        };
        if category == Category::Luma8x8 {
            let of = |t: &[u8; 63], i: usize| t.get(i).map_or(0, |&v| usize::from(v));
            self.map(category, (levels, last), |i| {
                [of(&SIG_8X8, i), of(&LAST_8X8, i)]
            });
        } else {
            // 4:2:0 chroma DC takes the smaller of i and 2, which is i.
            self.map(category, (levels, last), |i| [i; 2]);
        }
        self.levels(category, levels.get(..=last).unwrap_or_default());
    }

    /// The significance map of `levels` up to the `last` that isn't 0, `inc` being the
    /// `ctxIdxInc` of both flags at each place.
    #[inline(always)]
    fn map(
        &mut self,
        category: Category,
        (levels, last): (&[i16], usize),
        inc: impl Fn(usize) -> [usize; 2],
    ) {
        let [_, sig_base, last_base, _] = category.contexts();
        let (Self { out, ctx, state }, end) = (self, levels.len() - 1);
        let mut s = *state;
        for (i, &level) in levels.iter().enumerate().take(end.min(last + 1)) {
            let [sig, final_] = inc(i);
            s.decision(ctx, out, sig_base + sig, level != 0);
            if level != 0 {
                s.decision(ctx, out, last_base + final_, i == last);
            }
        }
        *state = s;
    }

    /// The levels that aren't 0 of `levels`, from the last on.
    fn levels(&mut self, category: Category, levels: &[i16]) {
        let [.., level_base] = category.contexts();
        let Self { out, ctx, state } = self;
        let mut s = *state;
        let most_above = if category == Category::ChromaDc { 3 } else { 4 };
        let (mut above, mut ones) = (0, 0);
        for &level in levels.iter().rev() {
            if level == 0 {
                continue;
            }
            // `coeff_abs_level_minus1`: a unary prefix of up to 14, then Exp-Golomb of order 0.
            let rest = u32::from(level.unsigned_abs()) - 1;
            let first = if above != 0 { 0 } else { (1 + ones).min(4) };
            s.decision(ctx, out, level_base + first, rest != 0);
            if rest != 0 {
                let at = level_base + 5 + above.min(most_above);
                for _ in 1..rest.min(14) {
                    s.decision(ctx, out, at, true);
                }
                if rest < 14 {
                    s.decision(ctx, out, at, false);
                } else {
                    s.exp_golomb(out, 0, rest - 14);
                }
                above += 1;
            } else {
                ones += 1;
            }
            s.bypass(out, 1, u32::from(level < 0));
        }
        *state = s;
    }

    /// `value` as an Exp-Golomb suffix of order `k` in bypassed bins (9.3.2.3).
    pub(super) fn exp_golomb(&mut self, k: u32, value: u32) {
        self.state.exp_golomb(&mut self.out, k, value);
    }
}

impl State {
    /// [`Cabac::exp_golomb`].
    fn exp_golomb(&mut self, out: &mut Vec<u8>, mut k: u32, mut value: u32) {
        while value >= 1 << k {
            self.bypass(out, 1, 1);
            value -= 1 << k;
            k += 1;
        }
        // A zero, then `k` bits: at most 16 at a time.
        self.bypass(out, 1, 0);
        if k > 0 {
            self.bypass(out, k.min(16), value);
        }
    }
}
