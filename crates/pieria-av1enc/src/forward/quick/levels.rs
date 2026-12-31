//! A block's levels from its samples and its prediction in one go: the differences, the DCT
//! both ways, and each coefficient's level with the end of the block.

use super::{Quick, turn};
use crate::forward::Room;
use crate::simd::quant::Rule;

/// How coefficients become levels at one quantizer, for each size of transform: the rules
/// of `crate::quant` with a coefficient counted in steps.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Steps {
    /// What a coefficient at the scale of [`crate::forward::Forward`]'s is multiplied by to
    /// count in steps: one over the step.
    by: [f32; 4],
    /// The same for the first coefficient, whose step is its own.
    first_by: [f32; 4],
    /// What is added before rounding down, and the same for the first coefficient.
    round: [f32; 2],
    /// The steps below which a coefficient's level is 0: a level of ±1 isn't worth its bits.
    kept: [f32; 4],
    /// The same for the last level of a block, which costs more.
    last: [f32; 4],
    /// The largest level, and the first coefficient's.
    most: [[i32; 2]; 4],
}

impl Steps {
    /// The steps where `rules` gives, for a size, the rule of its coefficients, that of
    /// the first, and what the last level of ±1 must save.
    pub(crate) fn new(rules: impl Fn(usize) -> (Rule, Rule, f64)) -> Self {
        let mut steps = Self::default();
        for tx in 0..4 {
            let (rule, first, last) = rules(tx);
            // A level of 2 or more is kept whatever it is worth.
            let kept = |worth: f64| {
                let from = Rule { worth, ..rule }.kept_from() / rule.step;
                from.min(2.0 - rule.round) as f32
            };
            let set = |into: &mut [f32; 4], v: f32| into.get_mut(tx).map(|x| *x = v);
            set(&mut steps.by, (1.0 / rule.step) as f32);
            set(&mut steps.first_by, (1.0 / first.step) as f32);
            set(&mut steps.kept, kept(rule.worth));
            set(&mut steps.last, kept(last));
            if let Some(most) = steps.most.get_mut(tx) {
                *most = [rule.most, first.most];
            }
            steps.round = [rule.round as f32, first.round as f32];
        }
        steps
    }

    /// The steps below which a coefficient other than the first of the transform
    /// `4 << tx` wide gets no level, whatever its place.
    fn none_below(&self, tx: usize) -> f32 {
        let [round, _] = self.round;
        self.kept.get(tx).copied().unwrap_or(0.0).min(1.0 - round)
    }
}

/// What [`Quick::levels`] made of a block.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Made {
    /// The end of the block: one more than the last place in the scan of a level that
    /// isn't 0.
    pub(crate) end: usize,
    /// How many rows of levels were written, from the first: the rest were left as they
    /// were, and would all be 0.
    pub(crate) rows: usize,
}

/// A block's differences between its samples and its prediction.
pub(crate) trait Differences {
    /// Each difference of the block `N` wide into `rows`, by rows; false, with nothing
    /// promised of `rows`, unless the block is of that size.
    fn fill<const N: usize>(&self, rows: &mut [[f32; N]]) -> bool;
}

impl Differences for (&[u16], &[u16]) {
    fn fill<const N: usize>(&self, rows: &mut [[f32; N]]) -> bool {
        let (source, pred) = *self;
        if source.len() != N * N || pred.len() != N * N {
            return false;
        }
        let samples = source
            .as_chunks::<N>()
            .0
            .iter()
            .zip(pred.as_chunks::<N>().0);
        for (row, (s, p)) in rows.iter_mut().zip(samples) {
            for ((v, &s), &p) in row.iter_mut().zip(s).zip(p) {
                *v = (i32::from(s) - i32::from(p)) as f32;
            }
        }
        true
    }
}

impl Quick {
    /// The levels of the block `source` predicted as `pred`, `4 << tx` wide, into `levels`
    /// by rows, which must hold zeros; nothing, and an end of 0, unless each holds the
    /// block.
    pub(crate) fn levels(
        &self,
        block: (&[u16], &[u16]),
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> Made {
        self.levels_of(&block, tx, steps, levels, room)
    }

    /// [`Quick::levels`] of a block whose differences `block` gives.
    pub(crate) fn levels_of(
        &self,
        block: &impl Differences,
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> Made {
        match tx {
            0 => self.made::<4>(block, tx, steps, levels, room),
            1 => self.made::<8>(block, tx, steps, levels, room),
            2 => self.made::<16>(block, tx, steps, levels, room),
            _ => self.made::<32>(block, tx, steps, levels, room),
        }
    }

    /// [`Quick::levels`] for a block `N` wide: the DCT down its columns, then along the
    /// rows that can still hold a level, four, eight, sixteen or all of them.
    fn made<const N: usize>(
        &self,
        block: &impl Differences,
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> Made {
        let (into, []) = levels.as_chunks_mut::<N>() else {
            return Made::default();
        };
        if into.len() != N {
            return Made::default();
        }
        // The room is never made smaller: a block of another size would only have it
        // filled with zeros again, and every value read is written first.
        let [x, spare] = &mut room.narrow;
        for v in [&mut *x, &mut *spare] {
            if v.len() < N * N {
                v.resize(N * N, 0.0);
            }
        }
        let (Some(x), Some(spare)) = (x.get_mut(..N * N), spare.get_mut(..N * N)) else {
            return Made::default();
        };
        let (rows, _) = x.as_chunks_mut::<N>();
        if !block.fill(rows) {
            return Made::default();
        }
        self.columns(rows, spare.as_chunks_mut::<N>().0);
        let live = self.live(rows, tx, steps);
        let end = match live {
            ..=4 => self.across::<N, 4>(tx, steps, levels, room),
            5..=8 => self.across::<N, 8>(tx, steps, levels, room),
            9..=16 => self.across::<N, 16>(tx, steps, levels, room),
            _ => self.across::<N, 32>(tx, steps, levels, room),
        };
        Made {
            end,
            rows: if end > 0 {
                live.next_power_of_two().clamp(4, N)
            } else {
                0
            },
        }
    }

    /// How many of `rows`, the block after the DCT down its columns, can still hold a
    /// level, from the first: one more than the last whose values, added up without their
    /// signs, reach what a level takes. A coefficient is at most that sum, since the DCT
    /// along the row adds its values times cosines.
    fn live<const N: usize>(&self, rows: &[[f32; N]], tx: usize, steps: &Steps) -> usize {
        let scale = self.scale.get(tx).map_or(&[][..], Vec::as_slice);
        let most = scale.iter().fold(0f32, |most, &s| most.max(s));
        let by = steps.by.get(tx).copied().unwrap_or(0.0);
        // A hundredth more than the arithmetic gives, for its rounding.
        let none = steps.none_below(tx) / (most * by * 1.01);
        // Four sums a row, so that an addition doesn't wait for the one before.
        let reaches = |(row, &down): (&[f32; N], &f32)| {
            let mut sums = [0f32; 4];
            for four in row.as_chunks::<4>().0 {
                for (sum, v) in sums.iter_mut().zip(four) {
                    *sum += v.abs();
                }
            }
            let [a, b, c, d] = sums;
            ((a + b) + (c + d)) * down >= none
        };
        let last = rows.iter().zip(scale).rposition(reaches);
        last.map_or(1, |last| last + 1)
    }

    /// The second half of [`Quick::made`] for a block `N` wide whose first `W` rows after
    /// the DCT down its columns, in the room's first vector, may hold levels: the end of
    /// the block, and its levels in those rows of `levels`.
    fn across<const N: usize, const W: usize>(
        &self,
        tx: usize,
        steps: &Steps,
        levels: &mut [i32],
        room: &mut Room,
    ) -> usize {
        let [x, spare] = &mut room.narrow;
        if room.turned.len() < N * W {
            room.turned.resize(N * W, 0);
        }
        let turned = room.turned.get_mut(..N * W);
        let (Some(x), Some(spare), Some(turned)) =
            (x.get_mut(..N * N), spare.get_mut(..N * W), turned)
        else {
            return 0;
        };
        let (spare, _) = spare.as_chunks_mut::<W>();
        let (turned, _) = turned.as_chunks_mut::<W>();
        turn(x.as_chunks::<N>().0, spare);
        let Some(x) = x.get_mut(..N * W) else {
            return 0;
        };
        let (x, _) = x.as_chunks_mut::<W>();
        self.columns(spare, x);
        // The coefficients are in `spare`, turned about; `x` takes their sizes in steps.
        let end = self.sized(spare, tx, steps, (x, turned));
        let first = spare.as_flattened().first().copied().unwrap_or(0.0);
        let end = self.ended(tx, steps, first, (x, turned), end);
        if end > 0 {
            turn(turned, levels.as_chunks_mut::<N>().0);
        }
        end
    }

    /// The level of each of `coefficients`, rows of the first `W` of each `N`, into
    /// `levels` with its size in steps into `sizes`, all turned about, the first
    /// coefficient's but a guess; and one more than the last place in the scan of a level
    /// that isn't 0, the first left out.
    fn sized<const W: usize>(
        &self,
        coefficients: &[[f32; W]],
        tx: usize,
        steps: &Steps,
        (sizes, levels): (&mut [[f32; W]], &mut [[i32; W]]),
    ) -> i32 {
        let n = coefficients.len();
        let (Some(scale), Some(places)) = (self.scale.get(tx), self.places.get(tx)) else {
            return 0;
        };
        let (Some(down), [round, _]) = (scale.first_chunk::<W>(), steps.round) else {
            return 0;
        };
        let by = steps.by.get(tx).copied().unwrap_or(0.0);
        let kept = steps.kept.get(tx).copied().unwrap_or(0.0);
        let [most, _] = steps.most.get(tx).copied().unwrap_or([0; 2]);
        let mut ends = [0i32; W];
        let rows = coefficients.iter().zip(scale).zip(places.chunks(n.max(1)));
        let into = sizes.iter_mut().zip(levels.iter_mut());
        for (((c, &across), places), (sizes, levels)) in rows.zip(into) {
            let Some(places) = places.first_chunk::<W>() else {
                return 0;
            };
            let across = across * by;
            let lanes = c.iter().zip(down).zip(places).zip(sizes.iter_mut());
            for ((((&c, &down), &place), size), (level, end)) in
                lanes.zip(levels.iter_mut().zip(&mut ends))
            {
                *size = c.abs() * (down * across);
                // Never below zero, so the conversion's rounding toward zero is its floor.
                let magnitude = ((*size + round) as i32).min(most);
                let magnitude = if *size < kept { 0 } else { magnitude };
                let sign = (c.to_bits() as i32) >> 31;
                *level = (magnitude ^ sign) - sign;
                *end = (*end).max(if magnitude != 0 { place } else { 0 });
            }
        }
        ends.iter().fold(0, |most, &end| most.max(end))
    }

    /// Sets the level of the first coefficient, `first`, by its own step, and takes away
    /// the last levels of ±1 that aren't worth what a last level costs; the end of the
    /// block, `end` being [`Quick::sized`]'s.
    fn ended<const W: usize>(
        &self,
        tx: usize,
        steps: &Steps,
        first: f32,
        (sizes, levels): (&[[f32; W]], &mut [[i32; W]]),
        end: i32,
    ) -> usize {
        let n = sizes.len().max(1);
        let [_, round] = steps.round;
        let [_, most] = steps.most.get(tx).copied().unwrap_or([0; 2]);
        let scale = self.scale.get(tx).and_then(|s| s.first()).copied();
        let by = steps.first_by.get(tx).copied().unwrap_or(0.0) * scale.unwrap_or(0.0).powi(2);
        let magnitude = ((first.abs() * by + round) as i32).min(most);
        if let Some(level) = levels.as_flattened_mut().first_mut() {
            *level = if first < 0.0 { -magnitude } else { magnitude };
        }
        let last = steps.last.get(tx).copied().unwrap_or(0.0);
        let mut end = end.max(0) as usize;
        let order = crate::tables::scan(tx);
        while end > 1 {
            let p = order.get(end - 1).map_or(0, |&p| usize::from(p));
            let size = sizes.get(p % n).and_then(|row| row.get(p / n));
            // A place in a row that holds no level has none.
            if let (Some(level), Some(&size)) = (
                levels.get_mut(p % n).and_then(|row| row.get_mut(p / n)),
                size,
            ) && *level != 0
            {
                if level.abs() != 1 || size >= last {
                    break;
                }
                *level = 0;
            }
            end -= 1;
        }
        if end > 1 {
            end
        } else {
            usize::from(magnitude != 0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Made, Steps};
    use crate::forward::{Forward, Room};
    use crate::quant::{Quantizer, end_of_block};

    #[test]
    fn levels_from_samples_are_those_of_the_coefficients_but_at_the_edges() {
        let forward = Forward::quick();
        let quick = forward.quicker().unwrap();
        let mut state = 99u32;
        let mut next = |below: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % below
        };
        for (depth, qindex, lambda) in [
            (8, 30, 4.0),
            (8, 120, 40.0),
            (8, 220, 300.0),
            (10, 140, 90.0),
        ] {
            let quantizer = Quantizer::new(depth, qindex);
            let steps = Steps::new(|tx| quantizer.rules(tx, lambda));
            let mut room = Room::default();
            for tx in 0..4 {
                let n = 4usize << tx;
                for spread in [3, 20, 150, 1 << depth] {
                    let pred: Vec<u16> = (0..n * n).map(|_| next(1 << depth) as u16).collect();
                    let source: Vec<u16> = pred
                        .iter()
                        .enumerate()
                        .map(|(i, &p)| {
                            let wave = (i % n * 3 + i / n) as u32 % spread;
                            (u32::from(p) + wave + next(spread)).saturating_sub(spread) as u16
                        })
                        .map(|s| s.min((1 << depth) - 1))
                        .collect();
                    let mut got = vec![0; n * n];
                    let made = quick.levels((&source, &pred), tx, &steps, &mut got, &mut room);
                    let end = made.end;
                    assert_eq!(end, end_of_block(&got, tx), "{tx} {spread}");
                    // No level lies past the rows said to be written.
                    assert!(got[made.rows * n..].iter().all(|&l| l == 0));
                    assert!(made.rows <= n && (end == 0) == (made.rows == 0));
                    // The same block through the whole matrix and the rule in `f64`.
                    let residual: Vec<i32> = source
                        .iter()
                        .zip(&pred)
                        .map(|(&s, &p)| i32::from(s) - i32::from(p))
                        .collect();
                    let mut coefficients = vec![0.0; n * n];
                    forward.transform(&residual, tx, 0, &mut coefficients);
                    let mut slow = vec![0; n * n];
                    let slow_end = quantizer.quantize_trimmed(&coefficients, tx, lambda, &mut slow);
                    // The two transforms differ by a few parts in ten thousand, so a level
                    // may fall the other side of an edge: by one, in a few places at most.
                    let apart = got.iter().zip(&slow).filter(|(a, b)| a != b).count();
                    assert!(got.iter().zip(&slow).all(|(a, b)| (a - b).abs() <= 1));
                    assert!(apart <= 1 + n * n / 64, "{tx} {spread}: {apart} apart");
                    assert!(apart > 0 || end == slow_end);
                }
            }
        }
    }

    #[test]
    fn a_block_of_another_size_gives_nothing() {
        let forward = Forward::quick();
        let quick = forward.quicker().unwrap();
        let quantizer = Quantizer::new(8, 100);
        let steps = Steps::new(|tx| quantizer.rules(tx, 20.0));
        let (source, pred) = (vec![200u16; 60], vec![0u16; 64]);
        let mut levels = vec![7; 64];
        let mut room = Room::default();
        let none = Made::default();
        let made = quick.levels((&source, &pred), 1, &steps, &mut levels, &mut room);
        assert_eq!(made, none);
        let made = quick.levels((&pred, &pred), 1, &steps, &mut levels[..60], &mut room);
        assert_eq!(made, none);
        assert_eq!(levels, [7; 64]);
    }
}
