//! What a level takes: the prices of the bins that say it, by the contexts and by the levels
//! before it in its sub-block, and the squares it leaves.

use crate::cabac::Contexts;
use crate::syntax::residual::{last_place, remaining_bits};
use crate::tables::contexts::ctx;
use crate::tables::engine::COST;

/// A whole bit, in the units of [`COST`].
const ONE: u32 = 32768;

/// What `bits` of those cost at `price` each.
#[inline(always)]
pub(super) fn paid(bits: u32, price: i64) -> i64 {
    i64::from(bits) * price
}

/// The price of a 32768th of a bit: nine tenths of the Lagrangian of a unit's modes, 0.85 *
/// 2^(-8/3) of the square of a step, and that where the plane's quantiser is one and two steps
/// finer than luma's.
const PRICES: [i64; 3] = [247, 311, 392];

/// The binary point of costs against squares of 256ths of a step.
pub(super) const POINT: u32 = 10;

/// What the levels of a block are chosen by.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Weigh<'c> {
    /// The contexts as the unit finds them.
    pub(super) contexts: &'c Contexts,
    /// 1 for a chroma block.
    pub(super) chroma: usize,
    /// The block's scan.
    pub(super) scan: usize,
    /// The context of the block's coded flag.
    pub(super) flag: usize,
    /// The price of a 32768th of a bit.
    pub(super) price: i64,
}

impl<'c> Weigh<'c> {
    /// For blocks of plane `p`, whose quantiser is `finer` steps finer than luma's, with their
    /// coded flag in context `flag`, scanned by `scan`.
    pub(crate) fn new(
        contexts: &'c Contexts,
        (p, finer): (usize, i32),
        scan: usize,
        flag: usize,
    ) -> Self {
        let price = PRICES.get(finer.rem_euclid(3) as usize);
        Self {
            contexts,
            chroma: usize::from(p > 0),
            scan,
            flag,
            price: price.copied().unwrap_or(0) << finer.div_euclid(3).clamp(0, 8),
        }
    }

    /// What a bin of 0 and one of 1 take in context `at`.
    #[inline(always)]
    pub(super) fn bins(&self, at: usize) -> [u32; 2] {
        let state = self.contexts.get(at).copied().unwrap_or(0);
        let [likely, other] = COST
            .get(usize::from(state >> 1))
            .copied()
            .unwrap_or_default();
        if state & 1 == 0 {
            [likely, other]
        } else {
            [other, likely]
        }
    }

    /// The bits that say the last level is at `last`, across and down.
    pub(super) fn last(&self, log2: u32, mut last: [u32; 2]) -> u32 {
        if self.scan == 2 {
            last.swap(0, 1);
        }
        let mut bits = 0;
        for (base, at) in [ctx::LAST_X, ctx::LAST_Y].into_iter().zip(last) {
            let (prefix, [offset, shift], more) = last_place(log2, self.chroma > 0, at);
            let context = |v: u32| base + (offset + (v >> shift)) as usize;
            bits += (0..prefix).map(|v| self.bins(context(v))[1]).sum::<u32>();
            if prefix < 2 * log2 - 1 {
                bits += self.bins(context(prefix))[0];
            }
            bits += ONE * more;
        }
        bits
    }
}

/// What the levels before one in its sub-block leave for it.
#[derive(Debug, Clone, Copy)]
pub(super) struct State {
    /// `greater1Ctx`.
    pub(super) ctx1: u8,
    /// How many there were, up to 8, and whether one was greater than 1.
    pub(super) seen: u8,
    greater: bool,
    /// `cRiceParam`.
    rice: u8,
}

impl State {
    pub(super) const FIRST: Self = Self {
        ctx1: 1,
        seen: 0,
        greater: false,
        rice: 0,
    };

    /// The least level that sends a remainder.
    #[inline(always)]
    pub(super) fn least(&self) -> u32 {
        match (self.seen >= 8, self.greater) {
            (true, _) => 1,
            (_, true) => 2,
            _ => 3,
        }
    }

    /// The same after `level`, 1 or more.
    #[inline(always)]
    pub(super) fn after(mut self, level: u32) -> Self {
        if level > 3 << self.rice && level >= self.least() {
            self.rice = (self.rice + 1).min(4);
        }
        if self.seen < 8 {
            self.seen += 1;
            if level > 1 {
                (self.ctx1, self.greater) = (0, true);
            } else if self.ctx1 > 0 {
                self.ctx1 = (self.ctx1 + 1).min(3);
            }
        }
        self
    }
}

/// What it takes to say of each place in a sub-block that there is no level, and that there is.
#[derive(Debug, Clone, Copy)]
pub(super) struct There {
    pub(super) each: [[u32; 2]; 16],
    /// The first of those of each place and all after it together.
    none: [u32; 17],
}

impl There {
    pub(super) fn new(each: [[u32; 2]; 16]) -> Self {
        let mut none = [0; 17];
        let mut sum = 0;
        for (to, [no, _]) in none.iter_mut().rev().skip(1).zip(each.iter().rev()) {
            sum += no;
            *to = sum;
        }
        Self { each, none }
    }

    /// What it takes to say that there is no level in the places of `from` up to `to`.
    #[inline(always)]
    pub(super) fn without(&self, from: usize, to: usize) -> u32 {
        let past = |n: usize| self.none.get(n).copied().unwrap_or(0);
        past(from).wrapping_sub(past(to))
    }
}

/// What it takes to say that a level isn't or is greater than 1, by [`State::ctx1`], and than 2.
#[derive(Debug, Clone, Copy)]
pub(super) struct Greater(pub(super) [[u32; 2]; 4], pub(super) [u32; 2]);

impl Greater {
    /// The bits of `level`, 1 or more, past the flag that it is there.
    #[inline(always)]
    pub(super) fn bits(&self, state: &State, level: u32) -> u32 {
        let least = state.least();
        let mut bits = ONE;
        if least > 1 {
            let [no, yes] = self
                .0
                .get(usize::from(state.ctx1 & 3))
                .copied()
                .unwrap_or_default();
            if level == 1 {
                return bits + no;
            }
            bits += yes;
            if least > 2 {
                let [no, yes] = self.1;
                bits += if level > 2 { yes } else { no };
            }
        }
        if level >= least {
            bits += ONE * remaining_bits(level - least, state.rice.into());
        }
        bits
    }

    /// The level of a coefficient of `steps` that costs least, and what it costs.
    #[inline(always)]
    pub(super) fn pick(
        &self,
        state: &State,
        steps: u32,
        there: [u32; 2],
        price: i64,
    ) -> (u32, i64) {
        let cost = |level| error(steps, level) + paid(there[1] + self.bits(state, level), price);
        let nearest = ((steps + 128) >> 8).clamp(1, 32766);
        let mut best = (nearest, cost(nearest));
        if nearest > 1 {
            let less = cost(nearest - 1);
            if less < best.1 {
                best = (nearest - 1, less);
            }
        }
        // None at all costs no more than that where the coefficient is small.
        if nearest <= 2 && paid(there[0], price) <= best.1 {
            best = (0, paid(there[0], price));
        }
        best
    }
}

/// The squares that level `level` leaves of a coefficient of `steps`, less what none does.
#[inline(always)]
pub(super) fn error(steps: u32, level: u32) -> i64 {
    let level = i64::from(level) << 8;
    (level * (level - 2 * i64::from(steps))) << POINT
}
