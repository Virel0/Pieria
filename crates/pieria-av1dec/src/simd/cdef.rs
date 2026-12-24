//! The CDEF filter process (7.15.3) for a block of one plane, in 16-bit lanes: samples have 10
//! bits at most, a strength 60 at most and a tap 4, so no sum leaves them. Blocks of 4 samples
//! a row are filtered two rows at a time.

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
