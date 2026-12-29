//! The decoder's quick loops beside the specification's wording of them, for the `vp9_twins`
//! fuzz target to compare. Not part of the crate's interface.
//!
//! Each function gives what the quick code makes of its input, and what the wording makes
//! of it.

use crate::inter::taps::{self, Block};
use crate::loopfilter::bytes::{Side, Strength as Eight};
use crate::loopfilter::lanes::{self, LINES};
use crate::loopfilter::lines::{self, Strength};
use crate::loopfilter::{Pair, filter_bytes};
use crate::picture::Sample;
use crate::simd::{self, Job, Lanes, Work, stream};
use crate::tables::filters::SUBPEL_FILTERS;
use crate::transform::{Inverse, InverseAdd, book};
use crate::util::{at, put};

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

/// Filters two edges in line, on lanes of whichever kind runs it.
struct Edges<'a> {
    data: &'a mut [u8],
    pair: Pair<'a>,
}

impl Job for Edges<'_> {
    #[inline(always)]
    fn run<V: Lanes>(self, has: V::Has) {
        filter_bytes::<V>(has, self.data, SQUARE, self.pair);
    }
}

/// The width and height of the samples of [`edges`].
pub const SQUARE: usize = 24;

/// The loop filter (8.8.5) across two edges in line of eight places each, over the middle
/// 16 by 16 of `samples`, which are [`SQUARE`] a row: along a row of samples or down a column
/// of them, each edge with filters of its own that reach as far as its number of `reaches` says
/// (0 for no filter, then 4, 8 and 16 samples) and its own limits. With the vector
/// instructions the processor has, in plain Rust, then as the specification words it, a
/// place at a time.
pub fn edges(
    samples: &[u8; SQUARE * SQUARE],
    along: bool,
    reaches: [u8; 2],
    limits: [[u8; 3]; 2],
) -> [Vec<u8>; 3] {
    let k = limits.map(|[limit, blimit, thresh]| Eight {
        limit: [limit; 8],
        blimit: [blimit; 8],
        thresh: [thresh; 8],
    });
    let [first, second] = &k;
    let side = |k, reach| Side { k, reach };
    // The middle's first `q0`, and the steps across the edge and along it.
    let (place, across, next) = if along {
        (12 * SQUARE + 4, SQUARE, 1)
    } else {
        (4 * SQUARE + 12, 1, SQUARE)
    };
    let pair = Pair {
        place,
        along,
        sides: [side(first, reaches[0]), side(second, reaches[1])],
    };
    let (mut vector, mut plain) = (samples.to_vec(), samples.to_vec());
    let mut worded = samples.to_vec();
    simd::run(Edges {
        data: &mut vector,
        pair,
    });
    simd::twin(Edges {
        data: &mut plain,
        pair,
    });
    for (edge, (reach, [limit, blimit, thresh])) in reaches.into_iter().zip(limits).enumerate() {
        let k = Strength {
            limit: i32::from(limit),
            blimit: i32::from(blimit),
            thresh: i32::from(thresh),
            bit_depth: 8,
        };
        let places = if reach > 0 { 8 } else { 0 };
        for line in edge * 8..edge * 8 + places {
            let from = place + line * next - 8 * across;
            let mut one = [0; 16];
            for (i, slot) in one.iter_mut().enumerate() {
                *slot = i32::from(at(&worded, from + i * across));
            }
            lines::filter(&mut one, reach - 1, k);
            for (i, value) in one.into_iter().enumerate() {
                put(&mut worded, from + i * across, value as u8);
            }
        }
    }
    [vector, plain, worded]
}

/// The 2D inverse transform (8.7.2) of `block`, `1 << n` numbers a row, `n` from 2 to 5,
/// whose first `rows` rows alone hold numbers that aren't 0: with the vector instructions
/// the processor has, in arrays of four numbers, in 64 bits, and as the specification words
/// it. The first two always agree, and the last two; all four for the coefficients of a
/// conformant stream of 8 bits a sample.
pub fn transform(
    block: &[i32],
    n: usize,
    tx_type: u8,
    lossless: bool,
    rows: usize,
) -> [Vec<i32>; 4] {
    fn job(
        block: &mut [i32],
        (n, tx_type, lossless, rows): (usize, u8, bool, usize),
    ) -> Inverse<'_> {
        Inverse {
            block,
            n,
            tx_type,
            lossless,
            rows,
        }
    }
    let shape = (n, tx_type, lossless, rows);
    let mut vector = block.to_vec();
    simd::work(job(&mut vector, shape));
    let mut plain = block.to_vec();
    simd::work_twin(job(&mut plain, shape));
    let mut wide = block.to_vec();
    job(&mut wide, shape).run::<i64>(());
    let mut worded = block.to_vec();
    book::inverse(&mut worded, n, tx_type, lossless);
    [vector, plain, wide, worded]
}

/// An interpolation filter (8.5.2.4) one way over a block of `size` samples of 8 bits:
/// each from eight of `src`, `step` apart from its own place, rows `stride` apart, with
/// the taps of `filter` (0 to 3) at the sixteenth `phase`. With the vector instructions the
/// processor has, in arrays, and as the specification words it; each as rows of the width.
pub fn eight_tap(
    (src, stride): (&[u8], usize),
    step: usize,
    [filter, phase]: [usize; 2],
    size: [usize; 2],
) -> [Vec<u8>; 3] {
    let taps = SUBPEL_FILTERS
        .get(filter % 4)
        .and_then(|f| f.get(phase % 16))
        .unwrap_or(&[0; 8]);
    fn block<'a>(
        (src, stride, step): (&'a [u8], usize, usize),
        taps: &'a [i16; 8],
        out: &'a mut [u8],
        size: [usize; 2],
    ) -> Block<'a, u8> {
        Block {
            src,
            src_stride: stride,
            step,
            taps,
            out,
            // Wider than the block, so that a sample written beside it shows.
            out_stride: size[0] + 8,
            size,
        }
    }
    let from = (src, stride, step);
    let len = (size[0] + 8) * size[1];
    let (mut vector, mut plain, mut worded) = (vec![0; len], vec![0; len], vec![0; len]);
    simd::eight_tap(block(from, taps, &mut vector, size));
    taps::plain(block(from, taps, &mut plain, size));
    taps::worded(block(from, taps, &mut worded, size), 255);
    [vector, plain, worded]
}

/// [`eight_tap`] for samples of 10 or 12 bits, the largest being `max`.
pub fn eight_tap_wide(
    (src, stride): (&[u16], usize),
    step: usize,
    [filter, phase]: [usize; 2],
    size: [usize; 2],
    max: u16,
) -> [Vec<u16>; 3] {
    let taps = SUBPEL_FILTERS
        .get(filter % 4)
        .and_then(|f| f.get(phase % 16))
        .unwrap_or(&[0; 8]);
    let made = |run: fn(Block<'_, u16>, i32)| {
        let mut out = vec![0; (size[0] + 8) * size[1]];
        let block = Block {
            src,
            src_stride: stride,
            step,
            taps,
            out: &mut out,
            out_stride: size[0] + 8,
            size,
        };
        run(block, i32::from(max));
        out
    };
    [
        made(simd::eight_tap_wide),
        made(taps::by_rows),
        made(taps::worded),
    ]
}

/// The 2D inverse transform of `block` (as [`transform`] takes it) added to the samples of
/// 8 bits `dst`, rows `1 << n` apart: in registers, in arrays, and as the specification
/// words it, held to bytes. The first two always agree; all three for the coefficients of a
/// conformant stream.
pub fn transform_add(
    block: &[i32],
    (n, tx_type, lossless, rows): (usize, u8, bool, usize),
    dst: &[u8],
) -> [Vec<u8>; 3] {
    fn adding<'a, 'd>(
        block: &'a mut [i32],
        (n, tx_type, lossless, rows): (usize, u8, bool, usize),
        dst: &'d mut [u8],
    ) -> InverseAdd<'a, 'd, u8> {
        InverseAdd {
            job: Inverse {
                block,
                n,
                tx_type,
                lossless,
                rows,
            },
            dst,
            stride: 1 << n,
            max: 255,
        }
    }
    let shape = (n, tx_type, lossless, rows);
    let mut scratch = block.to_vec();
    let (mut vector, mut plain, mut worded) = (dst.to_vec(), dst.to_vec(), dst.to_vec());
    simd::both(adding(&mut scratch, shape, &mut vector));
    simd::both_twin(adding(&mut scratch, shape, &mut plain));
    book::inverse(&mut scratch, n, tx_type, lossless);
    for (out, &residual) in worded.iter_mut().zip(&scratch) {
        *out = (i32::from(*out) + residual).clamp(0, 255) as u8;
    }
    [vector, plain, worded]
}

/// Rows of samples written out one after another, then those of two planes by turns: `rows`
/// rows of `width` samples, which lie `stride` apart in `u` and in `v`, after `start` bytes
/// that stay as they are. With `up`, each sample is a 16-bit number of 12 bits, written as two
/// bytes of it times `1 << up`. With the vector instructions the processor has, then in plain
/// Rust.
pub fn written(
    u: &[u8],
    v: &[u8],
    [stride, width, rows, start]: [usize; 4],
    up: Option<u32>,
) -> [Vec<u8>; 2] {
    fn run<T: Sample>(u: &[T], v: &[T], rows: stream::Rows, start: usize) -> [Vec<u8>; 2] {
        let plain = rows.width * rows.rows * size_of::<T>();
        let mut out = [vec![0; start + 3 * plain], vec![0; start + 3 * plain]];
        let [vector, twin] = &mut out;
        let rest = vector.get_mut(start..).unwrap_or_default();
        let (first, second) = rest.split_at_mut(plain.min(rest.len()));
        stream::plain(u, rows, first);
        stream::paired(u, v, rows, second);
        let rest = twin.get_mut(start..).unwrap_or_default();
        let (first, second) = rest.split_at_mut(plain.min(rest.len()));
        stream::plain_twin(u, rows, first);
        stream::paired_twin(u, v, rows, second);
        out
    }
    let rows = stream::Rows {
        stride,
        width,
        rows,
        up: up.unwrap_or(0),
    };
    if up.is_none() {
        return run(u, v, rows, start);
    }
    let words = |plane: &[u8]| -> Vec<u16> {
        let words = plane.iter().map(|&s| (u16::from(s) * 257) & 0xfff);
        words.collect()
    };
    run(&words(u), &words(v), rows, start)
}
