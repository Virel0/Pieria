//! Choosing a transform block's levels by what they cost: the squares each leaves of its
//! coefficient, and the bits it takes, against each other (Ramchandran and Vetterli 1994), and
//! hiding a sign in the parity of a sub-block's levels (ITU-T H.265, 7.4.9.11; Clare, Henry
//! and Jung 2011).
//!
//! The coefficients are gone through once, in the order the syntax codes them: each takes the
//! level nearest to it, the one below or none, whichever costs least with the contexts as the
//! block found them and the choices before it. What it costs to end at each level is noted on
//! the way, as is what a sub-block costs left out.
//!
//! Costs are in 1024ths of the square of a 256th of the quantiser's step.

use crate::cabac::Contexts;
use crate::scan::{positions, sub_blocks};
use crate::simd;
use crate::syntax::residual::{last_place, remaining_bits, significance};
use crate::tables::contexts::ctx;
use crate::tables::engine::COST;

/// A whole bit, in the units of [`COST`].
const ONE: u32 = 32768;

/// What `bits` of those cost at `price` each.
#[inline(always)]
fn paid(bits: u32, price: i64) -> i64 {
    i64::from(bits) * price
}

/// The price of a 32768th of a bit: nine tenths of the Lagrangian of a unit's modes, 0.85 *
/// 2^(-8/3) of the square of a step, and that where the plane's quantiser is one and two steps
/// finer than luma's.
const PRICES: [i64; 3] = [247, 311, 392];

/// The binary point of costs against squares of 256ths of a step.
const POINT: u32 = 10;

/// How far apart the first and the last level of a sub-block are when a sign is hidden.
const APART: usize = 4;

/// What the levels of a block are chosen by.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Weigh<'c> {
    /// The contexts as the unit finds them.
    contexts: &'c Contexts,
    /// 1 for a chroma block.
    chroma: usize,
    /// The block's scan.
    scan: usize,
    /// The context of the block's coded flag.
    flag: usize,
    /// The price of a 32768th of a bit.
    price: i64,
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
    fn bins(&self, at: usize) -> [u32; 2] {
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
    fn last(&self, log2: u32, mut last: [u32; 2]) -> u32 {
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
struct State {
    /// `greater1Ctx`.
    ctx1: u8,
    /// How many there were, and whether one was greater than 1.
    seen: u8,
    greater: bool,
    /// `cRiceParam`.
    rice: u8,
}

impl State {
    const FIRST: Self = Self {
        ctx1: 1,
        seen: 0,
        greater: false,
        rice: 0,
    };

    /// The least level that sends a remainder.
    #[inline(always)]
    fn least(&self) -> u32 {
        match (self.seen >= 8, self.greater) {
            (true, _) => 1,
            (_, true) => 2,
            _ => 3,
        }
    }

    /// The same after `level`, 1 or more.
    #[inline(always)]
    fn after(mut self, level: u32) -> Self {
        if level >= self.least() && level > 3 << self.rice {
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

/// A sub-block's coefficients and the levels chosen for them, in the scan's order.
#[derive(Debug, Clone, Copy)]
struct Sub {
    levels: [u32; 16],
    /// The coefficients' magnitudes in 256ths of a step, and a bit for each that is negative.
    steps: [u32; 16],
    negative: u32,
    /// What it takes to say that there is no level, and that there is.
    there: [[u32; 2]; 16],
    states: [State; 16],
    greater: Greater,
}

/// What it takes to say that a level isn't or is greater than 1, by [`State::ctx1`], and than 2.
#[derive(Debug, Clone, Copy)]
struct Greater([[u32; 2]; 4], [u32; 2]);

impl Greater {
    /// The bits of `level`, 1 or more, past the flag that it is there.
    #[inline(always)]
    fn bits(&self, state: &State, level: u32) -> u32 {
        let least = state.least();
        let mut bits = ONE;
        if least > 1 {
            let [no, yes] = self
                .0
                .get(usize::from(state.ctx1))
                .copied()
                .unwrap_or_default();
            bits += if level > 1 { yes } else { no };
            if least > 2 && level > 1 {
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
    fn pick(&self, state: &State, steps: u32, there: [u32; 2], price: i64) -> (u32, i64) {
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
fn error(steps: u32, level: u32) -> i64 {
    let level = i64::from(level) << 8;
    (level * (level - 2 * i64::from(steps))) << POINT
}

impl Sub {
    /// What `level` costs in place `n`, a bit's price being `price`.
    fn cost(&self, n: usize, level: u32, price: i64) -> i64 {
        let (Some(&steps), Some(there), Some(state)) =
            (self.steps.get(n), self.there.get(n), self.states.get(n))
        else {
            return 0;
        };
        if level == 0 {
            return paid(there[0], price);
        }
        error(steps, level) + paid(there[1] + self.greater.bits(state, level), price)
    }

    /// Makes the parity of the levels, of which `end` count, that of the first one's sign, where
    /// that is hidden: by one more or less in the place where it costs least.
    fn hide(&mut self, end: usize, price: i64) {
        let there = |l: &u32| *l != 0;
        let first = self.levels.iter().position(there).unwrap_or(0);
        let last = self.levels.iter().rposition(there).unwrap_or(0);
        let odd = self.levels.iter().sum::<u32>() & 1;
        if last - first < APART || odd == self.negative >> first & 1 {
            return;
        }
        let mut best = (i64::MAX, 0, 0);
        for (n, (&level, &steps)) in self.levels.iter().zip(&self.steps).enumerate().take(end) {
            let now = self.cost(n, level, price);
            let mut consider = |to: u32| {
                let more = self.cost(n, to, price) - now;
                if more < best.0 {
                    best = (more, n, to);
                }
            };
            // A new first level has a sign of its own, which the new parity must be.
            let right = n > first || self.negative >> n & 1 != odd;
            if level > 0 || (steps > 0 && right) {
                consider(level + 1);
            }
            // The first and the last stay where they are.
            if level > 1 || (level == 1 && n != first && n != last) {
                consider(level - 1);
            }
        }
        if let Some(level) = self.levels.get_mut(best.1) {
            *level = best.2;
        }
    }

    /// Writes the levels to the lines of `block`, `wide` across, from `first` on.
    fn put(&self, block: &mut [i16], (first, wide): (usize, usize), scan: usize) {
        for (n, (&level, [x, y])) in self.levels.iter().zip(positions(scan)).enumerate() {
            if let Some(to) = block.get_mut(first + usize::from(*y) * wide + usize::from(*x)) {
                let level = level as i16;
                *to = if self.negative >> n & 1 != 0 {
                    -level
                } else {
                    level
                };
            }
        }
    }
}

/// The best place found for the last level.
struct End {
    /// What the block costs ended there, less what it does up to its last coefficient.
    cost: i64,
    /// Which sub-block that is and which of its levels, and the sub-block.
    sub: usize,
    place: usize,
    chosen: Sub,
}

/// What is chosen so far.
struct Choice<'c> {
    weigh: Weigh<'c>,
    log2: u32,
    /// What it costs, from the block's last coefficient on.
    sum: i64,
    end: Option<End>,
    /// Whether the last level may still be one not come to: past one greater than 1 it isn't
    /// looked for.
    ending: bool,
    /// `greater1Ctx` as the sub-block before left it.
    ctx1: u8,
    /// For each line of sub-blocks, a bit for each one coded.
    coded: [u16; 9],
}

impl Choice<'_> {
    /// Chooses the levels of sub-block `i` at `at`, whose coefficients in the scan's order are
    /// `coefficients`, `sig` saying which aren't zero, scaled by `scale` to steps; `begun` says
    /// whether there were any before. Returns the sub-block, or nothing if it goes without.
    fn sub(
        &mut self,
        (i, at): (usize, [usize; 2]),
        (coefficients, sig): (&[i16; 16], u32),
        (scale, bits): (u32, u32),
        begun: bool,
    ) -> Option<Sub> {
        let (weigh, price) = (self.weigh, self.weigh.price);
        let [x, y] = at;
        let row = self.coded.get(y).copied().unwrap_or(0);
        let below = self.coded.get(y + 1).copied().unwrap_or(0);
        let near = usize::from((row >> (x + 1) & 1) | (below >> x & 1) << 1);
        let flags = if i > 0 {
            weigh.bins(ctx::CODED_SUB_BLOCK + usize::from(near != 0) + 2 * weigh.chroma)
        } else {
            [0; 2]
        };
        if sig == 0 && i > 0 {
            self.sum += paid(flags[0], price);
            return None;
        }
        let set = usize::from(i > 0 && weigh.chroma == 0) * 2 + usize::from(self.ctx1 == 0);
        let greater1 = ctx::GREATER1 + set * 4 + 16 * weigh.chroma;
        let mut sub = Sub {
            levels: [0; 16],
            steps: [0; 16],
            negative: 0,
            there: [[0; 2]; 16],
            states: [State::FIRST; 16],
            greater: Greater(
                [0, 1, 2, 3].map(|n| weigh.bins(greater1 + n)),
                weigh.bins(ctx::GREATER2 + set + 4 * weigh.chroma),
            ),
        };
        let mut state = State::FIRST;
        let mut own = paid(flags[1], price);
        let mut end: Option<(i64, usize)> = None;
        let from = if begun {
            16
        } else {
            32 - sig.leading_zeros() as usize
        };
        let contexts = significance(weigh.chroma, self.log2, weigh.scan, near, i);
        let places = coefficients.iter().zip(contexts).zip(&mut sub.there);
        for (n, ((&c, context), there)) in places.enumerate().take(from).rev() {
            *there = weigh.bins(context);
            if let Some(slot) = sub.states.get_mut(n) {
                *slot = state;
            }
            if c == 0 {
                own += paid(there[0], price);
                continue;
            }
            let magnitude = u64::from(c.unsigned_abs());
            let steps = ((magnitude * u64::from(scale)) >> (bits - 8)) as u32;
            sub.negative |= u32::from(c < 0) << n;
            if let Some(slot) = sub.steps.get_mut(n) {
                *slot = steps;
            }
            let (level, cost) = sub.greater.pick(&state, steps, *there, price);
            own += cost;
            if level == 0 {
                continue;
            }
            if let Some(slot) = sub.levels.get_mut(n) {
                *slot = level;
            }
            if self.ending {
                // Ended here, nothing before it is sent, nor that it is there.
                let without = cost - paid(there[1], price) - own;
                if end.is_none_or(|(least, _)| without < least) {
                    end = Some((without, n));
                }
                self.ending = level == 1;
            }
            state = state.after(level);
        }
        if state.seen > 0 {
            self.ctx1 = state.ctx1;
        }
        if i > 0 && (state.seen == 0 || own > paid(flags[0], price)) {
            self.sum += paid(flags[0], price);
            self.ending |= end.is_some();
            return None;
        }
        if let Some(row) = self.coded.get_mut(y) {
            *row |= 1 << x;
        }
        if let Some((without, place)) = end {
            let within = positions(weigh.scan).get(place).copied();
            let [px, py] = within.unwrap_or_default().map(u32::from);
            let last = [4 * x as u32 + px, 4 * y as u32 + py];
            let cost = without - self.sum + paid(weigh.last(self.log2, last), price);
            if self.end.as_ref().is_none_or(|end| cost < end.cost) {
                self.end = Some(End {
                    cost,
                    sub: i,
                    place,
                    chosen: sub,
                });
            }
        }
        self.sum += own;
        Some(sub)
    }
}

/// Makes the sub-block whose lines start at `first` in `block`, `wide` across, zeros.
fn clear(block: &mut [i16], (first, wide): (usize, usize)) {
    let lines = block.get_mut(first..).unwrap_or_default().chunks_mut(wide);
    for line in lines.take(4) {
        if let Some(line) = line.get_mut(..4) {
            line.fill(0);
        }
    }
}

/// Chooses the levels of `block`, a transform block of `2^log2` lines that holds its
/// coefficients, by `weigh`, and leaves them in their place. A level is a coefficient times
/// `scale.0` over 2 to the power `scale.1`. Returns whether there are any.
pub(crate) fn choose(weigh: Weigh<'_>, log2: u32, scale: (u32, u32), block: &mut [i16]) -> bool {
    let wide = 1usize << log2;
    let subs = sub_blocks(log2, weigh.scan);
    let first = |[x, y]: [usize; 2]| (y * 4 * wide + x * 4, wide);
    let mut choice = Choice {
        weigh,
        log2,
        sum: 0,
        end: None,
        ending: true,
        ctx1: 1,
        coded: [0; 9],
    };
    let level = simd::level();
    let mut begun = false;
    for (i, at) in subs.iter().enumerate().rev() {
        let at = at.map(usize::from);
        let mut rest = block.get(first(at).0..).unwrap_or_default();
        let lines = std::array::from_fn(|_| {
            let line = rest.first_chunk().unwrap_or(&[0; 4]);
            rest = rest.get(wide..).unwrap_or_default();
            line
        });
        let (coefficients, sig) = simd::gathered(level, lines, weigh.scan);
        if sig == 0 && !begun {
            continue;
        }
        let chosen = choice.sub((i, at), (&coefficients, sig), scale, begun);
        begun = true;
        match chosen {
            Some(mut sub) => {
                sub.hide(16, weigh.price);
                sub.put(block, first(at), weigh.scan);
            }
            None if sig != 0 => clear(block, first(at)),
            None => {}
        }
    }
    let [without, with] = weigh.bins(weigh.flag);
    let end = choice.end.take();
    let worth = |end: &End| {
        end.cost + choice.sum + paid(with, weigh.price) - paid(without, weigh.price) < 0
    };
    let Some(mut end) = end.filter(worth) else {
        return false;
    };
    // What comes after the last level goes, and its sub-block hides a sign of what is left.
    for at in subs.iter().skip(end.sub + 1) {
        clear(block, first(at.map(usize::from)));
    }
    let past = end.chosen.levels.iter_mut().skip(end.place + 1);
    past.for_each(|level| *level = 0);
    end.chosen.hide(end.place + 1, weigh.price);
    if let Some(at) = subs.get(end.sub) {
        let at = first(at.map(usize::from));
        end.chosen.put(block, at, weigh.scan);
    }
    true
}

#[cfg(test)]
mod tests;
