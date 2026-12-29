// Ported from Monkey's Audio, Copyright 2000-2027 Matthew T. Ashland, under the 3-clause BSD
// licence in this crate's LICENSE-MONKEYS-AUDIO.
//! What turns a channel's coded numbers back into its samples: the level's filters, a predictor
//! that also looks at the other channel of a pair, and a last step that adds back most of the
//! sample before. Every weight starts afresh with each frame.

use crate::filter::Filter;
use crate::header::Level;
use crate::number::{Narrow, Number, Widths, against, pull};

/// The weights a frame starts with, of the channel's own numbers.
const WEIGHTS: [i32; 4] = [360, 317, -109, 98];

/// Turns one channel's numbers into samples.
pub(crate) trait Predictor {
    /// Whether channel 0 of a pair is predicted from channel 1's sample at the same time, and
    /// channel 1 from channel 0's sample before; if not, neither sees the other.
    const CROSS: bool;

    /// A predictor for files of `level` and `version`.
    fn new(level: Level, version: u16) -> Self;

    /// Starts a frame.
    fn reset(&mut self);

    /// The sample for the next `number`, with the `other` channel's sample.
    fn sample(&mut self, number: i64, other: i32) -> i32;
}

/// The filters of `level`, in the order they run.
fn filters<W: Widths>(level: Level, version: u16) -> Vec<Filter<W>> {
    let filters: &[(usize, u32)] = match level {
        Level::Fast => &[],
        Level::Normal => &[(16, 11)],
        Level::High => &[(64, 11)],
        Level::ExtraHigh => &[(32, 10), (256, 13)],
        Level::Insane => &[(16, 11), (256, 13), (1280, 15)],
    };
    filters
        .iter()
        .map(|&(order, shift)| Filter::new(order, shift, version < 3980))
        .collect()
}

/// 31 32nds of the sample before, which the last step adds and the first takes away.
#[inline(always)]
fn most_of<N: Number>(sample: i32) -> N {
    N::from_i64(sample.into()).times(31).down(5)
}

/// The predictor from version 3.95 on.
#[derive(Debug)]
pub(crate) struct Current<W: Widths> {
    filters: Vec<Filter<W>>,
    /// The channel's last number, before the last step, and the differences from each to the
    /// next, newest first, each with its weight.
    own: [(W::Sum, i32); 4],
    /// The same of the other channel's samples, with most of the sample before taken away.
    other: [(W::Sum, i32); 5],
    last: W::Sum,
    last_sample: i32,
    last_other: i32,
}

/// Puts `newest` in `terms`, whose first is the number before it and turns into the difference.
#[inline(always)]
fn shift_in<N: Number, const T: usize>(terms: &mut [(N, i32); T], newest: N) {
    let mut before = newest;
    let mut first = true;
    for (value, _) in terms.iter_mut() {
        let held = *value;
        *value = before;
        before = if first { newest.minus(held) } else { held };
        first = false;
    }
}

/// Moves each weight against `direction` by the sign of its number.
#[inline(always)]
fn adapt<N: Number>(terms: &mut [(N, i32)], direction: i32) {
    for (value, weight) in terms {
        *weight = weight.wrapping_add(pull(*value) * direction);
    }
}

impl<W: Widths> Predictor for Current<W> {
    const CROSS: bool = true;

    fn new(level: Level, version: u16) -> Self {
        Self {
            filters: filters(level, version),
            own: WEIGHTS.map(|w| (W::Sum::default(), w)),
            other: [(W::Sum::default(), 0); 5],
            last: W::Sum::default(),
            last_sample: 0,
            last_other: 0,
        }
    }

    fn reset(&mut self) {
        for filter in &mut self.filters {
            filter.reset();
        }
        self.own = WEIGHTS.map(|w| (W::Sum::default(), w));
        self.other = [(W::Sum::default(), 0); 5];
        self.last = W::Sum::default();
        (self.last_sample, self.last_other) = (0, 0);
    }

    #[inline(always)]
    fn sample(&mut self, number: i64, other: i32) -> i32 {
        let mut number = W::Sum::from_i64(number);
        for filter in &mut self.filters {
            number = filter.next(number);
        }
        shift_in(&mut self.own, self.last);
        let step = W::Sum::from_i64(other.into()).minus(most_of(self.last_other));
        shift_in(&mut self.other, step);
        self.last_other = other;
        self.last = number.plus(W::predicted(&self.own, &self.other));
        let direction = against(number);
        adapt(&mut self.own, direction);
        adapt(&mut self.other, direction);
        let sample = self.last.plus(most_of(self.last_sample));
        self.last_sample = sample.to_i64() as i32;
        self.last_sample
    }
}

/// The predictor of versions 3.93 and 3.94, which doesn't look at the other channel.
#[derive(Debug)]
pub(crate) struct Early {
    filters: Vec<Filter<Narrow>>,
    weights: [i32; 4],
    /// The last four numbers, before the last step, newest first.
    before: [i32; 4],
    last_sample: i32,
}

impl Predictor for Early {
    const CROSS: bool = false;

    fn new(level: Level, version: u16) -> Self {
        Self {
            filters: filters(level, version),
            weights: WEIGHTS,
            before: [0; 4],
            last_sample: 0,
        }
    }

    fn reset(&mut self) {
        for filter in &mut self.filters {
            filter.reset();
        }
        self.weights = WEIGHTS;
        self.before = [0; 4];
        self.last_sample = 0;
    }

    #[inline(always)]
    fn sample(&mut self, number: i64, _other: i32) -> i32 {
        let mut number = number as i32;
        for filter in &mut self.filters {
            number = filter.next(number);
        }
        let [a, b, c, d] = self.before;
        let terms = [a, a.wrapping_sub(b), b.wrapping_sub(c), c.wrapping_sub(d)];
        let mut sum = 0i32;
        let direction = against(number);
        for (weight, term) in self.weights.iter_mut().zip(terms) {
            sum = sum.wrapping_add(term.wrapping_mul(*weight));
            // Zero counts as above zero here.
            let pull = (term >> 30 & 2) - 1;
            *weight = weight.wrapping_add(pull * direction);
        }
        let number = number.wrapping_add(sum >> 9);
        self.before = [number, a, b, c];
        self.last_sample = number.wrapping_add(most_of(self.last_sample));
        self.last_sample
    }
}
