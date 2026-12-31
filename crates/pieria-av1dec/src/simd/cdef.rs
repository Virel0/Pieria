//! The CDEF filter process (7.15.3) for a block of one plane, in 16-bit lanes: samples have 10
//! bits at most, a strength 60 at most and a tap 4, so no sum leaves them. Blocks of 4 samples
//! a row are filtered two rows at a time. A block of bytes with none of the samples around it
//! outside the frame has a filter of its own, on sixteen samples at a time
//! ([`filter_bytes_at`]).

pub(crate) use super::costs::{costs, direction, picked};
#[cfg(any(test, feature = "twins"))]
pub(crate) use super::costs::{costs_twin, direction_twin};

/// What stands for a sample that isn't in the frame. `constrain( )` gives 0 for its
/// difference from any sample, whatever the strength; it is larger than any sample as an
/// unsigned number and smaller as a signed one, so neither limit takes it up; and its
/// difference from a sample stays within 16 bits.
pub(crate) const ABSENT: u16 = 0xc000;

/// The samples a block is filtered from: rows `stride` apart in `lines`, the block's first
/// sample at `from`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Block<'a> {
    pub(crate) lines: &'a [u16],
    pub(crate) stride: usize,
    pub(crate) from: usize,
    /// Its rows, 8 at most.
    pub(crate) height: usize,
}

/// The taps that share a strength: how far the samples `N` of them take lie from the one
/// filtered, on one side (each has another as far on the other side), for each of the two
/// weights.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Taps<const N: usize> {
    pub(crate) places: [[isize; N]; 2],
    pub(crate) weights: [i16; 2],
    pub(crate) strength: u16,
    /// The damping less the strength's logarithm.
    pub(crate) shift: u32,
}

/// How far past a block the filter reads.
pub(crate) const REACH: usize = 2;

/// How far apart the rows of a [`Window`] are: 64 samples and [`REACH`] either side, in whole
/// registers. And how many rows it has.
pub(crate) const SIDE: usize = 80;
pub(crate) const ROWS: usize = 12;

/// The blocks of up to 8 rows that lie 64 samples across, among the samples around them: the
/// first block's first sample is [`REACH`] rows down and samples across. What follows in each
/// row may be anything. Bytes are held as [`HELD`] says.
pub(crate) type Window<T> = [[T; SIDE]; ROWS];

/// What the bytes of a [`Window`] differ by from the samples. On x86-64 they are the samples
/// less 128, as bytes with a sign: the difference of two of those has instructions for its size
/// and for its sign, where one of two bytes without takes twice as many. NEON has them for
/// bytes without a sign.
pub(crate) const HELD: u8 = if cfg!(target_arch = "x86_64") {
    0x80
} else {
    0
};

/// Where a block is written: its first sample is the first of `rows`, and its rows start
/// `pitch` apart.
#[derive(Debug)]
pub(crate) struct Out<'a, T> {
    pub(crate) rows: &'a mut [T],
    pub(crate) pitch: usize,
}

impl<T: Copy> Out<'_, T> {
    /// Writes `samples` as row `row`, if all of them fit.
    #[inline(always)]
    pub(crate) fn put<const W: usize>(&mut self, row: usize, samples: [T; W]) {
        self.put_at(row, 0, samples);
    }

    /// Writes `samples` from sample `x` of row `row` on, if all of them fit.
    #[inline(always)]
    pub(crate) fn put_at<const W: usize>(&mut self, row: usize, x: usize, samples: [T; W]) {
        let to = self.rows.get_mut(row * self.pitch + x..);
        if let Some(to) = to.and_then(|to| to.first_chunk_mut()) {
            *to = samples;
        }
    }
}

/// A block's rows after the filter.
pub(crate) type Rows = [[u16; 8]; 8];

/// `W` samples from place `at` of `lines`, or absent ones where it ends.
#[inline(always)]
pub(super) fn samples<const W: usize>(lines: &[u16], at: usize) -> &[u16; W] {
    let from = lines.get(at..).and_then(|lines| lines.first_chunk());
    from.unwrap_or(const { &[ABSENT; W] })
}

/// Filters `block`, `W` samples wide (4 or 8), with the primary taps `pri` if `PRI` and the
/// secondary ones `sec` if `SEC`, into the first samples of the rows of `out`.
///
/// With one of the two alone the limits are left out: the taps of either sum to 12 of 16, so
/// the result lies among the samples it was made of.
pub(crate) fn filter<const W: usize, const PRI: bool, const SEC: bool>(
    block: &Block<'_>,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Rows,
) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { super::x86::cdef::filter::<W, PRI, SEC>(block, pri, sec, out) };
    }
    #[cfg(target_arch = "aarch64")]
    if super::aarch64::has_neon() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { super::aarch64::cdef::filter::<W, PRI, SEC>(block, pri, sec, out) };
    }
    filter_twin::<W, PRI, SEC>(block, pri, sec, out);
}

/// As [`filter`] for the block whose first sample is `x` across the first block's row of
/// `window`: `height` rows of `W` samples of 8 bits (8 rows, or 4 or 8 of 4), all of the samples
/// around it being in the frame. A step from a sample is [`REACH`] at most, down and across,
/// a primary strength 15 and a secondary one 4. The rows go to `out`.
pub(crate) fn filter_bytes_at<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    x: usize,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Out<'_, u8>,
) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() && super::x86::cdef::fit(pri) && super::x86::cdef::fit(sec) {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe {
            super::x86::cdef::filter_bytes::<W, PRI, SEC, 1>([window], x, height, pri, sec, [out])
        };
    }
    #[cfg(target_arch = "aarch64")]
    if super::aarch64::has_neon() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe {
            super::aarch64::cdef::filter_bytes::<W, PRI, SEC>(window, x, height, pri, sec, out)
        };
    }
    filter_bytes_at_twin::<W, PRI, SEC>(window, x, height, pri, sec, out);
}

/// [`filter_bytes_at`] for a block of each of two windows, those of the two chroma planes,
/// whose taps are the same.
pub(crate) fn filter_bytes_of_two<const W: usize, const PRI: bool, const SEC: bool>(
    windows: [&Window<u8>; 2],
    x: usize,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: [&mut Out<'_, u8>; 2],
) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() && super::x86::cdef::fit(pri) && super::x86::cdef::fit(sec) {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe {
            super::x86::cdef::filter_bytes::<W, PRI, SEC, 2>(windows, x, height, pri, sec, out)
        };
    }
    for (window, out) in windows.into_iter().zip(out) {
        filter_bytes_at::<W, PRI, SEC>(window, x, height, pri, sec, out);
    }
}

/// [`filter_bytes_at`] for a block some of whose neighbours aren't there: `there` has 255 in
/// the place of each sample that is, and 0 in the others', around its first block.
pub(crate) fn filter_bytes_among<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    there: &Window<u8>,
    x: usize,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Out<'_, u8>,
) {
    #[cfg(target_arch = "x86_64")]
    if super::x86::has_sse41() && super::x86::cdef::fit(pri) && super::x86::cdef::fit(sec) {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe {
            super::x86::cdef::filter_bytes_among::<W, PRI, SEC>(
                window, there, x, height, pri, sec, out,
            )
        };
    }
    filter_bytes_among_twin::<W, PRI, SEC>(window, there, x, height, pri, sec, out);
}

/// [`filter_bytes_among`] by [`filter`].
pub(crate) fn filter_bytes_among_twin<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    there: &Window<u8>,
    x: usize,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Out<'_, u8>,
) {
    let mut lines = [[ABSENT; SIDE]; ROWS];
    for (to, (from, there)) in lines.iter_mut().zip(window.iter().zip(there)) {
        let from = from.get(x.saturating_sub(REACH)..).unwrap_or_default();
        for (to, (&s, &there)) in to.iter_mut().zip(from.iter().zip(there)) {
            if there != 0 {
                *to = u16::from(s ^ HELD);
            }
        }
    }
    let block = Block {
        lines: lines.as_flattened(),
        stride: SIDE,
        from: REACH * SIDE + REACH,
        height,
    };
    put_words::<W, PRI, SEC>(&block, pri, sec, out);
}

/// Filters `block` by [`filter`] into `out`.
#[inline(always)]
fn put_words<const W: usize, const PRI: bool, const SEC: bool>(
    block: &Block<'_>,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Out<'_, u8>,
) {
    let mut words = [[0; 8]; 8];
    filter::<W, PRI, SEC>(block, pri, sec, &mut words);
    for (i, row) in words.iter().enumerate().take(block.height) {
        if let Some(row) = row.first_chunk::<W>() {
            out.put(i, row.map(|v| v as u8));
        }
    }
}

/// [`filter_bytes_at`] by [`filter`].
pub(crate) fn filter_bytes_at_twin<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    x: usize,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Out<'_, u8>,
) {
    let lines = window.map(|row| row.map(|s| u16::from(s ^ HELD)));
    let block = Block {
        lines: lines.as_flattened(),
        stride: SIDE,
        from: REACH * SIDE + x,
        height,
    };
    put_words::<W, PRI, SEC>(&block, pri, sec, out);
}

/// [`filter_bytes_at`] for the first block of `window`, into the first samples of the rows of
/// `out`.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn filter_bytes<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut [[u8; 8]; 8],
) {
    let mut out = Out {
        rows: out.as_flattened_mut(),
        pitch: 8,
    };
    filter_bytes_at::<W, PRI, SEC>(window, REACH, height, pri, sec, &mut out);
}

/// [`filter_bytes`] by [`filter_bytes_at_twin`].
#[cfg(any(test, feature = "twins"))]
pub(crate) fn filter_bytes_twin<const W: usize, const PRI: bool, const SEC: bool>(
    window: &Window<u8>,
    height: usize,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut [[u8; 8]; 8],
) {
    let mut out = Out {
        rows: out.as_flattened_mut(),
        pitch: 8,
    };
    filter_bytes_at_twin::<W, PRI, SEC>(window, REACH, height, pri, sec, &mut out);
}

/// Where the secondary taps of direction 0 lie in a [`Window`]: a sample down and one across,
/// then two of each.
pub(crate) const CROSS: [[isize; 2]; 2] = [[SIDE as isize, 1], [2 * SIDE as isize, 2]];

/// [`filter_bytes_at`] with the secondary taps `sec` alone for each 8x8 block of `window`'s
/// first eight that `marks` has, into `out`, whose first sample is the first block's.
///
/// Where the taps are those of direction 0, the two samples either side of each sample across
/// and down, a sample's difference from the one after it is that one's from it with the
/// other sign, so each is worked out once for sixteen samples of a row.
pub(crate) fn cross_bytes(window: &Window<u8>, marks: u8, sec: &Taps<2>, out: &mut Out<'_, u8>) {
    if sec.places == CROSS && sec.weights == [2, 1] && sec.strength <= 4 {
        #[cfg(target_arch = "x86_64")]
        if super::x86::has_sse41() && super::x86::cdef::fit(sec) {
            // SAFETY: the function needs SSE4.1, which the processor was just said to have.
            return unsafe { super::x86::cross::cross(window, marks, sec, out) };
        }
        #[cfg(target_arch = "aarch64")]
        if super::aarch64::has_neon() {
            // SAFETY: the function needs NEON, which the processor was just said to have.
            return unsafe { super::aarch64::cross::cross(window, marks, sec, out) };
        }
    }
    cross_bytes_twin(window, marks, sec, out);
}

/// [`cross_bytes`] a block at a time.
pub(crate) fn cross_bytes_twin(
    window: &Window<u8>,
    marks: u8,
    sec: &Taps<2>,
    out: &mut Out<'_, u8>,
) {
    let none = Taps {
        places: [[0], [0]],
        weights: [0, 0],
        strength: 0,
        shift: 0,
    };
    for b in (0..8).filter(|b| marks >> b & 1 != 0) {
        let mut out = Out {
            rows: out.rows.get_mut(b * 8..).unwrap_or_default(),
            pitch: out.pitch,
        };
        filter_bytes_at_twin::<8, false, true>(window, REACH + b * 8, 8, &none, sec, &mut out);
    }
}

/// `constrain( diff, threshold, damping )` of the differences of the samples `p` from `x`,
/// added to `sum`. Each step is a loop of its own over the row, which the compiler makes one
/// instruction of.
#[inline(always)]
fn add_constrained<const W: usize>(
    sum: &mut [i16; W],
    p: &[u16; W],
    x: &[u16; W],
    (strength, shift): (u16, u32),
) {
    let mut diff = [0i16; W];
    for (d, (&p, &x)) in diff.iter_mut().zip(p.iter().zip(x)) {
        *d = p.wrapping_sub(x) as i16;
    }
    let size = diff.map(|d| d.max(d.wrapping_neg()));
    let left = size.map(|s| strength.saturating_sub(s as u16 >> (shift & 15)) as i16);
    for (sum, ((&left, &size), &d)) in sum.iter_mut().zip(left.iter().zip(&size).zip(&diff)) {
        let sign = d >> 15;
        *sum += (left.min(size) ^ sign) - sign;
    }
}

/// `constrain( )` of one difference, by [`add_constrained`].
#[cfg(test)]
pub(crate) fn constrained(p: u16, x: u16, strength: u16, shift: u32) -> i16 {
    let mut sum = [0; 8];
    add_constrained(&mut sum, &[p; 8], &[x; 8], (strength, shift));
    assert_eq!(sum, [sum[0]; 8]);
    sum[0]
}

/// [`filter`] in plain Rust.
pub(crate) fn filter_twin<const W: usize, const PRI: bool, const SEC: bool>(
    block: &Block<'_>,
    pri: &Taps<1>,
    sec: &Taps<2>,
    out: &mut Rows,
) {
    for (i, out) in out.iter_mut().enumerate().take(block.height) {
        let start = block.from + i * block.stride;
        let row = |step: isize| samples::<W>(block.lines, start.wrapping_add_signed(step));
        let x = row(0);
        let (mut sum, mut max, mut min) = ([0i16; W], x.map(|v| v as i16), *x);
        macro_rules! take {
            ($taps:expr) => {
                for (places, &weight) in $taps.places.iter().zip(&$taps.weights) {
                    let mut part = [0i16; W];
                    for &place in places {
                        for p in [row(place), row(-place)] {
                            add_constrained(&mut part, p, x, ($taps.strength, $taps.shift));
                            if PRI && SEC {
                                max.iter_mut()
                                    .zip(p)
                                    .for_each(|(m, &p)| *m = (*m).max(p as i16));
                                min.iter_mut().zip(p).for_each(|(m, &p)| *m = (*m).min(p));
                            }
                        }
                    }
                    let sums = sum.iter_mut().zip(&part);
                    sums.for_each(|(sum, &part)| *sum += weight * part);
                }
            };
        }
        if PRI {
            take!(pri);
        }
        if SEC {
            take!(sec);
        }
        let Some(out) = out.first_chunk_mut::<W>() else {
            continue;
        };
        let limits = max.iter().zip(&min);
        for ((out, &x), (&sum, (&max, &min))) in out.iter_mut().zip(x).zip(sum.iter().zip(limits)) {
            let filtered = x as i16 + ((8 + sum + (sum >> 15)) >> 4);
            *out = if PRI && SEC {
                filtered.min(max).max(min as i16) as u16
            } else {
                filtered as u16
            };
        }
    }
}

#[cfg(test)]
mod tests;
