//! The transform's steps on eight rows or columns at once, where every value is held to 16
//! bits: both passes at 8 bits, and the columns at 10.
//!
//! An array of these takes half the room of [`super::Wide`]'s, and a product of two 16-bit
//! values is a multiplication x86-64 has from its first processors on, where the one of
//! 32 bits is several. The results and verdicts are the same: `H`'s clamp to 16 bits is the
//! saturation of 16-bit sums, `B` works out its two products and their sum in 32 bits (17
//! bits times 13, twice) and checks what it stores, and a value that doesn't fit is only
//! ever stored after the range is reported broken. The ADST's last step changes signs, which
//! -32,768 doesn't survive in 16 bits: it is left to [`Narrow::rows`], in 32.

use super::super::{Steps, cos128, iadst_steps, idct_steps, sin128};
use super::{LANES as FOUR, Wide};

/// How many rows or columns go through the transform at once.
pub(super) const LANES: usize = 8;

/// One value of the working array for each lane.
type Lane = [i16; LANES];

/// The working array `T` of [`LANES`] rows or columns, each value held to 16 bits.
pub(super) struct Narrow {
    /// `T[ i ]` of each lane.
    pub(super) t: [Lane; 32],
    /// Every value a rotation made, as a number without a sign with 2^15 added, joined by
    /// OR for each lane: 2^16 or more in the lanes where one broke the range 7.13.2
    /// requires, which is 16 bits with a sign.
    bad: [u32; LANES],
    /// The values still to be negated.
    negated: [bool; 32],
}

/// The steps of [`Narrow::inverse`], for each of the functions that are compiled of them.
macro_rules! steps {
    ($lanes:ident, $n:ident, $adst:ident) => {{
        for step in program($n, $adst) {
            match *step {
                Step::B(a, bb, cos, sin, flip) => {
                    $lanes.rotate((usize::from(a), usize::from(bb)), cos, sin, flip);
                }
                Step::H(a, bb) => $lanes.h(usize::from(a), usize::from(bb), false),
                Step::Permute(count, ref from) => {
                    $lanes.permute(usize::from(count), |i| {
                        from.get(i).map_or(0, |&f| usize::from(f))
                    });
                }
                Step::Negate(i) => $lanes.negate(usize::from(i)),
                Step::Adst4 => $lanes.adst4(),
            }
        }
        $lanes.bad.iter().all(|&b| b >> 16 == 0)
    }};
}

impl Narrow {
    /// An array of zeros.
    pub(super) fn new() -> Self {
        Self {
            t: [[0; LANES]; 32],
            bad: [0; LANES],
            negated: [false; 32],
        }
    }

    /// The 1D inverse transform of every lane, `1 << n` points: ADST if `adst`, else DCT.
    /// Gives whether every value stayed in the range 7.13.2 requires. The transform's
    /// steps are gone through as a list made once ([`program`]): each with its places and
    /// its cosines worked out, where the steps themselves work them out as they go.
    pub(super) fn inverse(&mut self, n: u32, adst: bool) -> bool {
        steps!(self, n, adst)
    }

    /// [`Narrow::inverse`] compiled for AVX2, where the products of a rotation's eight
    /// lanes fill one register: the same steps on the same values.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    pub(super) fn inverse_widely(&mut self, n: u32, adst: bool) -> bool {
        steps!(self, n, adst)
    }

    /// `B( a, b, angle, flip )` with the angle's cosine and sine.
    #[inline(always)]
    fn rotate(&mut self, (a, bb): (usize, usize), cos: i16, sin: i16, flip: bool) {
        let (ta, tb) = self.pair(a, bb);
        let (mut x, mut y) = ([0; LANES], [0; LANES]);
        let lanes = x.iter_mut().zip(&mut y).zip(ta.iter().zip(&tb));
        for (((x, y), (&ta, &tb)), bad) in lanes.zip(&mut self.bad) {
            let times = |v: i16, by: i16| i32::from(v) * i32::from(by);
            let rotated = (times(ta, cos) - times(tb, sin) + (1 << 11)) >> 12;
            let other = (times(ta, sin) + times(tb, cos) + (1 << 11)) >> 12;
            *x = rotated as i16;
            *y = other as i16;
            *bad |= (rotated as u32).wrapping_add(1 << 15) | (other as u32).wrapping_add(1 << 15);
        }
        let (a, bb) = if flip { (bb, a) } else { (a, bb) };
        self.store(a, bb, x, y);
    }

    /// `T[ i ]` of every lane, in 32 bits, for `i` from 0 on.
    pub(super) fn rows(&self) -> impl Iterator<Item = [i32; LANES]> {
        self.t.iter().zip(&self.negated).map(|(t, &negated)| {
            let sign = -i32::from(negated);
            t.map(|v| (i32::from(v) ^ sign) - sign)
        })
    }

    /// `T[ a ]` and `T[ b ]` of every lane.
    #[inline(always)]
    fn pair(&self, a: usize, bb: usize) -> (Lane, Lane) {
        // A place is under 32, which keeping its low bits tells the compiler.
        let at = |i: usize| self.t.get(i & 31).copied().unwrap_or([0; LANES]);
        (at(a), at(bb))
    }

    /// Stores `x` as `T[ a ]` and `y` as `T[ b ]`.
    #[inline(always)]
    fn store(&mut self, a: usize, bb: usize, x: Lane, y: Lane) {
        if let Some(t) = self.t.get_mut(a & 31) {
            *t = x;
        }
        if let Some(t) = self.t.get_mut(bb & 31) {
            *t = y;
        }
    }
}

impl Steps for Narrow {
    fn permute(&mut self, count: usize, from: impl Fn(usize) -> usize) {
        let copy = self.t;
        for (i, t) in self.t.iter_mut().enumerate().take(count) {
            *t = copy.get(from(i)).copied().unwrap_or([0; LANES]);
        }
    }

    #[inline(always)]
    fn b(&mut self, a: usize, bb: usize, angle: i32, flip: bool) {
        let (cos, sin) = (cos128(angle) as i16, sin128(angle) as i16);
        self.rotate((a, bb), cos, sin, flip);
    }

    #[inline(always)]
    fn h(&mut self, a: usize, bb: usize, flip: bool) {
        let (a, bb) = if flip { (bb, a) } else { (a, bb) };
        let (ta, tb) = self.pair(a, bb);
        let (mut x, mut y) = ([0; LANES], [0; LANES]);
        for ((x, y), (&ta, &tb)) in x.iter_mut().zip(&mut y).zip(ta.iter().zip(&tb)) {
            *x = ta.saturating_add(tb);
            *y = ta.saturating_sub(tb);
        }
        self.store(a, bb, x, y);
    }

    /// No step reads a value after this one.
    fn negate(&mut self, i: usize) {
        if let Some(negated) = self.negated.get_mut(i) {
            *negated = !*negated;
        }
    }

    /// Four lanes at a time in 32 bits, which its sums need.
    fn adst4(&mut self) {
        for from in (0..LANES).step_by(FOUR) {
            let mut wide = Wide::new(16);
            for (into, t) in wide.t.iter_mut().zip(&self.t).take(4) {
                for (d, &v) in into.iter_mut().zip(t.iter().skip(from)) {
                    *d = i32::from(v);
                }
            }
            wide.adst4();
            for (t, out) in self.t.iter_mut().zip(&wide.t).take(4) {
                for (d, &v) in t.iter_mut().skip(from).zip(out) {
                    *d = v as i16;
                }
            }
            for (d, &bad) in self.bad.iter_mut().skip(from).zip(&wide.bad) {
                *d |= u32::from(bad != 0) << 16;
            }
        }
    }
}

/// A step of a transform with its places and numbers worked out.
#[derive(Debug, Clone)]
enum Step {
    /// A rotation of two places by a cosine and a sine, the results changing places if
    /// the last is set.
    B(u8, u8, i16, i16, bool),
    /// The sum of two places into the first and their difference into the second.
    H(u8, u8),
    /// The first places take the values of those listed.
    Permute(u8, [u8; 32]),
    /// A place changes its sign.
    Negate(u8),
    /// The inverse ADST4.
    Adst4,
}

/// The steps a transform lists, written down as it lists them.
#[derive(Default)]
struct Written(Vec<Step>);

impl Steps for Written {
    fn permute(&mut self, count: usize, from: impl Fn(usize) -> usize) {
        let places = std::array::from_fn(|i| if i < count { from(i) as u8 } else { i as u8 });
        self.0.push(Step::Permute(count as u8, places));
    }

    fn b(&mut self, a: usize, bb: usize, angle: i32, flip: bool) {
        let (cos, sin) = (cos128(angle) as i16, sin128(angle) as i16);
        self.0.push(Step::B(a as u8, bb as u8, cos, sin, flip));
    }

    fn h(&mut self, a: usize, bb: usize, flip: bool) {
        let (a, bb) = if flip { (bb, a) } else { (a, bb) };
        self.0.push(Step::H(a as u8, bb as u8));
    }

    fn negate(&mut self, i: usize) {
        self.0.push(Step::Negate(i as u8));
    }

    fn adst4(&mut self) {
        self.0.push(Step::Adst4);
    }
}

/// The steps of the `1 << n`-point inverse transform, ADST if `adst`, made once.
fn program(n: u32, adst: bool) -> &'static [Step] {
    static PROGRAMS: std::sync::LazyLock<[[Vec<Step>; 2]; 4]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|size| {
            std::array::from_fn(|adst| {
                let (mut written, n) = (Written::default(), size as u32 + 2);
                match adst == 1 {
                    true => iadst_steps(&mut written, n),
                    false => idct_steps(&mut written, n),
                }
                written.0
            })
        })
    });
    let of = PROGRAMS.get((n as usize).saturating_sub(2).min(3));
    of.and_then(|of| of.get(usize::from(adst)))
        .map_or(&[], Vec::as_slice)
}
