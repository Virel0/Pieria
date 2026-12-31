//! The sums and squares of the CDEF direction process with SSE4.1.

use std::arch::x86_64::{
    __m128i, _mm_add_epi16, _mm_add_epi32, _mm_cmpeq_epi32, _mm_cvtepi8_epi16, _mm_cvtsi64_si128,
    _mm_cvtsi128_si32, _mm_hadd_epi32, _mm_madd_epi16, _mm_max_epi32, _mm_movemask_epi8,
    _mm_mullo_epi16, _mm_packs_epi32, _mm_set1_epi16, _mm_setr_epi16, _mm_setzero_si128,
    _mm_shuffle_epi32, _mm_slli_si128, _mm_srli_si128, _mm_storeu_si128,
};

use super::super::cdef::{SIDE, Window};
use super::cdef::moved;
use super::{load_words, transposed};

/// Four numbers of 32 bits into `to`.
#[inline]
#[target_feature(enable = "sse4.1")]
fn store_four(to: &mut [i32; 4], v: __m128i) {
    // SAFETY: the array holds the 16 bytes written, and the store needs no alignment.
    unsafe { _mm_storeu_si128(to.as_mut_ptr().cast(), v) }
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
