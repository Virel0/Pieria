//! Exponent strategy (ETSI TS 102 366, 7.2.8): which blocks of a frame send new exponents for a
//! channel, and how coarsely.
//!
//! 7.2.8 trades the bits exponents take against how well they fit each block. This encoder
//! makes that trade by counting both in bits and taking the cheapest way to cut the frame's
//! blocks into runs, over every way: each run of blocks shares one set, sent in its first
//! block as D15, D25 or D45. A run costs the bits of its set, plus `weight` bits for each step
//! that a bin's shared exponent falls below the block's own, since a mantissa left with a
//! leading zero spends a bit on nothing.

use super::exponents::{MAX_SLOTS, Role, expanded_sum, shape_as, slots_as};
use super::frame::BLOCKS;
use crate::allocation::BINS;
use crate::exponents::{channel_groups, group_size};

/// A channel's exponents for each block of a frame and how they are sent.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    /// Each block's strategy: 0 to reuse the block before's, 1 to 3 for D15 to D45.
    pub(crate) strategy: [u8; BLOCKS],
    /// The groups each new set is written in.
    pub(crate) groups: [usize; BLOCKS],
    /// The exponents in force in each block, as the decoder will have them.
    pub(crate) exponents: [[u8; BINS]; BLOCKS],
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            strategy: [0; BLOCKS],
            groups: [0; BLOCKS],
            exponents: [[0; BINS]; BLOCKS],
        }
    }
}

#[cfg(test)]
/// Plans a channel's exponents from `raw`, each block's own, for bins up to `end`, as `choice`
/// allows; the LFE channel (`lfe`) has only D15.
pub(crate) fn plan(
    raw: &[[u8; BINS]; BLOCKS],
    end: usize,
    lfe: bool,
    choice: Choice,
    out: &mut Plan,
) {
    let role = if lfe { Role::Lfe } else { Role::Full };
    plan_as(raw, end, role, choice, out);
}

/// [`plan`] for a set of any [`Role`]; the coupling channel's `raw` has its bins shifted down
/// to start at 1, as [`slots_as`] takes them, and `end` counts from there.
pub(crate) fn plan_as(
    raw: &[[u8; BINS]; BLOCKS],
    end: usize,
    role: Role,
    choice: Choice,
    out: &mut Plan,
) {
    let lfe = role == Role::Lfe;
    let first = role.first_bin();
    let strategies: &[u8] = match (lfe, choice) {
        (true, _) => &[1],
        (false, Choice::Any) => &[1, 2, 3],
        (false, Choice::Cheapest) => &[3],
    };
    // best[t]: the cost of blocks before t, and where the run ending at t starts and with
    // which strategy.
    let mut best = [(u32::MAX, 0usize, 1u8); BLOCKS + 1];
    best[0].0 = 0;
    // Each block's exponents summed: what a run loses is the sum of its blocks' less the sum
    // of the shared set's, once per block, as no shared exponent is above a block's own.
    let own: [u32; BLOCKS] = raw.map(|block| {
        let bins = block.iter().take(end).skip(first);
        bins.map(|&e| u32::from(e)).sum()
    });
    let mut values = [0u8; MAX_SLOTS];
    for start in 0..BLOCKS {
        let mut shared = [crate::exponents::MAX_EXPONENT; BINS];
        let mut owned = 0u32;
        let before = best.get(start).map_or(u32::MAX, |b| b.0);
        for stop in start + 1..=BLOCKS {
            if let Some(block) = raw.get(stop - 1) {
                for (s, &e) in shared.iter_mut().zip(block) {
                    *s = (*s).min(e);
                }
            }
            owned += own.get(stop - 1).copied().unwrap_or(0);
            let allowed = match choice {
                Choice::Any => true,
                Choice::Cheapest => start == 0 && stop == BLOCKS,
            };
            if !allowed {
                continue;
            }
            let blocks = (stop - start) as u32;
            // Shaping only lowers the shared set, so it loses at least this much.
            let at_least = owned.saturating_sub(
                blocks
                    * shared
                        .iter()
                        .take(end)
                        .skip(first)
                        .map(|&e| u32::from(e))
                        .sum::<u32>(),
            );
            for &strategy in strategies {
                // The absolute exponent and the groups; a full-bandwidth channel's `gainrng`
                // and `chbwcod` too.
                let groups = if lfe {
                    2
                } else {
                    channel_groups(end, group_size(strategy).unwrap_or(1))
                };
                let bits = 4 + 7 * groups as u32 + role.extra_bits();
                let known = best.get(stop).map_or(0, |b| b.0);
                if before.saturating_add(bits + at_least) >= known {
                    continue;
                }
                slots_as(&shared, end, strategy, role, &mut values);
                // The coupling channel's reference stands for no bin.
                let reference = if first == 1 { u32::from(values[0]) } else { 0 };
                let kept = (expanded_sum(&values, end, strategy) - reference) * blocks;
                let cost = before.saturating_add(bits + owned.saturating_sub(kept));
                if let Some(slot) = best.get_mut(stop)
                    && cost < slot.0
                {
                    *slot = (cost, start, strategy);
                }
            }
        }
    }
    write_plan(raw, end, role, &best, out);
}

/// What strategies a plan may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Any runs and strategies.
    Any,
    /// New D45 exponents in block 0 only: the fewest bits there can be.
    Cheapest,
}

/// Follows `best` back from the frame's end and fills `out` with the runs it found.
fn write_plan(
    raw: &[[u8; BINS]; BLOCKS],
    end: usize,
    role: Role,
    best: &[(u32, usize, u8); BLOCKS + 1],
    out: &mut Plan,
) {
    let mut stop = BLOCKS;
    while stop > 0 {
        let (_, start, strategy) = best.get(stop).copied().unwrap_or((0, 0, 1));
        let mut shared = [crate::exponents::MAX_EXPONENT; BINS];
        for block in raw.iter().take(stop).skip(start) {
            for (s, &e) in shared.iter_mut().zip(block) {
                *s = (*s).min(e);
            }
        }
        let mut shaped = [0u8; BINS];
        let groups = shape_as(&shared, end, strategy, role, &mut shaped);
        for b in start..stop {
            if let (Some(s), Some(g), Some(e)) = (
                out.strategy.get_mut(b),
                out.groups.get_mut(b),
                out.exponents.get_mut(b),
            ) {
                *s = if b == start { strategy } else { 0 };
                *g = groups;
                *e = shaped;
            }
        }
        stop = start;
    }
}

#[cfg(test)]
mod tests;
