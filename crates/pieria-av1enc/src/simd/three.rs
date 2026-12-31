//! A block of bytes measured against two others and against the mean of the two, in one pass:
//! what the search of a frame between two others asks of each pair of vectors.

use super::Level;
use super::held::Held;

/// A block measured against, where it lies: the bytes from its first on, how far apart its
/// rows start, and how far after each byte the one it is averaged with first lies, rounding
/// up; 0 for the bytes themselves.
pub(crate) type Side<'a> = (&'a [u8], usize, usize);

/// The rows of `N` bytes of the block, and of each side and what it is averaged with.
pub(super) type Rows<'a, const N: usize> = (Held<'a, N>, [[Held<'a, N>; 2]; 2]);

/// The sums of absolute differences of the `n` × `n` block `block`, its rows as far apart as
/// it says, and each of `sides`, and of it and the two sides' means, rounded up. None if a
/// side doesn't hold its rows whole, for another `n` than 8, 16, 32 and 64, or without
/// instructions for it.
#[inline]
pub(crate) fn three(
    at: Level,
    block: (&[u8], usize),
    sides: [Side<'_>; 2],
    n: usize,
) -> Option<[u64; 3]> {
    match n {
        8 => sized::<8>(at, block, sides),
        16 => sized::<16>(at, block, sides),
        32 => sized::<32>(at, block, sides),
        64 => sized::<64>(at, block, sides),
        _ => None,
    }
}

/// The rows of a side and those they are averaged with, if it holds them whole.
#[inline]
fn held<const N: usize>((side, stride, after): Side<'_>) -> Option<[Held<'_, N>; 2]> {
    let with = Held::new(side.get(after..)?, stride, N)?;
    Some([Held::new(side, stride, N)?, with])
}

/// [`three`] for blocks of `N` bytes a side.
#[inline]
fn sized<const N: usize>(
    at: Level,
    (block, apart): (&[u8], usize),
    [first, second]: [Side<'_>; 2],
) -> Option<[u64; 3]> {
    let rows = (
        Held::<N>::new(block, apart, N)?,
        [held::<N>(first)?, held::<N>(second)?],
    );
    match at.0 {
        #[cfg(target_arch = "aarch64")]
        super::Kind::Neon => Some(super::aarch64::three(&rows)),
        #[cfg(target_arch = "x86_64")]
        super::Kind::Sse41 => Some(super::x86::three(&rows)),
        _ => None,
    }
}

/// [`three`] in plain Rust, for the tests and the fuzz target: where there are no
/// instructions for it, the search takes the sums one by one. The sides must hold their rows.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn twin((block, apart): (&[u8], usize), sides: [Side<'_>; 2], n: usize) -> [u64; 3] {
    let at = |bytes: &[u8], i: usize| bytes.get(i).copied().unwrap_or_default();
    let mean = |a: u8, b: u8| (u16::from(a) + u16::from(b)).div_ceil(2) as u8;
    let mut sums = [0u64; 3];
    for (y, x) in (0..n * n).map(|i| (i / n, i % n)) {
        let s = at(block, y * apart + x);
        let [a, b] = sides.map(|(side, stride, after)| {
            let i = y * stride + x;
            mean(at(side, i), at(side, i + after))
        });
        for (sum, p) in sums.iter_mut().zip([a, b, mean(a, b)]) {
            *sum += u64::from(s.abs_diff(p));
        }
    }
    sums
}

#[cfg(test)]
mod tests {
    use super::{three, twin};
    use crate::simd::{levels, narrowly};

    #[test]
    fn the_three_sums_are_those_of_plain_rust() {
        let mut seed = 7u64;
        let mut bytes = |len: usize, full: Option<u8>| -> Vec<u8> {
            let mut next = || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (seed >> 40) as u8
            };
            (0..len).map(|_| full.unwrap_or_else(&mut next)).collect()
        };
        for n in [8, 16, 32, 64] {
            for (full, stride) in [(None, n), (None, 80), (Some(255), 72)] {
                let block = bytes(64 * n, full.map(|_| 0));
                let (a, b) = (
                    bytes(stride * (n + 1) + 1, full),
                    bytes(90 * (n + 1) + 1, full),
                );
                for (p, q) in [(0, 0), (1, 90), (stride, 91), (stride + 1, 1)] {
                    let sides = [(&a[..], stride, p), (&b[..], 90, q)];
                    let want = twin((&block, 64), sides, n);
                    for at in levels() {
                        let ask = || three(at, (&block, 64), sides, n);
                        for got in [ask(), narrowly(ask)] {
                            assert!(got.is_none_or(|got| got == want), "{n} {p} {q}");
                        }
                    }
                    let best = three(crate::simd::level(), (&block, 64), sides, n);
                    assert!(best.is_some() || levels().len() == 1);
                }
                // A row short on any side: nothing measured.
                let sides = [(&a[..stride * n - 1], stride, 0), (&b[..], 90, 0)];
                let short = three(crate::simd::level(), (&block, 64), sides, n);
                assert!(n < stride || short.is_none());
                let (full, short) = ((&b[..], 90, 0), (&b[..], 90, 91));
                assert!(three(crate::simd::level(), (&block[..n], 64), [full, short], n).is_none());
            }
        }
    }
}
