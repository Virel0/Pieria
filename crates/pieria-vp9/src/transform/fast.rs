//! The inverse transforms the decoder runs: the butterflies of 8.7.1 as [`super::book`]
//! words them, written so that the compiler knows each one's places and angle and makes
//! straight-line code of them, and over a kind of number: 32 bits at 8 bits a sample, where
//! every product of a conformant stream fits, and 64 bits above.

use super::num::Num;
use crate::tables::filters::COS64_LOOKUP;
use crate::util::{at, row};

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
    s: [N::Wide; 16],
    has: N::Has,
}

impl<N: Num> Arrays<N> {
    #[inline(always)]
    fn get(&self, i: usize) -> N {
        self.t.get(i).copied().unwrap_or(N::splat(self.has, 0))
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
        let x = N::narrow(self.has, ta.madd(tb, cos, -sin));
        let y = N::narrow(self.has, ta.madd(tb, sin, cos));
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
        let x = ta.madd(tb, cos, -sin);
        let y = ta.madd(tb, sin, cos);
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
        let (Some(&x), Some(&y)) = (self.s.get(a), self.s.get(b)) else {
            return;
        };
        self.set(a, N::narrow(self.has, N::wide_add(x, y)));
        self.set(b, N::narrow(self.has, N::wide_sub(x, y)));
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
        let (add, sub) = (N::wide_add, N::wide_sub);
        // `s0 + s3 + s5`, `s1 - s4 - s6`, `s7` and `s2`.
        let x0 = add(
            t[0].madd(t[2], SINPI[0], SINPI[3]),
            t[3].madd(t[3], SINPI[1], 0),
        );
        let x1 = add(
            t[0].madd(t[2], SINPI[1], -SINPI[0]),
            t[3].madd(t[3], -SINPI[3], 0),
        );
        let v = t[0].sub(t[2]).add(t[3]);
        let x2 = v.madd(v, SINPI[2], 0);
        let x3 = t[1].madd(t[1], SINPI[2], 0);
        let has = self.has;
        self.set(0, N::narrow(has, add(x0, x3)));
        self.set(1, N::narrow(has, add(x1, x3)));
        self.set(2, N::narrow(has, x2));
        self.set(3, N::narrow(has, sub(add(x0, x1), x3)));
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
            self.set(i, copy.get(from).copied().unwrap_or(N::splat(self.has, 0)));
        }
    }

    #[inline(always)]
    fn negate(&mut self, i: usize) {
        self.set(i, N::splat(self.has, 0).sub(self.get(i)));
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
        let mut a = self.get(0).shift(shift);
        let mut c = self.get(1).shift(shift);
        let mut d = self.get(2).shift(shift);
        let mut b = self.get(3).shift(shift);
        a = a.add(c);
        d = d.sub(b);
        let e = a.sub(d).shift(1);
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
pub(super) enum Kind {
    Dct,
    Adst,
    /// The Walsh-Hadamard transform, with its shift.
    Wht(u32),
}

/// One 1D transform of `1 << n` numbers, or one in each lane: read with `read`, by place,
/// and each result rounded by `round` bits handed to `write`.
#[inline(always)]
pub(super) fn pass<N: Num>(
    has: N::Has,
    (n, kind, round): (usize, Kind, u32),
    read: impl Fn(usize) -> N,
    mut write: impl FnMut(usize, N),
) {
    let n0 = 1usize << n;
    let zero = N::splat(has, 0);
    let mut a = Arrays::<N> {
        t: [zero; 32],
        s: [zero.madd(zero, 0, 0); 16],
        has,
    };
    for i in 0..n0 {
        // The permutation each transform starts with (8.7.1.2, 8.7.1.4).
        let from = match kind {
            Kind::Dct => brev(n, i),
            Kind::Adst if n > 2 && i % 2 == 0 => n0 - 1 - i,
            Kind::Adst if n > 2 => i - 1,
            _ => i,
        };
        a.set(i, read(from));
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
                value.round(has, round)
            } else {
                value
            },
        );
    }
}

/// `Round2( Round2( x * cos64( 16 ), 14 ), round )`: what one coefficient alone becomes
/// through a DCT, each butterfly it passes turning by a quarter.
pub(super) fn alone(x: i32, round: u32) -> i32 {
    let turned = (i64::from(x) * i64::from(COS64_LOOKUP[16]) + (1 << 13)) >> 14;
    if round == 0 {
        turned as i32
    } else {
        ((turned + (1 << (round - 1))) >> round) as i32
    }
}

/// The 2D inverse transform (8.7.2) of the `1 << n` by `1 << n` numbers of `block`, row after
/// row, in place. Only the first `rows` rows hold numbers that aren't 0.
#[inline(always)]
pub(crate) fn inverse<N: Num>(
    has: N::Has,
    block: &mut [i32],
    n: usize,
    (tx_type, lossless): (u8, bool),
    rows: usize,
) {
    let n0 = 1usize << n;
    let kinds = if lossless {
        [Kind::Wht(2), Kind::Wht(0)]
    } else {
        [tx_type & 2 != 0, tx_type & 1 != 0].map(|adst| if adst { Kind::Adst } else { Kind::Dct })
    };
    let round = if lossless { 0 } else { (n as u32 + 2).min(6) };
    // As many rows at once as a number has lanes, each lane a row.
    for first in (0..rows).step_by(N::LANES) {
        let group = block.get_mut(first * n0..).unwrap_or_default();
        let most = group.len().min(N::LANES * n0);
        let group = group.get_mut(..most).unwrap_or_default();
        let alone_each = group
            .chunks_exact(n0)
            .all(|row| row.iter().skip(1).all(|&c| c == 0));
        if kinds[0] == Kind::Dct && alone_each {
            // The first coefficient alone: every number of the row comes out the same.
            for row in group.chunks_exact_mut(n0) {
                row.fill(alone(at(row, 0), 0));
            }
            continue;
        }
        let old: [[i32; 8]; 32] =
            std::array::from_fn(|i| std::array::from_fn(|lane| at(group, lane * n0 + i)));
        let mut new = [[0i32; 8]; 32];
        pass::<N>(
            has,
            (n, kinds[0], 0),
            |i| N::load(has, row(&old, i)),
            |i, v| {
                if let Some(slot) = new.get_mut(i) {
                    v.store(slot);
                }
            },
        );
        for (lane, row) in group.chunks_exact_mut(n0).enumerate() {
            for (slot, new) in row.iter_mut().zip(&new) {
                *slot = at(new, lane);
            }
        }
    }
    if rows == 1 && kinds[1] == Kind::Dct {
        // One row: each column is its first number alone.
        let (first, rest) = block.split_at_mut(n0);
        for slot in first.iter_mut() {
            *slot = alone(*slot, round);
        }
        for row in rest.chunks_exact_mut(n0) {
            row.copy_from_slice(first);
        }
        return;
    }
    // As many columns at once as a number has lanes.
    for j in (0..n0).step_by(N::LANES) {
        let wide = N::LANES.min(n0 - j);
        let old: [N; 32] = std::array::from_fn(|i| {
            let from = block.get(i * n0 + j..).unwrap_or_default();
            N::load(has, from.get(..wide).unwrap_or_default())
        });
        pass::<N>(
            has,
            (n, kinds[1], round),
            |i| old.get(i).copied().unwrap_or(N::splat(has, 0)),
            |i, v| {
                let to = block.get_mut(i * n0 + j..).unwrap_or_default();
                v.store(to.get_mut(..wide).unwrap_or_default());
            },
        );
    }
}

#[cfg(test)]
mod tests;
