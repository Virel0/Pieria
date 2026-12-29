//! The CDEF filter with SSE4.1, eight samples at a time, or sixteen bytes, and the sums of the
//! direction process.

use std::arch::x86_64::{
    __m128i, _mm_abs_epi8, _mm_abs_epi16, _mm_add_epi8, _mm_add_epi16, _mm_add_epi32,
    _mm_adds_epi8, _mm_and_si128, _mm_cmpeq_epi32, _mm_cvtepi8_epi16, _mm_cvtsi32_si128,
    _mm_cvtsi64_si128, _mm_cvtsi128_si32, _mm_cvtsi128_si64, _mm_extract_epi32, _mm_extract_epi64,
    _mm_hadd_epi32, _mm_madd_epi16, _mm_maddubs_epi16, _mm_max_epi8, _mm_max_epi16, _mm_max_epi32,
    _mm_min_epi8, _mm_min_epi16, _mm_min_epu8, _mm_min_epu16, _mm_movemask_epi8, _mm_mullo_epi16,
    _mm_packs_epi16, _mm_packs_epi32, _mm_set_epi32, _mm_set_epi64x, _mm_set1_epi8, _mm_set1_epi16,
    _mm_setr_epi16, _mm_setzero_si128, _mm_shuffle_epi32, _mm_sign_epi8, _mm_sign_epi16,
    _mm_slli_si128, _mm_srai_epi16, _mm_srl_epi16, _mm_srli_si128, _mm_storeu_si128, _mm_sub_epi16,
    _mm_subs_epi8, _mm_subs_epu8, _mm_subs_epu16, _mm_unpackhi_epi8, _mm_unpackhi_epi64,
    _mm_unpacklo_epi8, _mm_xor_si128,
};

use super::super::cdef::{Block, Out, REACH, ROWS, Rows, SIDE, Taps, Window, samples};
use super::{load, load_words, store, transposed};

/// Four samples as a number.
#[inline(always)]
fn four(from: &[u16; 4]) -> i64 {
    let [a, b, c, d] = from.map(u64::from);
    (a | b << 16 | c << 32 | d << 48) as i64
}

/// The eight samples filtered together that start `step` from place `at`: a row of 8, or of
/// two rows of 4.
#[inline]
#[target_feature(enable = "sse4.1")]
fn eight<const W: usize>(block: &Block<'_>, at: usize, step: isize) -> __m128i {
    let at = at.wrapping_add_signed(step);
    if W == 8 {
        load(samples(block.lines, at))
    } else {
        let below = samples(block.lines, at.wrapping_add(block.stride));
        _mm_set_epi64x(four(below), four(samples(block.lines, at)))
    }
}

/// `constrain( )` of the differences of `p` from `x`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn constrained(p: __m128i, x: __m128i, strength: __m128i, shift: __m128i) -> __m128i {
    let diff = _mm_sub_epi16(p, x);
    let size = _mm_abs_epi16(diff);
    let left = _mm_subs_epu16(strength, _mm_srl_epi16(size, shift));
    _mm_sign_epi16(_mm_min_epi16(left, size), diff)
}

/// What a row's taps gave so far.
#[derive(Clone, Copy)]
struct Taken {
    x: __m128i,
    sum: __m128i,
    max: __m128i,
    min: __m128i,
}

impl Taken {
    /// Adds the taps `taps` for the samples at `at`, and the samples they take to the limits
    /// if `LIMITS`.
    #[inline]
    #[target_feature(enable = "sse4.1")]
    fn add<const W: usize, const N: usize, const LIMITS: bool>(
        &mut self,
        block: &Block<'_>,
        at: usize,
        taps: &Taps<N>,
    ) {
        let strength = _mm_set1_epi16(taps.strength as i16);
        let shift = _mm_cvtsi32_si128((taps.shift & 15) as i32);
        for (places, &weight) in taps.places.iter().zip(&taps.weights) {
            let mut part = _mm_setzero_si128();
            for &place in places {
                let p = eight::<W>(block, at, place);
                let q = eight::<W>(block, at, -place);
                part = _mm_add_epi16(part, constrained(p, self.x, strength, shift));
                part = _mm_add_epi16(part, constrained(q, self.x, strength, shift));
                if LIMITS {
                    self.max = _mm_max_epi16(self.max, _mm_max_epi16(p, q));
                    self.min = _mm_min_epu16(self.min, _mm_min_epu16(p, q));
                }
            }
            let part = _mm_mullo_epi16(part, _mm_set1_epi16(weight));
            self.sum = _mm_add_epi16(self.sum, part);
        }
    }
}

/// [`super::super::cdef::filter`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn filter<const W: usize, const PRI: bool, const SEC: bool>(
    block: &Block<'_>,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Rows,
) {
    let rows = 8 / W;
    for (i, out) in out.chunks_exact_mut(rows).enumerate() {
        if i * rows >= block.height {
            break;
        }
        let at = block.from + i * rows * block.stride;
        let x = eight::<W>(block, at, 0);
        let mut taken = Taken {
            x,
            sum: _mm_setzero_si128(),
            max: x,
            min: x,
        };
        if PRI && SEC {
            taken.add::<W, 1, true>(block, at, pri);
            taken.add::<W, 2, true>(block, at, sec);
        } else if PRI {
            taken.add::<W, 1, false>(block, at, pri);
        } else if SEC {
            taken.add::<W, 2, false>(block, at, sec);
        }
        let sum = _mm_add_epi16(taken.sum, _mm_srai_epi16::<15>(taken.sum));
        let sum = _mm_srai_epi16::<4>(_mm_add_epi16(sum, _mm_set1_epi16(8)));
        let mut filtered = _mm_add_epi16(x, sum);
        if PRI && SEC {
            filtered = _mm_max_epi16(_mm_min_epi16(filtered, taken.max), taken.min);
        }
        match out {
            [out] => store(out, filtered),
            [first, second] => {
                store(first, filtered);
                store(second, _mm_unpackhi_epi64(filtered, filtered));
            }
            _ => {}
        }
    }
}

/// Four numbers of 32 bits into `to`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_four(to: &mut [i32; 4], v: __m128i) {
    // SAFETY: the array holds the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) }
}

/// The samples of a window that lie one step from each of a block's.
type Moved = [u8; 7 * SIDE + 8];

/// The samples of `window` that lie `step` from those of the block `x` across, in rows
/// [`SIDE`] apart.
#[inline(always)]
fn moved(window: &Window<u8>, x: usize, step: isize) -> &Moved {
    let at = (REACH * SIDE + x).wrapping_add_signed(step);
    let from = window.as_flattened().get(at..);
    from.and_then(|from| from.first_chunk())
        .unwrap_or(const { &[0; 7 * SIDE + 8] })
}

/// Sixteen samples `i` times two rows of 8, or four of 4, into `from`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn sixteen<const W: usize>(from: &Moved, i: usize) -> __m128i {
    if W == 8 {
        let [low, high] = [0, 1].map(|k| {
            let row = from.get((2 * i + k) * SIDE..);
            i64::from_le_bytes(
                row.and_then(|r| r.first_chunk())
                    .copied()
                    .unwrap_or_default(),
            )
        });
        _mm_set_epi64x(high, low)
    } else {
        let [a, b, c, d] = [0, 1, 2, 3].map(|k| {
            let row = from.get((4 * i + k) * SIDE..);
            i32::from_le_bytes(
                row.and_then(|r| r.first_chunk())
                    .copied()
                    .unwrap_or_default(),
            )
        });
        _mm_set_epi32(d, c, b, a)
    }
}

/// `constrain( )` of the differences of the samples `p` from `x`, both held as [`HELD`] says.
/// A difference past 127 is taken as 127, for which strengths that [`fit`] give 0 too.
///
/// [`HELD`]: super::super::cdef::HELD
#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn constrained_bytes(
    p: __m128i,
    x: __m128i,
    (strength, shift, kept): Fading,
) -> __m128i {
    let diff = _mm_subs_epi8(p, x);
    let size = _mm_abs_epi8(diff);
    let left = _mm_subs_epu8(strength, _mm_and_si128(_mm_srl_epi16(size, shift), kept));
    _mm_sign_epi8(_mm_min_epu8(size, left), diff)
}

/// Whether nothing is left of the strength of `taps` for a difference of 127 or more, as for
/// all that a frame's damping and strengths come to.
#[inline(always)]
pub(in super::super) fn fit<const N: usize>(taps: &Taps<N>) -> bool {
    u32::from(taps.strength) << (taps.shift & 15) <= 127
}

/// A strength, how far a difference is shifted before it is taken off it, and what a byte
/// shifted so keeps.
pub(super) type Fading = (__m128i, __m128i, __m128i);

/// The samples each tap takes, forwards and backwards, for either weight.
type Places<'a, const N: usize> = [[[&'a Moved; 2]; N]; 2];

#[inline]
#[target_feature(enable = "sse4.1")]
pub(super) fn fading<const N: usize>(taps: &Taps<N>) -> Fading {
    let shift = taps.shift & 15;
    (
        _mm_set1_epi8(taps.strength as i8),
        _mm_cvtsi32_si128(shift as i32),
        _mm_set1_epi8((0xFFu32 >> shift) as i8),
    )
}

/// The sums of the taps of either weight, the first by turns with the second, whose weights
/// are by turns in `weights`: in 16 bits, the sixteen in two halves.
#[inline]
#[target_feature(enable = "sse4.1")]
fn weighted([near, far]: [__m128i; 2], weights: __m128i) -> [__m128i; 2] {
    [
        _mm_maddubs_epi16(weights, _mm_unpacklo_epi8(near, far)),
        _mm_maddubs_epi16(weights, _mm_unpackhi_epi8(near, far)),
    ]
}

/// The rows of `v`, two of 8 samples or four of 4, into `out` from row `row` on.
#[inline]
#[target_feature(enable = "sse4.1")]
fn put<const W: usize>(out: &mut Out<'_, u8>, row: usize, v: __m128i) {
    if W == 8 {
        out.put(row, _mm_cvtsi128_si64(v).to_le_bytes());
        out.put(row + 1, _mm_extract_epi64::<1>(v).to_le_bytes());
    } else {
        out.put(row, _mm_cvtsi128_si32(v).to_le_bytes());
        out.put(row + 1, _mm_extract_epi32::<1>(v).to_le_bytes());
        out.put(row + 2, _mm_extract_epi32::<2>(v).to_le_bytes());
        out.put(row + 3, _mm_extract_epi32::<3>(v).to_le_bytes());
    }
}

/// [`super::super::cdef::filter_bytes_at`] with SSE4.1 for the block of each of `windows`, for
/// taps that [`fit`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn filter_bytes<
    const W: usize,
    const PRI: bool,
    const SEC: bool,
    const N: usize,
>(
    windows: [&Window<u8>; N],
    x: usize,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: [&mut Out<'_, u8>; N],
) {
    let there = const { &[[0; SIDE]; ROWS] };
    filter_all::<W, PRI, SEC, N, false>(windows, there, x, height, pri, sec, out);
}

/// [`super::super::cdef::filter_bytes_among`] with SSE4.1, for taps that [`fit`].
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn filter_bytes_among<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    there: &Window<u8>,
    x: usize,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Out<'_, u8>,
) {
    filter_all::<W, PRI, SEC, 1, true>([window], there, x, height, pri, sec, [out]);
}

/// [`filter_bytes`], and [`filter_bytes_among`] if `AMONG`: `there` has 255 in the place of each
/// sample that is there, and 0 in that of any other, around its first block.
#[inline]
#[target_feature(enable = "sse4.1")]
fn filter_all<
    const W: usize,
    const PRI: bool,
    const SEC: bool,
    const N: usize,
    const AMONG: bool,
>(
    windows: [&Window<u8>; N],
    there: &Window<u8>,
    x: usize,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: [&mut Out<'_, u8>; N],
) {
    let (pri_by, sec_by) = (fading(pri), fading(sec));
    let by_turns = |[a, b]: [i16; 2]| _mm_set1_epi16(a | b << 8);
    let (pri_weights, sec_weights) = (by_turns(pri.weights), by_turns(sec.weights));
    let rows = 16 / W;
    for (window, out) in windows.into_iter().zip(out) {
        let block = moved(window, x, 0);
        let both = |place: isize| [moved(window, x, place), moved(window, x, -place)];
        let pri_from: Places<'_, 1> = pri.places.map(|places| places.map(both));
        let sec_from: Places<'_, 2> = sec.places.map(|places| places.map(both));
        let both = |place: isize| [moved(there, REACH, place), moved(there, REACH, -place)];
        let pri_there: Places<'_, 1> = pri.places.map(|places| places.map(both));
        let sec_there: Places<'_, 2> = sec.places.map(|places| places.map(both));
        for i in 0..(height / rows).min(W / 2) {
            let x = sixteen::<W>(block, i);
            let (mut max, mut min) = (x, x);
            let mut sums = [_mm_setzero_si128(); 2];
            macro_rules! take {
                ($from:expr, $there:expr, $by:expr, $weights:expr) => {
                    let mut parts = [_mm_setzero_si128(); 2];
                    for (part, (places, there)) in parts.iter_mut().zip($from.iter().zip($there)) {
                        for (from, there) in places.as_flattened().iter().zip(there.as_flattened())
                        {
                            let mut p = sixteen::<W>(from, i);
                            if AMONG {
                                // `x` for a sample that isn't there: their difference is 0,
                                // and neither limit moves.
                                let apart = _mm_xor_si128(p, x);
                                let apart = _mm_and_si128(apart, sixteen::<W>(there, i));
                                p = _mm_xor_si128(x, apart);
                            }
                            *part = _mm_add_epi8(*part, constrained_bytes(p, x, $by));
                            if PRI && SEC {
                                max = _mm_max_epi8(max, p);
                                min = _mm_min_epi8(min, p);
                            }
                        }
                    }
                    for (sum, part) in sums.iter_mut().zip(weighted(parts, $weights)) {
                        *sum = _mm_add_epi16(*sum, part);
                    }
                };
            }
            if PRI {
                take!(&pri_from, &pri_there, pri_by, pri_weights);
            }
            if SEC {
                take!(&sec_from, &sec_there, sec_by, sec_weights);
            }
            let [low, high] = sums.map(|sum| {
                let sum = _mm_add_epi16(sum, _mm_srai_epi16::<15>(sum));
                _mm_srai_epi16::<4>(_mm_add_epi16(sum, _mm_set1_epi16(8)))
            });
            // The samples as they are held stay within a byte with a sign.
            let mut filtered = _mm_adds_epi8(x, _mm_packs_epi16(low, high));
            if PRI && SEC {
                filtered = _mm_max_epi8(_mm_min_epi8(filtered, max), min);
            }
            put::<W>(out, i * rows, _mm_xor_si128(filtered, _mm_set1_epi8(-128)));
        }
    }
}

/// The squares of the sums `sums` of a direction's lines, each by 840 over how many samples
/// its line has, which is what `first` times `second` comes to: 28 by 30 for a line of one
/// sample down to 7 by 15 for one of eight, so that a sum, 128 a sample at most, stays within
/// 16 bits by either. Four parts of a sum.
#[inline]
#[target_feature(enable = "sse4.1")]
fn squares(sums: __m128i, first: __m128i, second: __m128i) -> __m128i {
    _mm_madd_epi16(_mm_mullo_epi16(sums, first), _mm_mullo_epi16(sums, second))
}

/// The cost of the lines that go a sample across with each row down, in four parts.
#[inline]
#[target_feature(enable = "sse4.1")]
fn diagonal([a, b, c, d, e, f, g, h]: [__m128i; 8]) -> __m128i {
    macro_rules! moved {
        ($($row:ident $by:literal $back:literal),*) => {{
            let (mut low, mut high) = (a, _mm_setzero_si128());
            $(
                low = _mm_add_epi16(low, _mm_slli_si128::<$by>($row));
                high = _mm_add_epi16(high, _mm_srli_si128::<$back>($row));
            )*
            (low, high)
        }};
    }
    let (low, high) = moved!(b 2 14, c 4 12, d 6 10, e 8 8, f 10 6, g 12 4, h 14 2);
    // The last of `high` is no line, and 0.
    _mm_add_epi32(
        squares(
            low,
            _mm_setr_epi16(28, 20, 14, 14, 12, 10, 10, 7),
            _mm_setr_epi16(30, 21, 20, 15, 14, 14, 12, 15),
        ),
        squares(
            high,
            _mm_setr_epi16(10, 10, 12, 14, 14, 20, 28, 0),
            _mm_setr_epi16(12, 14, 14, 15, 20, 21, 30, 0),
        ),
    )
}

/// The cost of the lines that go a sample across with every two rows down, whose sums `pairs`
/// has, in four parts.
#[inline]
#[target_feature(enable = "sse4.1")]
fn between([a, b, c, d]: [__m128i; 4]) -> __m128i {
    let low = _mm_add_epi16(
        _mm_add_epi16(a, _mm_slli_si128::<2>(b)),
        _mm_add_epi16(_mm_slli_si128::<4>(c), _mm_slli_si128::<6>(d)),
    );
    let high = _mm_add_epi16(
        _mm_srli_si128::<14>(b),
        _mm_add_epi16(_mm_srli_si128::<12>(c), _mm_srli_si128::<10>(d)),
    );
    _mm_add_epi32(
        squares(
            low,
            _mm_setr_epi16(20, 14, 10, 7, 7, 7, 7, 7),
            _mm_setr_epi16(21, 15, 14, 15, 15, 15, 15, 15),
        ),
        squares(
            high,
            _mm_setr_epi16(10, 14, 20, 0, 0, 0, 0, 0),
            _mm_setr_epi16(14, 15, 21, 0, 0, 0, 0, 0),
        ),
    )
}

/// The cost of the columns, whose sums in pairs of rows `pairs` has, in four parts.
#[inline]
#[target_feature(enable = "sse4.1")]
fn columns([a, b, c, d]: [__m128i; 4]) -> __m128i {
    let sums = _mm_add_epi16(_mm_add_epi16(a, b), _mm_add_epi16(c, d));
    squares(sums, _mm_set1_epi16(7), _mm_set1_epi16(15))
}

/// [`super::super::cdef::costs`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn costs(rows: &[[i16; 8]; 8]) -> [i32; 8] {
    all(halves(rows.each_ref().map(|row| load_words(row))))
}

/// [`super::super::cdef::direction`] with SSE4.1.
#[target_feature(enable = "sse4.1")]
pub(in super::super) fn direction(window: &Window<u8>, x: usize) -> (usize, i32) {
    let block = moved(window, x, 0);
    let rows = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
        let row = block.get(i * SIDE..).and_then(|row| row.first_chunk());
        // The samples less 128 are what the window holds.
        _mm_cvtepi8_epi16(_mm_cvtsi64_si128(i64::from_le_bytes(
            row.copied().unwrap_or_default(),
        )))
    });
    let [first, last] = halves(rows);
    // The largest cost in every lane, and which of the eight are as large.
    let most = _mm_max_epi32(first, last);
    let most = _mm_max_epi32(most, _mm_shuffle_epi32::<0b0100_1110>(most));
    let most = _mm_max_epi32(most, _mm_shuffle_epi32::<0b1011_0001>(most));
    let same = _mm_packs_epi32(_mm_cmpeq_epi32(first, most), _mm_cmpeq_epi32(last, most));
    let dir = (_mm_movemask_epi8(same) | 1 << 16).trailing_zeros() as usize / 2;
    let across = crate::util::at(&all([first, last]), (dir + 4) & 7);
    (dir, (_mm_cvtsi128_si32(most) - across) >> 10)
}

/// The costs in `halves`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn all([first, last]: [__m128i; 2]) -> [i32; 8] {
    let mut costs = [0; 8];
    let (low, high) = costs.split_at_mut(4);
    for (to, from) in [(low, first), (high, last)] {
        if let Some(to) = to.first_chunk_mut() {
            store_four(to, from);
        }
    }
    costs
}

/// The costs of the first four directions and of the last four, of a block's `rows`.
///
/// The directions are one another's in a block turned over: with its rows from the last to the
/// first, `cost[0]` is `cost[4]` and `cost[7]` is `cost[5]`; with rows for columns, `cost[7]`,
/// `cost[5]` and `cost[6]` are `cost[1]`, `cost[3]` and `cost[2]`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn halves(rows: [__m128i; 8]) -> [__m128i; 2] {
    let pairs = |[a, b, c, d, e, f, g, h]: [__m128i; 8]| {
        [
            _mm_add_epi16(a, b),
            _mm_add_epi16(c, d),
            _mm_add_epi16(e, f),
            _mm_add_epi16(g, h),
        ]
    };
    let reversed = |[a, b, c, d]: [__m128i; 4]| [d, c, b, a];
    let [a, b, c, d, e, f, g, h] = rows;
    let (down, across) = (pairs(rows), pairs(transposed(rows)));
    let sum = |a, b, c, d| _mm_hadd_epi32(_mm_hadd_epi32(a, b), _mm_hadd_epi32(c, d));
    let first = sum(
        diagonal(rows),
        between(across),
        columns(across),
        between(reversed(across)),
    );
    let last = sum(
        diagonal([h, g, f, e, d, c, b, a]),
        between(reversed(down)),
        columns(down),
        between(down),
    );
    [first, last]
}
