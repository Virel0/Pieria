//! The vector code beside its twins in plain Rust, for the `av1dec_simd` fuzz target to compare
//! (`docs/decisions/simd.md`). Not part of the crate's interface.
//!
//! Each function gives what the vector code makes of its input, if the processor can run it,
//! and what the twin makes of it.

use std::array::from_fn;

use pieria_av1_tables::SUBPEL_FILTERS;
use pieria_core::Limits;

use crate::consts::{tx, tx_height, tx_width};
use crate::plane::{Plane, Sample};
use crate::simd::cdef::{self, Block, Taps};
use crate::simd::deblock;
use crate::simd::interp::{self, Last, Shape, Source};
use crate::simd::rows::{self, Wiener};
use crate::simd::stream;
use crate::simd::symbols::{self, Cdf4, Four, Job, Part, Twin};
use crate::transform::{Coefs, Transform, exists, with_twin};

/// What stands for a sample outside the frame in [`Cdef::lines`].
pub const ABSENT: u16 = cdef::ABSENT;

/// A block for the CDEF filter.
#[derive(Debug, Clone)]
pub struct Cdef<'a> {
    /// The samples, of 10 bits at most, or [`ABSENT`].
    pub lines: &'a [u16],
    /// How far apart rows start.
    pub stride: usize,
    /// Where the block's first sample is.
    pub from: usize,
    /// How far the neighbours lie on one side: the primary taps' two, then the secondary ones'.
    pub places: [isize; 6],
    /// The primary taps' weights, 4 at most.
    pub weights: [i16; 2],
    /// The primary strength and the secondary one, 60 at most.
    pub strengths: [u16; 2],
    /// Their shifts.
    pub shifts: [u32; 2],
}

/// Filters the block with one strength or both, 8 samples a row and 8 rows, or 4 and 4.
pub fn cdef(block: &Cdef<'_>, wide: bool, primary: bool, secondary: bool) -> [Vec<u16>; 2] {
    fn run<const W: usize, const PRI: bool, const SEC: bool>(c: &Cdef<'_>) -> [Vec<u16>; 2] {
        let block = Block {
            lines: c.lines,
            stride: c.stride,
            from: c.from,
            height: W,
        };
        let [near, far, before, before_far, after, after_far] = c.places;
        let pri = Taps {
            places: [[near], [far]],
            weights: c.weights,
            strength: c.strengths[0],
            shift: c.shifts[0],
        };
        let sec = Taps {
            places: [[before, after], [before_far, after_far]],
            weights: [2, 1],
            strength: c.strengths[1],
            shift: c.shifts[1],
        };
        let mut out = [[[0; 8]; 8]; 2];
        let [vector, twin] = &mut out;
        cdef::filter::<W, PRI, SEC>(&block, &pri, &sec, vector);
        cdef::filter_twin::<W, PRI, SEC>(&block, &pri, &sec, twin);
        out.map(|rows| {
            let rows = rows.iter().take(W);
            rows.flat_map(|row| row.iter().take(W).copied()).collect()
        })
    }
    match (wide, primary, secondary) {
        (true, true, true) => run::<8, true, true>(block),
        (true, true, false) => run::<8, true, false>(block),
        (true, false, _) => run::<8, false, true>(block),
        (false, true, true) => run::<4, true, true>(block),
        (false, true, false) => run::<4, true, false>(block),
        (false, false, _) => run::<4, false, true>(block),
    }
}

/// A block of bytes for the CDEF filter.
#[derive(Debug, Clone)]
pub struct CdefBytes {
    /// The samples: the block's first is the third of the third row.
    pub window: [[u8; 16]; 12],
    /// Which of them are in the frame when some aren't, a bit for each sample of a row, the
    /// first the lowest. The block's own all are.
    pub there: [u16; 12],
    /// How far the neighbours lie on one side, down and across, 2 at most either way: the
    /// primary taps' two, then the secondary ones'.
    pub places: [[isize; 2]; 6],
    /// The primary taps' weights, 4 at most.
    pub weights: [i16; 2],
    /// The primary strength, 15 at most, and the secondary one, 4 at most.
    pub strengths: [u16; 2],
    /// Their shifts.
    pub shifts: [u32; 2],
}

/// Filters the block with one strength or both, 8 samples a row and 8 rows, or 4 and 4 or 8:
/// with every sample around it in the frame, then with those that are.
pub fn cdef_bytes(
    block: &CdefBytes,
    [w, h]: [usize; 2],
    primary: bool,
    secondary: bool,
) -> [Vec<u8>; 2] {
    fn run<const W: usize, const PRI: bool, const SEC: bool>(
        c: &CdefBytes,
        height: usize,
    ) -> [Vec<u8>; 2] {
        let places = c
            .places
            .map(|[down, across]| down * cdef::SIDE as isize + across);
        // The block as a window's first, with nothing after it.
        let mut window = [[0; cdef::SIDE]; 12];
        for (to, from) in window.iter_mut().zip(&c.window) {
            to.iter_mut().zip(from).for_each(|(to, &s)| *to = s);
        }
        let [near, far, before, before_far, after, after_far] = places;
        let pri = Taps {
            places: [[near], [far]],
            weights: c.weights,
            strength: c.strengths[0],
            shift: c.shifts[0],
        };
        let sec = Taps {
            places: [[before, after], [before_far, after_far]],
            weights: [2, 1],
            strength: c.strengths[1],
            shift: c.shifts[1],
        };
        let mut there = [[0; cdef::SIDE]; 12];
        for (i, (to, bits)) in there.iter_mut().zip(c.there).enumerate() {
            for (j, to) in to.iter_mut().enumerate().take(16) {
                let own = (2..10).contains(&i) && (2..10).contains(&j);
                *to = if own || bits >> j & 1 != 0 { 255 } else { 0 };
            }
        }
        let mut out = [[[0; 8]; 8]; 2];
        let [vector, twin] = &mut out;
        cdef::filter_bytes::<W, PRI, SEC>(&window, height, &pri, &sec, vector);
        cdef::filter_bytes_twin::<W, PRI, SEC>(&window, height, &pri, &sec, twin);
        let mut among = [[[0; 8]; 8]; 2];
        let [vector, twin] = among.each_mut().map(|rows| cdef::Out {
            rows: rows.as_flattened_mut(),
            pitch: 8,
        });
        let (mut vector, mut twin) = (vector, twin);
        let (x, w, t) = (cdef::REACH, &window, &there);
        cdef::filter_bytes_among::<W, PRI, SEC>(w, t, x, height, &pri, &sec, &mut vector);
        cdef::filter_bytes_among_twin::<W, PRI, SEC>(w, t, x, height, &pri, &sec, &mut twin);
        let [vector, twin] = out;
        let [vector_among, twin_among] = among;
        [[vector, vector_among], [twin, twin_among]].map(|both| {
            let rows = both.iter().flat_map(|rows| rows.iter().take(height));
            rows.flat_map(|row| row.iter().take(W).copied()).collect()
        })
    }
    match (w, primary, secondary) {
        (8, true, true) => run::<8, true, true>(block, h),
        (8, true, false) => run::<8, true, false>(block, h),
        (8, false, _) => run::<8, false, true>(block, h),
        (_, true, true) => run::<4, true, true>(block, h),
        (_, true, false) => run::<4, true, false>(block, h),
        _ => run::<4, false, true>(block, h),
    }
}

/// Filters those of eight 8x8 blocks of bytes side by side that `marks` has with the secondary
/// taps of direction 0 alone, by a strength of 4 at most and its shift: `rows` are their eight
/// rows of 64 samples with two rows above and below and two samples either side.
pub fn cdef_cross(rows: &[[u8; 68]; 12], marks: u8, strength: u16, shift: u32) -> [Vec<u8>; 2] {
    let mut window = [[0; cdef::SIDE]; 12];
    for (to, from) in window.iter_mut().zip(rows) {
        to.iter_mut().zip(from).for_each(|(to, &s)| *to = s);
    }
    let sec = Taps {
        places: cdef::CROSS,
        weights: [2, 1],
        strength,
        shift,
    };
    let mut out = [vec![0; 64 * 8], vec![0; 64 * 8]];
    let [vector, twin] = &mut out;
    let (rows, pitch) = (&mut vector[..], 64);
    cdef::cross_bytes(&window, marks, &sec, &mut cdef::Out { rows, pitch });
    let rows = &mut twin[..];
    cdef::cross_bytes_twin(&window, marks, &sec, &mut cdef::Out { rows, pitch });
    out
}

/// The costs of the CDEF direction process for a block of samples of 8 bits, less 128.
pub fn costs(rows: &[[i16; 8]; 8]) -> [[i32; 8]; 2] {
    [cdef::costs(rows), cdef::costs_twin(rows)]
}

/// The direction and the variance of the 8x8 block of bytes `x` across `rows`, 72 at most, with
/// two rows above it and below.
pub fn cdef_direction(rows: &[[u8; 80]; 12], x: usize) -> [(usize, i32); 2] {
    [cdef::direction(rows, x), cdef::direction_twin(rows, x)]
}

/// Rows of samples written out one after another, then those of two planes by turns: `rows`
/// rows of `width` samples, which lie `stride` apart in `u` and in `v`, after `start` bytes
/// that stay as they are. With `up`, each sample is a 16-bit number of 12 bits, written as two
/// bytes of it times `1 << up`.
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

/// What the loop filter leaves of the lines across an edge at eight places, the first eight
/// lines turned into columns, and which filters it used.
pub type Deblocked = deblock::Deblocked;

/// The loop filter of `len` samples (4, 6, 8 or 16) at eight places along an edge, for samples
/// of `depth` bits (8 or 10): `lines` are those across it, `p6` to `q6`, and `limits` the
/// `limit`, `blimit` and `thresh` of each place, 1023 at most.
pub fn deblock(
    lines: &[[u16; 8]; 14],
    limits: [[u16; 8]; 3],
    len: usize,
    depth: u32,
) -> [Deblocked; 2] {
    deblock::with_twin(lines, limits, len, depth)
}

/// What an interpolation filter reads.
#[derive(Debug, Clone, Copy)]
pub enum From<'a> {
    /// Samples of 8 bits.
    Bytes(&'a [u8]),
    /// Samples of 10 bits.
    Words(&'a [u16]),
    /// What a filter across left of samples of 10 bits, between -7,161 and 23,530.
    Rows(&'a [i16]),
}

/// How a block is filtered.
#[derive(Debug, Clone, Copy)]
pub struct Filter {
    /// The block's width and height.
    pub size: [usize; 2],
    /// How far apart the rows read start.
    pub stride: usize,
    /// Whether the filter runs down the columns.
    pub down: bool,
    /// Which of the six filters, and at which position of 16.
    pub filter: usize,
    /// The position, of 16.
    pub position: usize,
    /// Whether the prediction is one of a compound's two.
    pub compound: bool,
}

/// Runs an interpolation filter.
pub fn interpolate(from: From<'_>, by: Filter) -> [Vec<i16>; 2] {
    let taps = SUBPEL_FILTERS.as_chunks::<8>().0;
    let taps = taps.get(by.filter % 6 * 16 + by.position % 16);
    let taps = taps.copied().unwrap_or_default();
    let [w, h] = by.size;
    let shape = Shape {
        w,
        stride: by.stride,
        step: if by.down { by.stride } else { 1 },
    };
    // The roundings of 7.11.3.4 that follow each of the three.
    let shift = match (from, by.down, by.compound) {
        (From::Rows(_), _, false) => 11,
        (From::Rows(_), ..) => 7,
        (_, true, false) => 7,
        _ => 3,
    };
    let last = Last {
        shift,
        bias: if by.compound { 8192 } else { 0 },
    };
    let mut out = [vec![0; w * h], vec![0; w * h]];
    let [vector, twin] = &mut out;
    macro_rules! both {
        ($data:expr, $type:ty, $twin:ident $(, $arg:ty)?) => {
            match by.filter % 6 {
                0 | 1 => {
                    <$type>::filter::<1, 6>($data, shape, &taps, last, vector);
                    interp::$twin::<$($arg,)? 1, 6>($data, shape, &taps, last, twin);
                }
                2 => {
                    <$type>::filter::<0, 8>($data, shape, &taps, last, vector);
                    interp::$twin::<$($arg,)? 0, 8>($data, shape, &taps, last, twin);
                }
                3 => {
                    <$type>::filter::<3, 2>($data, shape, &taps, last, vector);
                    interp::$twin::<$($arg,)? 3, 2>($data, shape, &taps, last, twin);
                }
                _ => {
                    <$type>::filter::<2, 4>($data, shape, &taps, last, vector);
                    interp::$twin::<$($arg,)? 2, 4>($data, shape, &taps, last, twin);
                }
            }
        };
    }
    match from {
        From::Bytes(data) => both!(data, u8, bytes_twin),
        From::Words(data) => both!(data, u16, words_twin, u16),
        From::Rows(data) => both!(data, i16, words_twin, i16),
    }
    out
}

/// Both passes of the Wiener filter over `width` places of samples of `depth` bits (8 or 10),
/// with the outer three of `coded` taps. `mids` are what the pass down reads, seven lines of
/// `width`, held to what the pass across can leave.
pub fn wiener(
    samples: &[u16],
    mids: &[i16],
    width: usize,
    depth: u32,
    coded: [i16; 3],
) -> [Vec<i16>; 2] {
    let [a, b, c] = coded;
    let taps = [a, b, c, 128 - 2 * (a + b + c)];
    let offset = 1 << (depth + 3);
    let across = Wiener {
        taps,
        shift: 3,
        low: -offset,
        high: ((1 << (depth + 5)) - 1 - i32::from(offset)) as i16,
        bias: 0,
    };
    let down = Wiener {
        taps,
        shift: 11,
        low: 0,
        high: (1 << depth) - 1,
        bias: if depth > 8 { 1 << 14 } else { 0 },
    };
    let mids: Vec<i16> = mids
        .iter()
        .map(|&v| v.clamp(across.low, across.high))
        .collect();
    let mut out = [vec![0; 2 * width], vec![0; 2 * width]];
    let [vector, twin] = &mut out;
    let (first, second) = vector.split_at_mut(width);
    let (first_twin, second_twin) = twin.split_at_mut(width);
    let lines = from_fn(|t| samples.get(t..t + width).unwrap_or_default());
    rows::seven_taps(lines, across, first);
    rows::seven_taps_twin(lines, across, first_twin);
    let lines = from_fn(|t| mids.get(t * width..(t + 1) * width).unwrap_or_default());
    rows::seven_taps(lines, down, second);
    rows::seven_taps_twin(lines, down, second_twin);
    out
}

/// Reads symbols of four with one CDF.
struct Read<'a> {
    cdf: Cdf4,
    from: &'a [(u64, u32)],
    adapting: bool,
}

impl Job for Read<'_> {
    type Out = (Vec<[u32; 3]>, Cdf4);

    #[inline(always)]
    fn run<F: Four>(mut self, four: F) -> Self::Out {
        let mut parts = Vec::with_capacity(self.from.len());
        for &(window, range) in self.from {
            let Part { symbol, cur, prev } = four.read(&mut self.cdf, window, range, self.adapting);
            parts.push([symbol, cur, prev]);
        }
        (parts, self.cdf)
    }
}

/// Reads a symbol of four with `cdf` for each window and range of `from`: gives each symbol
/// with its part of the range, and the CDF after them. The CDF's first three entries are
/// neither 0 nor 32768, the fourth is 32768, and the count 32 at most; a range is between 32768
/// and 65535, and the top 16 bits of its window are below it.
pub fn symbols(
    cdf: [u16; 5],
    from: &[(u64, u32)],
    adapting: bool,
) -> [(Vec<[u32; 3]>, [u16; 5]); 2] {
    let read = || Read {
        cdf,
        from,
        adapting,
    };
    [symbols::run(read()), read().run(Twin)]
}

/// Transforms the coefficients `coefs`, each a row, a column and a value, of a block of size
/// `tx_size` by `tx_type`, and adds the residual to samples of `bit_depth` bits (8 or 10), which
/// `samples` fills: gives the rows of 64 by 64 samples after it. On lanes of 16 bits if `narrow`.
/// None where there is no such transform, or the lanes are too narrow for the coefficients.
pub fn transform(
    [tx_size, tx_type]: [usize; 2],
    coefs: &[(usize, usize, i32)],
    bit_depth: u32,
    samples: &mut dyn FnMut() -> u16,
    narrow: bool,
) -> Option<[Vec<u16>; 2]> {
    let tr = Transform {
        tx_size,
        tx_type,
        lossless: false,
        bit_depth,
    };
    if tx_size >= tx::SIZES_ALL || !exists(tx_size, tx_type) {
        return None;
    }
    let (limit, max) = (1 << (bit_depth + 7), (1 << bit_depth) - 1);
    let mut block = Coefs::new();
    for &(row, col, value) in coefs {
        let (h, w) = (tx_height(tx_size).min(32), tx_width(tx_size).min(32));
        block.set(row % h, col % w, value.clamp(-limit, limit - 1));
    }
    fn run<T: Sample>(
        (tr, block): (&Transform, &Coefs),
        mut sample: impl FnMut() -> T,
        narrow: bool,
    ) -> Option<[Vec<u16>; 2]> {
        let mut to = Plane::of(64, 64, T::default(), &Limits::default()).ok()?;
        (0..64).for_each(|y| to.row_mut(0, y, 64).fill_with(&mut sample));
        let both = with_twin(tr, block, &to, narrow)?;
        Some(both.map(|to| {
            let rows = (0..64).flat_map(|y| to.row(0, y, 64).iter());
            rows.map(|&s| s.into()).collect()
        }))
    }
    if bit_depth == 8 {
        run((&tr, &block), || (samples() & max) as u8, narrow)
    } else {
        run((&tr, &block), || samples() & max, narrow)
    }
}
