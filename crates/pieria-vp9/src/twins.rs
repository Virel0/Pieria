//! The decoder's quick loops beside the specification's wording of them, for the `vp9_twins`
//! fuzz target to compare. Not part of the crate's interface.
//!
//! Each function gives what the quick code makes of its input, and what the wording makes
//! of it.

use crate::loopfilter::lanes::{self, LINES};
use crate::loopfilter::lines::{self, Strength};
use crate::simd::{self, Job, Lanes};
use crate::transform::{book, fast};

/// Filters lanes of whichever kind runs it.
struct Filter<'a> {
    v: &'a mut [[i16; LINES]; 16],
    size: u8,
    k: Strength,
}

impl Job for Filter<'_> {
    fn run<V: Lanes>(self, has: V::Has) {
        let mut lanes = self
            .v
            .map(|lane| V::from_words(has, &lane.map(|s| s as u16)));
        lanes::filter(has, &mut lanes, self.size, self.k);
        *self.v = lanes.map(|lane| lane.words().map(|s| s as i16));
    }
}

/// The loop filter (8.8.5) across an edge on eight lines: `samples[ k ]` holds the sample
/// `k - 8` places from the edge on each line, of `bit_depth` bits (8, 10 or 12); `size` is
/// 0, 1 or 2 for filters of 4, 8 and 16 samples. With the vector instructions the
/// processor has, in plain Rust eight lines at once, then a line at a time.
pub fn loop_filter(
    samples: [[i16; LINES]; 16],
    size: u8,
    [limit, blimit, thresh]: [i32; 3],
    bit_depth: u32,
) -> [[[i16; LINES]; 16]; 3] {
    let k = Strength {
        limit,
        blimit,
        thresh,
        bit_depth,
    };
    let (mut vector, mut plain, mut worded) = (samples, samples, samples);
    simd::run(Filter {
        v: &mut vector,
        size,
        k,
    });
    simd::twin(Filter {
        v: &mut plain,
        size,
        k,
    });
    for line in 0..LINES {
        let mut one = samples.map(|lane| i32::from(lane.get(line).copied().unwrap_or(0)));
        lines::filter(&mut one, size, k);
        for (lane, value) in worded.iter_mut().zip(one) {
            if let Some(slot) = lane.get_mut(line) {
                *slot = value as i16;
            }
        }
    }
    [vector, plain, worded]
}

/// The 2D inverse transform (8.7.2) of `block`, `1 << n` numbers a row, `n` from 2 to 5,
/// whose first `rows` rows alone hold numbers that aren't 0: in 32 bits, in 64, and as the
/// specification words it. The three agree for the coefficients of a conformant stream of
/// 8 bits a sample; the last two for any.
pub fn transform(
    block: &[i32],
    n: usize,
    tx_type: u8,
    lossless: bool,
    rows: usize,
) -> [Vec<i32>; 3] {
    let mut narrow = block.to_vec();
    fast::inverse::<i32>(&mut narrow, n, tx_type, lossless, rows);
    let mut wide = block.to_vec();
    fast::inverse::<i64>(&mut wide, n, tx_type, lossless, rows);
    let mut worded = block.to_vec();
    book::inverse(&mut worded, n, tx_type, lossless);
    [narrow, wide, worded]
}
