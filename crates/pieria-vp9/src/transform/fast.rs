//! The inverse transforms the decoder runs: the butterflies of 8.7.1 as [`super::book`]
//! words them, written so that the compiler knows each one's places and angle and makes
//! straight-line code of them, and over a kind of number: 32 bits at 8 bits a sample, where
//! every product of a conformant stream fits, and 64 bits above.

use crate::tables::filters::COS64_LOOKUP;
use crate::util::at;

/// A number the transforms work in.
pub(crate) trait Num: Copy + Default {
    /// The number of `value`.
    fn of(value: i32) -> Self;
    /// Its value, cut to 32 bits.
    fn get(self) -> i32;
    fn add(self, other: Self) -> Self;
    fn sub(self, other: Self) -> Self;
    /// The product with a cosine, 15 bits and a sign.
    fn mul(self, by: i32) -> Self;
    /// `Round2( self, n )`.
    fn round(self, n: u32) -> Self;
    /// The arithmetic shift right.
    fn shr(self, n: u32) -> Self;
}

impl Num for i32 {
    #[inline(always)]
    fn of(value: i32) -> Self {
        value
    }

    #[inline(always)]
    fn get(self) -> i32 {
        self
    }

    #[inline(always)]
    fn add(self, other: Self) -> Self {
        self.wrapping_add(other)
    }

    #[inline(always)]
    fn sub(self, other: Self) -> Self {
        self.wrapping_sub(other)
    }

    #[inline(always)]
    fn mul(self, by: i32) -> Self {
        self.wrapping_mul(by)
    }

    #[inline(always)]
    fn round(self, n: u32) -> Self {
        self.wrapping_add(1 << (n - 1)) >> n
    }

    #[inline(always)]
    fn shr(self, n: u32) -> Self {
        self >> n
    }
}

impl Num for i64 {
    #[inline(always)]
    fn of(value: i32) -> Self {
        i64::from(value)
    }

    #[inline(always)]
    fn get(self) -> i32 {
        self as i32
    }

    #[inline(always)]
    fn add(self, other: Self) -> Self {
        self.wrapping_add(other)
    }

    #[inline(always)]
    fn sub(self, other: Self) -> Self {
        self.wrapping_sub(other)
    }

    #[inline(always)]
    fn mul(self, by: i32) -> Self {
        self.wrapping_mul(i64::from(by))
    }

    #[inline(always)]
    fn round(self, n: u32) -> Self {
        self.wrapping_add(1 << (n - 1)) >> n
    }

    #[inline(always)]
    fn shr(self, n: u32) -> Self {
        self >> n
    }
}

/// `cos64( angle )`.
#[inline(always)]
fn cos64(angle: i32) -> i32 {
    let angle2 = (angle & 127) as usize;
    match angle2 {
        0..=32 => at(&COS64_LOOKUP, angle2),
        33..=64 => -at(&COS64_LOOKUP, 64 - angle2),
        65..=96 => -at(&COS64_LOOKUP, angle2 - 64),
        _ => at(&COS64_LOOKUP, 128 - angle2),
    }
}

/// `brev( numBits, x )`.
#[inline(always)]
fn brev(bits: usize, x: usize) -> usize {
    let mut t = 0;
    let mut i = 0;
    while i < bits {
        t += ((x >> i) & 1) << (bits - 1 - i);
        i += 1;
    }
    t
}

/// The array `T`, and `S` beside it.
struct Arrays<N: Num> {
    t: [N; 32],
    s: [N; 16],
}

impl<N: Num> Arrays<N> {
    #[inline(always)]
    fn get(&self, i: usize) -> N {
        self.t.get(i).copied().unwrap_or_default()
    }

    #[inline(always)]
    fn set(&mut self, i: usize, value: N) {
        if let Some(slot) = self.t.get_mut(i) {
            *slot = value;
        }
    }

    /// `B( a, b, angle, flip )`.
    #[inline(always)]
    fn b(&mut self, a: usize, b: usize, angle: i32, flip: bool) {
        let (cos, sin) = (cos64(angle), cos64(angle - 32));
        let (ta, tb) = (self.get(a), self.get(b));
        let x = ta.mul(cos).sub(tb.mul(sin)).round(14);
        let y = ta.mul(sin).add(tb.mul(cos)).round(14);
        let (x, y) = if flip { (y, x) } else { (x, y) };
        self.set(a, x);
        self.set(b, y);
    }

    /// `H( a, b, flip )`.
    #[inline(always)]
    fn h(&mut self, a: usize, b: usize, flip: bool) {
        let (a, b) = if flip { (b, a) } else { (a, b) };
        let (x, y) = (self.get(a), self.get(b));
        self.set(a, x.add(y));
        self.set(b, x.sub(y));
    }

    /// `SB( a, b, angle, 1 )`.
    #[inline(always)]
    fn sb(&mut self, a: usize, b: usize, angle: i32) {
        let (cos, sin) = (cos64(angle), cos64(angle - 32));
        let (ta, tb) = (self.get(a), self.get(b));
        let x = ta.mul(cos).sub(tb.mul(sin));
        let y = ta.mul(sin).add(tb.mul(cos));
        if let Some(slot) = self.s.get_mut(a) {
            *slot = y;
        }
        if let Some(slot) = self.s.get_mut(b) {
            *slot = x;
        }
    }

    /// `SH( a, b )`.
    #[inline(always)]
    fn sh(&mut self, a: usize, b: usize) {
        let x = self.s.get(a).copied().unwrap_or_default();
        let y = self.s.get(b).copied().unwrap_or_default();
        self.set(a, x.add(y).round(14));
        self.set(b, x.sub(y).round(14));
    }

    /// The steps of the inverse DCT process (8.7.1.3) for `1 << n` numbers after its first,
    /// which is the process for half as many.
    #[inline(always)]
    fn dct_steps(&mut self, n: usize) {
        let (n0, n1, n2, n3) = (
            1usize << n,
            1usize << (n - 1),
            1usize << (n - 2),
            (1usize << n) >> 3,
        );
        for i in 0..n2 {
            self.b(n1 + i, n0 - 1 - i, 32 - brev(5, n1 + i) as i32, false);
        }
        if n >= 3 {
            for i in 0..n3 {
                for j in 0..2 {
                    self.h(n1 + 4 * i + 2 * j, n1 + 1 + 4 * i + 2 * j, j == 1);
                }
            }
        }
        if n == 5 {
            for i in 0..2 {
                for j in 0..2 {
                    let angle = 28 - 16 * i as i32 + 56 * j as i32;
                    self.b(
                        n0 - n + 3 - n2 * j - 4 * i,
                        n1 + n - 4 + n2 * j + 4 * i,
                        angle,
                        true,
                    );
                }
            }
            for i in 0..2 {
                for j in 0..4 {
                    self.h(n1 + n3 * j + i, n1 + n2 - 5 + n3 * j - i, j & 1 == 1);
                }
            }
        }
        if n >= 4 {
            for i in 0..=usize::from(n == 5) {
                for j in 0..2 {
                    let angle = 24 + 48 * j as i32;
                    self.b(
                        n0 - n + 2 - i - n2 * j,
                        n1 + n - 3 + i + n2 * j,
                        angle,
                        true,
                    );
                }
            }
            for i in 0..2 * n - 6 {
                for j in 0..2 {
                    self.h(n1 + n2 * j + i, n1 + n2 - 1 + n2 * j - i, j & 1 == 1);
                }
            }
        }
        if n >= 3 {
            for i in 0..n3 {
                self.b(n0 - n3 - 1 - i, n1 + n3 + i, 16, true);
            }
        }
        for i in 0..n1 {
            self.h(i, n0 - 1 - i, false);
        }
    }

    #[inline(always)]
    fn dct4(&mut self) {
        self.b(0, 1, 16, true);
        self.dct_steps(2);
    }

    #[inline(always)]
    fn dct8(&mut self) {
        self.dct4();
        self.dct_steps(3);
    }

    #[inline(always)]
    fn dct16(&mut self) {
        self.dct8();
        self.dct_steps(4);
    }

    #[inline(always)]
    fn dct32(&mut self) {
        self.dct16();
        self.dct_steps(5);
    }

    /// The inverse ADST4 process (8.7.1.6).
    #[inline(always)]
    fn adst4(&mut self) {
        const SINPI: [i32; 4] = [5283, 9929, 13377, 15212];
        let t = [self.get(0), self.get(1), self.get(2), self.get(3)];
        let s0 = t[0].mul(SINPI[0]);
        let s1 = t[0].mul(SINPI[1]);
        let s2 = t[1].mul(SINPI[2]);
        let s3 = t[2].mul(SINPI[3]);
        let s4 = t[2].mul(SINPI[0]);
        let s5 = t[3].mul(SINPI[1]);
        let s6 = t[3].mul(SINPI[3]);
        let s7 = t[0].sub(t[2]).add(t[3]).mul(SINPI[2]);
        let (x0, x1, x2, x3) = (s0.add(s3).add(s5), s1.sub(s4).sub(s6), s7, s2);
        self.set(0, x0.add(x3).round(14));
        self.set(1, x1.add(x3).round(14));
        self.set(2, x2.round(14));
        self.set(3, x0.add(x1).sub(x3).round(14));
    }

    /// The inverse ADST output array permutation process (8.7.1.5), then the signs.
    #[inline(always)]
    fn adst_out(&mut self, n: usize) {
        let copy = self.t;
        for i in 0..1usize << n {
            let bit = |k: usize| (i >> k) & 1;
            let from = if n == 4 {
                let (a, b, c, d) = (bit(3), bit(2), bit(1), bit(0));
                8 * (d ^ c) + 4 * (c ^ b) + 2 * (b ^ a) + a
            } else {
                let (a, b, c) = (bit(2), bit(1), bit(0));
                4 * (c ^ b) + 2 * (b ^ a) + a
            };
            self.set(i, copy.get(from).copied().unwrap_or_default());
        }
    }

    #[inline(always)]
    fn negate(&mut self, i: usize) {
        self.set(i, N::default().sub(self.get(i)));
    }

    /// The inverse ADST8 process (8.7.1.7) after its permutation.
    #[inline(always)]
    fn adst8(&mut self) {
        for i in 0..4 {
            self.sb(2 * i, 1 + 2 * i, 30 - 8 * i as i32);
        }
        for i in 0..4 {
            self.sh(i, 4 + i);
        }
        for i in 0..2 {
            self.sb(4 + 3 * i, 5 + i, 24 - 16 * i as i32);
        }
        for i in 0..2 {
            self.sh(4 + i, 6 + i);
        }
        for i in 0..2 {
            self.h(i, 2 + i, false);
        }
        for i in 0..2 {
            self.b(2 + 4 * i, 3 + 4 * i, 16, true);
        }
        self.adst_out(3);
        for i in 0..4 {
            self.negate(1 + 2 * i);
        }
    }

    /// The inverse ADST16 process (8.7.1.8) after its permutation.
    #[inline(always)]
    fn adst16(&mut self) {
        for i in 0..8 {
            self.sb(2 * i, 1 + 2 * i, 31 - 4 * i as i32);
        }
        for i in 0..8 {
            self.sh(i, 8 + i);
        }
        for i in 0..4 {
            self.sb(8 + 2 * i, 9 + 2 * i, 28 - 16 * i as i32);
        }
        for i in 0..4 {
            self.sh(8 + i, 12 + i);
        }
        for i in 0..4 {
            self.h(i, 4 + i, false);
        }
        for i in 0..2 {
            for j in 0..2 {
                self.sb(4 + 8 * i + 3 * j, 5 + 8 * i + j, 24 - 16 * j as i32);
            }
        }
        for i in 0..2 {
            for j in 0..2 {
                self.sh(4 + 8 * j + i, 6 + 8 * j + i);
            }
        }
        for i in 0..2 {
            for j in 0..2 {
                self.h(8 * j + i, 2 + 8 * j + i, false);
            }
        }
        for i in 0..2 {
            for j in 0..2 {
                self.b(
                    2 + 4 * j + 8 * i,
                    3 + 4 * j + 8 * i,
                    48 + 64 * (i ^ j) as i32,
                    false,
                );
            }
        }
        self.adst_out(4);
        for i in 0..2 {
            for j in 0..2 {
                self.negate(1 + 12 * j + 2 * i);
            }
        }
    }

    /// The inverse Walsh-Hadamard transform process (8.7.1.10).
    #[inline(always)]
    fn wht(&mut self, shift: u32) {
        let mut a = self.get(0).shr(shift);
        let mut c = self.get(1).shr(shift);
        let mut d = self.get(2).shr(shift);
        let mut b = self.get(3).shr(shift);
        a = a.add(c);
        d = d.sub(b);
        let e = a.sub(d).shr(1);
        b = e.sub(b);
        c = e.sub(c);
        a = a.sub(b);
        d = d.add(c);
        self.t[0] = a;
        self.t[1] = b;
        self.t[2] = c;
        self.t[3] = d;
    }
}

/// Which 1D transform a pass runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Dct,
    Adst,
    /// The Walsh-Hadamard transform, with its shift.
    Wht(u32),
}

/// One 1D transform of `1 << n` numbers: read with `read`, by place, and each result
/// rounded by `round` bits handed to `write`.
#[inline(always)]
fn pass<N: Num>(
    n: usize,
    kind: Kind,
    round: u32,
    read: impl Fn(usize) -> i32,
    mut write: impl FnMut(usize, i32),
) {
    let n0 = 1usize << n;
    let mut a = Arrays::<N> {
        t: [N::default(); 32],
        s: [N::default(); 16],
    };
    for i in 0..n0 {
        // The permutation each transform starts with (8.7.1.2, 8.7.1.4).
        let from = match kind {
            Kind::Dct => brev(n, i),
            Kind::Adst if n > 2 && i % 2 == 0 => n0 - 1 - i,
            Kind::Adst if n > 2 => i - 1,
            _ => i,
        };
        a.set(i, N::of(read(from)));
    }
    match (kind, n) {
        (Kind::Wht(shift), _) => a.wht(shift),
        (Kind::Dct, 2) => a.dct4(),
        (Kind::Dct, 3) => a.dct8(),
        (Kind::Dct, 4) => a.dct16(),
        (Kind::Dct, _) => a.dct32(),
        (Kind::Adst, 2) => a.adst4(),
        (Kind::Adst, 3) => a.adst8(),
        (Kind::Adst, _) => a.adst16(),
    }
    for i in 0..n0 {
        let value = a.get(i);
        write(
            i,
            if round > 0 {
                value.round(round).get()
            } else {
                value.get()
            },
        );
    }
}

/// The 2D inverse transform (8.7.2) of the `1 << n` by `1 << n` numbers of `block`, row after
/// row, in place. Only the first `rows` rows hold numbers that aren't 0.
pub(crate) fn inverse<N: Num>(
    block: &mut [i32],
    n: usize,
    tx_type: u8,
    lossless: bool,
    rows: usize,
) {
    let n0 = 1usize << n;
    let kinds = if lossless {
        [Kind::Wht(2), Kind::Wht(0)]
    } else {
        [tx_type & 2 != 0, tx_type & 1 != 0].map(|adst| if adst { Kind::Adst } else { Kind::Dct })
    };
    let round = if lossless { 0 } else { (n as u32 + 2).min(6) };
    for row in block.chunks_exact_mut(n0).take(rows) {
        let old: [i32; 32] = std::array::from_fn(|i| at(row, i));
        if kinds[0] == Kind::Dct && old.iter().skip(1).all(|&c| c == 0) {
            // The first coefficient alone: each butterfly it passes turns by a quarter,
            // and every number of the row comes out the same.
            row.fill(N::of(old[0]).mul(COS64_LOOKUP[16]).round(14).get());
            continue;
        }
        pass::<N>(
            n,
            kinds[0],
            0,
            |i| at(&old, i),
            |i, v| {
                if let Some(slot) = row.get_mut(i) {
                    *slot = v;
                }
            },
        );
    }
    if rows == 1 && kinds[1] == Kind::Dct {
        // One row: each column is its first number alone.
        let (first, rest) = block.split_at_mut(n0);
        for slot in first.iter_mut() {
            *slot = N::of(*slot)
                .mul(COS64_LOOKUP[16])
                .round(14)
                .round(round)
                .get();
        }
        for row in rest.chunks_exact_mut(n0) {
            row.copy_from_slice(first);
        }
        return;
    }
    for j in 0..n0 {
        let old: [i32; 32] = std::array::from_fn(|i| at(block, i * n0 + j));
        pass::<N>(
            n,
            kinds[1],
            round,
            |i| at(&old, i),
            |i, v| {
                if let Some(slot) = block.get_mut(i * n0 + j) {
                    *slot = v;
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::book;
    use super::*;

    #[test]
    fn the_fast_transforms_are_the_book_s() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 33) as i32
        };
        for round in 0..400 {
            let n = 2 + round % 4;
            let n0 = 1usize << n;
            let lossless = n == 2 && round % 5 == 0;
            let tx_type = if n == 5 { 0 } else { (round / 4 % 4) as u8 };
            // Few coefficients, or many small ones, as far down as `rows` rows.
            let rows = if round % 7 == 0 {
                1
            } else {
                1 + next().unsigned_abs() as usize % n0
            };
            let mut block = vec![0i32; n0 * n0];
            let most = [3, 40, 600][round % 3];
            for slot in block.iter_mut().take(rows * n0) {
                if next() % 3 == 0 {
                    *slot = next() % (most + 1) - most / 2;
                }
                // Rows of their first number alone, too.
                if round % 11 == 0 {
                    break;
                }
            }
            let mut by_the_book = block.clone();
            book::inverse(&mut by_the_book, n, tx_type, lossless);
            let mut narrow = block.clone();
            inverse::<i32>(&mut narrow, n, tx_type, lossless, rows);
            assert_eq!(narrow, by_the_book, "round {round}: n {n}, type {tx_type}");
            inverse::<i64>(&mut block, n, tx_type, lossless, rows);
            assert_eq!(
                block, by_the_book,
                "round {round}: n {n}, type {tx_type}, 64 bits"
            );
        }
    }
}
