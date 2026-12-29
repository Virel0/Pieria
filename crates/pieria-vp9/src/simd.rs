//! Vector instructions (`docs/decisions/simd.md`): the lanes the loop filter and the
//! transforms are written over, as NEON and SSE4.1 registers, each beside the plain arrays
//! that are its twin. The kernels themselves are written once, over [`Lanes`] or
//! [`Num`](crate::transform::num::Num), and run on whichever the processor has.
//!
//! The functions of the traits can't ask for the instructions themselves, so each calls an
//! intrinsic in an `unsafe` block. That is sound because every value of a vector type holds
//! what only asking the processor makes (`Neon`, `Sse41`).

#[cfg(target_arch = "aarch64")]
pub(crate) mod aarch64;
pub(crate) mod bytes;
pub(crate) mod stream;
pub(crate) mod window;
#[cfg(target_arch = "x86_64")]
pub(crate) mod x86;

use crate::inter::taps::{self, Block};
use crate::transform::num::Num;

/// Eight numbers of 16 bits, one for each line across an edge or each column of a block.
pub(crate) trait Lanes: Copy {
    /// What says the processor has the instructions.
    type Has: Copy;
    /// Sixteen lanes of a byte with the same instructions.
    type Sixteen: bytes::Bytes<Has = Self::Has, Half = Self>;
    /// `v` in every lane.
    fn splat(has: Self::Has, v: i16) -> Self;
    /// The sums, wrapping.
    fn plus(self, other: Self) -> Self;
    /// The differences, wrapping.
    fn minus(self, other: Self) -> Self;
    /// How far apart each two are, as signed numbers no more than 32,767 apart.
    fn apart(self, other: Self) -> Self;
    /// The larger of each two, as signed numbers.
    fn larger(self, other: Self) -> Self;
    /// The smaller of each two, as signed numbers.
    fn smaller(self, other: Self) -> Self;
    /// Each shifted right by `n`, keeping its sign.
    fn shr(self, n: u32) -> Self;
    /// Each shifted right by `n` as an unsigned number.
    fn shr_unsigned(self, n: u32) -> Self;
    /// All ones where a number is above the other's, as signed numbers.
    fn above(self, other: Self) -> Self;
    /// The bits both have.
    fn and(self, other: Self) -> Self;
    /// The bits either has.
    fn or(self, other: Self) -> Self;
    /// `self` where `mask` is all ones, `other` where it is 0.
    fn pick(self, mask: Self, other: Self) -> Self;
    /// Whether any lane has a bit.
    fn any(self) -> bool;
    /// Whether every lane is all ones.
    fn all(self) -> bool;
    /// Eight bytes, widened.
    fn from_bytes(has: Self::Has, from: &[u8; 8]) -> Self;
    /// Eight numbers.
    fn from_words(has: Self::Has, from: &[u16; 8]) -> Self;
    /// The low byte of each lane.
    fn bytes(self) -> [u8; 8];
    /// The lanes.
    fn words(self) -> [u16; 8];
    /// Eight rows of eight turned into the eight columns.
    fn turned(rows: [Self; 8]) -> [Self; 8];
    /// Does `job` on these lanes in a function compiled for their instructions: for a part of
    /// a longer job that is called from many places, which the compiler would otherwise keep
    /// as a function without them, every instruction in it a call.
    fn within<J: Job>(has: Self::Has, job: J);
}

/// The twin: arrays of eight.
impl Lanes for [i16; 8] {
    type Has = ();
    type Sixteen = [u8; 16];

    #[inline(always)]
    fn splat((): (), v: i16) -> Self {
        [v; 8]
    }

    #[inline(always)]
    fn plus(self, other: Self) -> Self {
        zip(self, other, i16::wrapping_add)
    }

    #[inline(always)]
    fn minus(self, other: Self) -> Self {
        zip(self, other, i16::wrapping_sub)
    }

    #[inline(always)]
    fn apart(self, other: Self) -> Self {
        zip(self, other, |a, b| a.wrapping_sub(b).wrapping_abs())
    }

    #[inline(always)]
    fn larger(self, other: Self) -> Self {
        zip(self, other, i16::max)
    }

    #[inline(always)]
    fn smaller(self, other: Self) -> Self {
        zip(self, other, i16::min)
    }

    #[inline(always)]
    fn shr(self, n: u32) -> Self {
        self.map(|a| a >> n)
    }

    #[inline(always)]
    fn shr_unsigned(self, n: u32) -> Self {
        self.map(|a| ((a as u16) >> n) as i16)
    }

    #[inline(always)]
    fn above(self, other: Self) -> Self {
        zip(self, other, |a, b| -i16::from(a > b))
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        zip(self, other, |a, b| a & b)
    }

    #[inline(always)]
    fn or(self, other: Self) -> Self {
        zip(self, other, |a, b| a | b)
    }

    #[inline(always)]
    fn pick(self, mask: Self, other: Self) -> Self {
        let mut out = other;
        for ((o, a), m) in out.iter_mut().zip(self).zip(mask) {
            *o = (a & m) | (*o & !m);
        }
        out
    }

    #[inline(always)]
    fn any(self) -> bool {
        self.iter().fold(0, |all, &a| all | a) != 0
    }

    #[inline(always)]
    fn all(self) -> bool {
        self.iter().fold(-1, |all, &a| all & a) == -1
    }

    #[inline(always)]
    fn from_bytes((): (), from: &[u8; 8]) -> Self {
        from.map(i16::from)
    }

    #[inline(always)]
    fn from_words((): (), from: &[u16; 8]) -> Self {
        from.map(|a| a as i16)
    }

    #[inline(always)]
    fn bytes(self) -> [u8; 8] {
        self.map(|a| a as u8)
    }

    #[inline(always)]
    fn words(self) -> [u16; 8] {
        self.map(|a| a as u16)
    }

    #[inline(always)]
    fn turned(rows: [Self; 8]) -> [Self; 8] {
        let mut columns = [[0; 8]; 8];
        for (j, column) in columns.iter_mut().enumerate() {
            for (slot, row) in column.iter_mut().zip(&rows) {
                *slot = row.get(j).copied().unwrap_or(0);
            }
        }
        columns
    }

    #[inline(always)]
    fn within<J: Job>((): (), job: J) {
        job.run::<Self>(());
    }
}

#[inline(always)]
fn zip(a: [i16; 8], b: [i16; 8], f: impl Fn(i16, i16) -> i16) -> [i16; 8] {
    let mut out = a;
    for (o, b) in out.iter_mut().zip(b) {
        *o = f(*o, b);
    }
    out
}

/// Work on lanes of whichever kind the processor has.
pub(crate) trait Job {
    /// Does the work on lanes of type `V`. To be inlined, so that it is compiled for the
    /// instructions they use.
    fn run<V: Lanes>(self, has: V::Has);
}

/// Runs `job` on vector registers if the processor has them, on arrays otherwise.
pub(crate) fn run<J: Job>(job: J) {
    #[cfg(target_arch = "x86_64")]
    if let Some(has) = x86::Sse41::ask() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { x86::run(job, has) };
    }
    #[cfg(target_arch = "aarch64")]
    if let Some(has) = aarch64::Neon::ask() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { aarch64::run(job, has) };
    }
    twin(job);
}

/// [`run`] in plain Rust.
pub(crate) fn twin<J: Job>(job: J) {
    job.run::<[i16; 8]>(());
}

/// Work on numbers of whichever kind the processor has.
pub(crate) trait Work {
    /// Does the work on numbers of type `N`. To be inlined, so that it is compiled for the
    /// instructions they use.
    fn run<N: Num>(self, has: N::Has);
}

/// Runs `work`, for the tests, on registers of eight numbers if the processor has them, on arrays
/// otherwise.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn work<W: Work>(work: W) {
    #[cfg(target_arch = "x86_64")]
    if let Some(has) = x86::Sse41::ask() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { x86::work(work, has) };
    }
    #[cfg(target_arch = "aarch64")]
    if let Some(has) = aarch64::Neon::ask() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { aarch64::work(work, has) };
    }
    work_twin(work);
}

/// [`work`] in plain Rust.
#[cfg(any(test, feature = "twins"))]
pub(crate) fn work_twin<W: Work>(work: W) {
    work.run::<[i16; 8]>(());
}

/// Work on lanes that are numbers of the transforms too.
pub(crate) trait Both {
    /// Does the work on lanes of type `V`. To be inlined, so that it is compiled for the
    /// instructions they use.
    fn run<V>(self, has: <V as Lanes>::Has)
    where
        V: Lanes + Num<Has = <V as Lanes>::Has>;
}

/// Runs `work` on vector registers if the processor has them, on arrays otherwise.
pub(crate) fn both<B: Both>(work: B) {
    #[cfg(target_arch = "x86_64")]
    if let Some(has) = x86::Sse41::ask() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { x86::both(work, has) };
    }
    #[cfg(target_arch = "aarch64")]
    if let Some(has) = aarch64::Neon::ask() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { aarch64::both(work, has) };
    }
    both_twin(work);
}

/// [`both`] in plain Rust.
pub(crate) fn both_twin<B: Both>(work: B) {
    work.run::<[i16; 8]>(());
}

/// The interpolation filters' sums for a block of samples of 8 bits
/// ([`crate::inter::taps`]), sixteen places at once where the processor has the
/// instructions.
#[inline]
pub(crate) fn eight_tap(block: Block<'_, u8>) {
    #[cfg(target_arch = "x86_64")]
    if let Some(has) = x86::Sse41::ask() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { x86::taps::run(block, has) };
    }
    #[cfg(target_arch = "aarch64")]
    if let Some(has) = aarch64::Neon::ask() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { aarch64::taps::run(block, has) };
    }
    taps::plain(block);
}

/// The interpolation filters' sums for a block of samples above 8 bits, of 15 bits at most,
/// held to `max` ([`crate::inter::taps`]), eight places at once where the processor has the
/// instructions.
#[inline]
pub(crate) fn eight_tap_wide(block: Block<'_, u16>, max: i32) {
    #[cfg(target_arch = "x86_64")]
    if let Some(has) = x86::Sse41::ask() {
        // SAFETY: the function needs SSE4.1, which the processor was just said to have.
        return unsafe { x86::taps::wide::run(block, max, has) };
    }
    #[cfg(target_arch = "aarch64")]
    if let Some(has) = aarch64::Neon::ask() {
        // SAFETY: the function needs NEON, which the processor was just said to have.
        return unsafe { aarch64::taps::wide::run(block, max, has) };
    }
    taps::by_rows(block, max);
}
