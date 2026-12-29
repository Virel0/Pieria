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

use crate::scan::{positions, sub_blocks};
use crate::simd;
use crate::syntax::residual::significance;
use crate::tables::contexts::ctx;

mod price;

#[cfg(test)]
use price::POINT;
pub(crate) use price::Weigh;
use price::{Greater, State, There, error, paid};

/// How far apart the first and the last level of a sub-block are when a sign is hidden.
const APART: usize = 4;

/// The places of the bits of `places`, from the last down.
#[inline(always)]
fn down(mut places: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let last = places.checked_ilog2()?;
        places ^= 1 << last;
        Some(last as usize & 15)
    })
}

/// The levels chosen for a sub-block, in the scan's order, and what they were chosen by. Only
/// the places of coefficients count: elsewhere it holds what another sub-block left.
#[derive(Debug, Clone, Copy)]
struct Sub {
    /// A bit for each coefficient that isn't zero, and for each that is negative.
    sig: u32,
    negative: u32,
    levels: [u32; 16],
    /// The coefficients' magnitudes in 256ths of a step.
    steps: [u32; 16],
    states: [State; 16],
    /// Which of [`Choice::there`] and of [`Choice::greater`] say what flags take.
    flags: [usize; 2],
}

impl Sub {
    const NONE: Self = Self {
        sig: 0,
        negative: 0,
        levels: [0; 16],
        steps: [0; 16],
        states: [State::FIRST; 16],
        flags: [0; 2],
    };

    /// The change to the levels of the first `end` places that makes their parity that of the
    /// first one's sign, where that is hidden: one more or less in the place where it costs
    /// least.
    fn hide(&self, end: usize, by: &Choice<'_>) -> Option<(usize, u32)> {
        let level = |n: usize| self.levels.get(n).copied().unwrap_or(0);
        let held = self.sig & ((1 << end) - 1);
        let (mut there, mut sum) = (0u32, 0);
        for n in down(held) {
            there |= u32::from(level(n) != 0) << n;
            sum += level(n);
        }
        let (first, last) = (there.trailing_zeros() as usize, there.checked_ilog2()?);
        let (last, odd) = (last as usize, sum & 1);
        if last - first < APART || odd == self.negative >> first & 1 {
            return None;
        }
        let (flags, greater) = by.flags(self.flags)?;
        let price = by.weigh.price;
        let mut best = (i64::MAX, 0, 0);
        // The first of the places that cost the least.
        for n in down(held) {
            let (Some(&steps), Some(state), Some(flags)) =
                (self.steps.get(n), self.states.get(n), flags.each.get(n))
            else {
                continue;
            };
            let cost = |level: u32| {
                if level == 0 {
                    return paid(flags[0], price);
                }
                error(steps, level) + paid(flags[1] + greater.bits(state, level), price)
            };
            let level = level(n);
            let now = cost(level);
            // The first and the last stay where they are.
            let less = level > 1 || (level == 1 && n != first && n != last);
            // A new first level has a sign of its own, which the new parity must be.
            let more = level > 0 || (steps > 0 && (n > first || self.negative >> n & 1 != odd));
            for (to, may) in [(level.wrapping_sub(1), less), (level + 1, more)] {
                if may {
                    let more = cost(to) - now;
                    if more <= best.0 {
                        best = (more, n, to);
                    }
                }
            }
        }
        Some((best.1, best.2))
    }

    /// Writes the levels of the first `end` places, but for `change`, to the lines of `block`,
    /// `wide` across, from `first` on, where the coefficients are.
    fn put(
        &self,
        end: usize,
        change: Option<(usize, u32)>,
        block: &mut [i16],
        (first, wide): (usize, usize),
        scan: usize,
    ) {
        let places = positions(scan);
        for n in down(self.sig) {
            let level = match change {
                Some((at, level)) if at == n => level,
                _ if n < end => self.levels.get(n).copied().unwrap_or(0),
                _ => 0,
            };
            let [x, y] = places.get(n).copied().unwrap_or_default().map(usize::from);
            if let Some(to) = block.get_mut(first + y * wide + x) {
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
#[derive(Debug, Clone, Copy)]
struct End {
    /// What the block costs ended there, less what it does up to its last coefficient.
    cost: i64,
    /// Which sub-block that is and which of its levels.
    sub: usize,
    place: usize,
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
    /// What flags take, worked out when first asked for: by which sub-blocks beside one are
    /// coded, the block's first sub-block's last; and by the set of contexts of levels.
    there: [Option<There>; 8],
    greater: [Option<Greater>; 4],
}

impl Choice<'_> {
    /// What flags take, by a sub-block's [`Sub::flags`], if they were worked out.
    #[inline(always)]
    fn flags(&self, [there, greater]: [usize; 2]) -> Option<(&There, &Greater)> {
        let there = self.there.get(there)?.as_ref()?;
        Some((there, self.greater.get(greater)?.as_ref()?))
    }

    /// Works out what the flags of sub-block `i`, those beside it being coded as `near` says,
    /// take, if they aren't known yet, and says which they are.
    #[inline(always)]
    fn know(&mut self, i: usize, near: usize) -> [usize; 2] {
        let weigh = self.weigh;
        let place = near + if i == 0 { 4 } else { 0 };
        if let Some(slot @ None) = self.there.get_mut(place) {
            let contexts = significance(weigh.chroma, self.log2, weigh.scan, near, i);
            *slot = Some(There::new(contexts.map(|at| weigh.bins(at))));
        }
        let set = usize::from(i > 0 && weigh.chroma == 0) * 2 + usize::from(self.ctx1 == 0);
        if let Some(slot @ None) = self.greater.get_mut(set) {
            let first = ctx::GREATER1 + set * 4 + 16 * weigh.chroma;
            *slot = Some(Greater(
                [0, 1, 2, 3].map(|n| weigh.bins(first + n)),
                weigh.bins(ctx::GREATER2 + set + 4 * weigh.chroma),
            ));
        }
        [place, set]
    }

    /// Chooses the levels of sub-block `i` at `at` into `sub`, whose coefficients in the scan's
    /// order are `coefficients`, `sig` saying which aren't zero, scaled by `scale` to steps;
    /// `begun` says whether there were any before. Says whether the sub-block has levels, and
    /// whether the best end is in it now.
    #[inline(always)]
    fn sub(
        &mut self,
        (i, at): (usize, [usize; 2]),
        (coefficients, sig): (&[i16; 16], u32),
        (scale, bits): (u32, u32),
        begun: bool,
        sub: &mut Sub,
    ) -> [bool; 2] {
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
            return [false; 2];
        }
        sub.flags = self.know(i, near);
        (sub.sig, sub.negative) = (sig, 0);
        let Some((there, greater)) = self.flags(sub.flags) else {
            return [false; 2];
        };
        let mut state = State::FIRST;
        let mut own = paid(flags[1], price);
        let mut end: Option<(i64, usize)> = None;
        let mut ending = self.ending;
        // The place after which all is counted.
        let mut from = if begun {
            16
        } else {
            sig.checked_ilog2().map_or(0, |last| last as usize + 1)
        };
        for n in down(sig) {
            own += paid(there.without(n + 1, from), price);
            from = n;
            let c = coefficients.get(n).copied().unwrap_or(0);
            let flags = there.each.get(n).copied().unwrap_or_default();
            let magnitude = u64::from(c.unsigned_abs());
            let steps = ((magnitude * u64::from(scale)) >> (bits - 8)) as u32;
            let (level, cost) = greater.pick(&state, steps, flags, price);
            sub.negative |= u32::from(c < 0) << n;
            if let (Some(a), Some(b), Some(c)) = (
                sub.steps.get_mut(n),
                sub.states.get_mut(n),
                sub.levels.get_mut(n),
            ) {
                (*a, *b, *c) = (steps, state, level);
            }
            own += cost;
            if level == 0 {
                continue;
            }
            if ending {
                // Ended here, nothing before it is sent, nor that it is there.
                let without = cost - paid(flags[1], price) - own;
                if end.is_none_or(|(least, _)| without < least) {
                    end = Some((without, n));
                }
                ending = level == 1;
            }
            state = state.after(level);
        }
        own += paid(there.without(0, from), price);
        self.ending = ending;
        if state.seen > 0 {
            self.ctx1 = state.ctx1;
        }
        if i > 0 && (state.seen == 0 || own > paid(flags[0], price)) {
            self.sum += paid(flags[0], price);
            self.ending |= end.is_some();
            return [false; 2];
        }
        if let Some(row) = self.coded.get_mut(y) {
            *row |= 1 << x;
        }
        let best = end.is_some_and(|(without, place)| {
            let within = positions(weigh.scan).get(place).copied();
            let [px, py] = within.unwrap_or_default().map(u32::from);
            let last = [4 * x as u32 + px, 4 * y as u32 + py];
            let cost = without - self.sum + paid(weigh.last(self.log2, last), price);
            let best = self.end.is_none_or(|end| cost < end.cost);
            if best {
                let sub = i;
                self.end = Some(End { cost, sub, place });
            }
            best
        });
        self.sum += own;
        [true, best]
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
        there: [None; 8],
        greater: [None; 4],
    };
    // The sub-block at work, and the one that the best end is in.
    let mut both = [Sub::NONE; 2];
    let [now, kept] = &mut both;
    let (mut now, mut kept) = (now, kept);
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
        let [any, best] = choice.sub((i, at), (&coefficients, sig), scale, begun, now);
        begun = true;
        if any {
            now.put(16, now.hide(16, &choice), block, first(at), weigh.scan);
        } else if sig != 0 {
            clear(block, first(at));
        }
        if best {
            std::mem::swap(&mut now, &mut kept);
        }
    }
    let [without, with] = weigh.bins(weigh.flag);
    let worth = |end: &End| {
        end.cost + choice.sum + paid(with, weigh.price) - paid(without, weigh.price) < 0
    };
    let Some(end) = choice.end.filter(worth) else {
        return false;
    };
    // What comes after the last level goes, and its sub-block hides a sign of what is left.
    for at in subs.iter().skip(end.sub + 1) {
        clear(block, first(at.map(usize::from)));
    }
    if let Some(at) = subs.get(end.sub) {
        let (at, end) = (first(at.map(usize::from)), end.place + 1);
        kept.put(end, kept.hide(end, &choice), block, at, weigh.scan);
    }
    true
}

#[cfg(test)]
mod tests;
