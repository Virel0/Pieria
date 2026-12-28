//! The inverse transforms as the specification words them (8.7.1): butterflies over an
//! array `T`, with the permutations before and after. The transforms the decoder runs are
//! checked against these.

use crate::tables::filters::COS64_LOOKUP;

/// `cos64( angle )`.
fn cos64(angle: i32) -> i64 {
    let angle2 = (angle & 127) as usize;
    let table = |i: usize| i64::from(COS64_LOOKUP.get(i).copied().unwrap_or(0));
    match angle2 {
        0..=32 => table(angle2),
        33..=64 => -table(64 - angle2),
        65..=96 => -table(angle2 - 64),
        _ => table(128 - angle2),
    }
}

/// `sin64( angle )`.
fn sin64(angle: i32) -> i64 {
    cos64(angle - 32)
}

/// `Round2( x, 14 )`.
fn round14(x: i64) -> i64 {
    (x + (1 << 13)) >> 14
}

/// `brev( numBits, x )`.
fn brev(bits: u32, x: usize) -> usize {
    (0..bits).fold(0, |t, i| t + (((x >> i) & 1) << (bits - 1 - i)))
}

/// The array `T`, and `S` beside it.
struct Arrays<'a> {
    t: &'a mut [i64],
    s: [i64; 16],
}

impl Arrays<'_> {
    fn get(&self, i: usize) -> i64 {
        self.t.get(i).copied().unwrap_or(0)
    }

    fn set(&mut self, i: usize, value: i64) {
        if let Some(slot) = self.t.get_mut(i) {
            *slot = value;
        }
    }

    /// `B( a, b, angle, flip )`.
    fn b(&mut self, a: usize, b: usize, angle: i32, flip: bool) {
        let x = self.get(a) * cos64(angle) - self.get(b) * sin64(angle);
        let y = self.get(a) * sin64(angle) + self.get(b) * cos64(angle);
        let (x, y) = (round14(x), round14(y));
        if flip {
            self.set(a, y);
            self.set(b, x);
        } else {
            self.set(a, x);
            self.set(b, y);
        }
    }

    /// `H( a, b, flip )`.
    fn h(&mut self, a: usize, b: usize, flip: bool) {
        let (a, b) = if flip { (b, a) } else { (a, b) };
        let (x, y) = (self.get(a), self.get(b));
        self.set(a, x + y);
        self.set(b, x - y);
    }

    /// `SB( a, b, angle, flip )`.
    fn sb(&mut self, a: usize, b: usize, angle: i32, flip: bool) {
        let x = self.get(a) * cos64(angle) - self.get(b) * sin64(angle);
        let y = self.get(a) * sin64(angle) + self.get(b) * cos64(angle);
        let (x, y) = if flip { (y, x) } else { (x, y) };
        if let Some(slot) = self.s.get_mut(a) {
            *slot = x;
        }
        if let Some(slot) = self.s.get_mut(b) {
            *slot = y;
        }
    }

    /// `SH( a, b )`.
    fn sh(&mut self, a: usize, b: usize) {
        let x = self.s.get(a).copied().unwrap_or(0);
        let y = self.s.get(b).copied().unwrap_or(0);
        self.set(a, round14(x + y));
        self.set(b, round14(x - y));
    }

    /// The inverse DCT process (8.7.1.3) on the first `1 << n` entries.
    fn dct(&mut self, n: usize) {
        let (n0, n1, n2, n3) = (
            1usize << n,
            1usize << (n - 1),
            1usize << (n - 2),
            (1usize << n) >> 3,
        );
        if n == 2 {
            self.b(0, 1, 16, true);
        } else {
            self.dct(n - 1);
        }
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

    /// The inverse ADST input array permutation process (8.7.1.4).
    fn adst_in(&mut self, n: usize) {
        let (n0, n1) = (1usize << n, 1usize << (n - 1));
        let copy = self.t.to_vec();
        let old = |i: usize| copy.get(i).copied().unwrap_or(0);
        for i in 0..n1 {
            self.set(2 * i, old(n0 - 1 - 2 * i));
            self.set(2 * i + 1, old(2 * i));
        }
    }

    /// The inverse ADST output array permutation process (8.7.1.5).
    fn adst_out(&mut self, n: usize) {
        let copy = self.t.to_vec();
        let old = |i: usize| copy.get(i).copied().unwrap_or(0);
        for i in 0..1usize << n {
            let bit = |k: usize| (i >> k) & 1;
            let from = if n == 4 {
                let (a, b, c, d) = (bit(3), bit(2), bit(1), bit(0));
                8 * (d ^ c) + 4 * (c ^ b) + 2 * (b ^ a) + a
            } else {
                let (a, b, c) = (bit(2), bit(1), bit(0));
                4 * (c ^ b) + 2 * (b ^ a) + a
            };
            self.set(i, old(from));
        }
    }

    /// The inverse ADST4 process (8.7.1.6).
    fn adst4(&mut self) {
        const SINPI: [i64; 4] = [5283, 9929, 13377, 15212];
        let t = [self.get(0), self.get(1), self.get(2), self.get(3)];
        let s0 = SINPI[0] * t[0];
        let s1 = SINPI[1] * t[0];
        let s2 = SINPI[2] * t[1];
        let s3 = SINPI[3] * t[2];
        let s4 = SINPI[0] * t[2];
        let s5 = SINPI[1] * t[3];
        let s6 = SINPI[3] * t[3];
        let s7 = SINPI[2] * (t[0] - t[2] + t[3]);
        let (x0, x1, x2, x3) = (s0 + s3 + s5, s1 - s4 - s6, s7, s2);
        self.set(0, round14(x0 + x3));
        self.set(1, round14(x1 + x3));
        self.set(2, round14(x2));
        self.set(3, round14(x0 + x1 - x3));
    }

    /// The inverse ADST8 process (8.7.1.7).
    fn adst8(&mut self) {
        self.adst_in(3);
        for i in 0..4 {
            self.sb(2 * i, 1 + 2 * i, 30 - 8 * i as i32, true);
        }
        for i in 0..4 {
            self.sh(i, 4 + i);
        }
        for i in 0..2 {
            self.sb(4 + 3 * i, 5 + i, 24 - 16 * i as i32, true);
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
            self.set(1 + 2 * i, -self.get(1 + 2 * i));
        }
    }

    /// The inverse ADST16 process (8.7.1.8).
    fn adst16(&mut self) {
        self.adst_in(4);
        for i in 0..8 {
            self.sb(2 * i, 1 + 2 * i, 31 - 4 * i as i32, true);
        }
        for i in 0..8 {
            self.sh(i, 8 + i);
        }
        for i in 0..4 {
            self.sb(8 + 2 * i, 9 + 2 * i, 28 - 16 * i as i32, true);
        }
        for i in 0..4 {
            self.sh(8 + i, 12 + i);
        }
        for i in 0..4 {
            self.h(i, 4 + i, false);
        }
        for i in 0..2 {
            for j in 0..2 {
                self.sb(4 + 8 * i + 3 * j, 5 + 8 * i + j, 24 - 16 * j as i32, true);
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
                self.set(1 + 12 * j + 2 * i, -self.get(1 + 12 * j + 2 * i));
            }
        }
    }
}

/// The inverse DCT of `t`, `1 << n` numbers, with its permutation (8.7.1.2, 8.7.1.3).
pub(crate) fn dct(t: &mut [i64], n: usize) {
    let copy = t.to_vec();
    for (i, slot) in t.iter_mut().enumerate() {
        *slot = copy.get(brev(n as u32, i)).copied().unwrap_or(0);
    }
    Arrays { t, s: [0; 16] }.dct(n);
}

/// The inverse ADST of `t`, `1 << n` numbers (8.7.1.9).
pub(crate) fn adst(t: &mut [i64], n: usize) {
    let mut arrays = Arrays { t, s: [0; 16] };
    match n {
        2 => arrays.adst4(),
        3 => arrays.adst8(),
        _ => arrays.adst16(),
    }
}

/// The inverse Walsh-Hadamard transform process (8.7.1.10) of four numbers.
pub(crate) fn wht(t: &mut [i64], shift: u32) {
    let [t0, t1, t2, t3] = t else {
        return;
    };
    let (mut a, mut c, mut d, mut b) = (*t0 >> shift, *t1 >> shift, *t2 >> shift, *t3 >> shift);
    a += c;
    d -= b;
    let e = (a - d) >> 1;
    b = e - b;
    c = e - c;
    a -= b;
    d += c;
    (*t0, *t1, *t2, *t3) = (a, b, c, d);
}

/// The 2D inverse transform (8.7.2) of the `1 << n` by `1 << n` numbers of `block`, row after
/// row, in place.
pub(crate) fn inverse(block: &mut [i32], n: usize, tx_type: u8, lossless: bool) {
    let n0 = 1usize << n;
    let mut t = vec![0i64; n0];
    let one = |t: &mut [i64], adst_here: bool, shift: u32| {
        if lossless {
            wht(t, shift);
        } else if adst_here {
            adst(t, n);
        } else {
            dct(t, n);
        }
    };
    for row in block.chunks_exact_mut(n0) {
        for (t, &v) in t.iter_mut().zip(row.iter()) {
            *t = i64::from(v);
        }
        one(&mut t, tx_type & 2 != 0, 2);
        for (v, &t) in row.iter_mut().zip(&t) {
            *v = t as i32;
        }
    }
    let round = if lossless { 0 } else { (n as u32 + 2).min(6) };
    for j in 0..n0 {
        for (t, v) in t.iter_mut().zip(block.iter().skip(j).step_by(n0)) {
            *t = i64::from(*v);
        }
        one(&mut t, tx_type & 1 != 0, 0);
        for (v, &t) in block.iter_mut().skip(j).step_by(n0).zip(&t) {
            *v = if round == 0 {
                t as i32
            } else {
                ((t + (1 << (round - 1))) >> round) as i32
            };
        }
    }
}
