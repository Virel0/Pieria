//! Sixteen lanes of a byte each, for the loop filter of samples of 8 bits, and the plain
//! arrays that are their twin.

use super::Lanes;

/// Sixteen bytes, one for each place along an edge.
pub(crate) trait Bytes: Copy {
    /// What says the processor has the instructions.
    type Has: Copy;
    /// Eight of the lanes as numbers of 16 bits.
    type Half: Lanes<Has = Self::Has>;
    fn splat(has: Self::Has, v: u8) -> Self;
    fn load(has: Self::Has, from: &[u8; 16]) -> Self;
    fn store(self, to: &mut [u8; 16]);
    /// `low` in the first eight lanes and `high` in the others.
    fn two(has: Self::Has, low: &[u8; 8], high: &[u8; 8]) -> Self;
    /// Writes the first eight lanes to `low` and the others to `high`.
    fn store_two(self, low: &mut [u8; 8], high: &mut [u8; 8]);
    /// The lanes four at a time.
    fn fours(self) -> [[u8; 4]; 4];
    /// The lanes of the two by turns: those of their first halves, then of their second.
    fn mixed(self, other: Self) -> [Self; 2];
    /// How far apart the two are.
    fn apart(self, other: Self) -> Self;
    /// The larger of the two.
    fn most(self, other: Self) -> Self;
    /// By how much it is more than `other`, 0 where it isn't.
    fn over(self, other: Self) -> Self;
    /// All ones where it is 0, and 0 elsewhere.
    fn none(self) -> Self;
    /// The sum, 255 at most.
    fn plus_capped(self, other: Self) -> Self;
    /// Half of it, rounded down.
    fn halved(self) -> Self;
    fn and(self, other: Self) -> Self;
    /// The bits `mask` hasn't.
    fn without(self, mask: Self) -> Self;
    fn or(self, other: Self) -> Self;
    /// Each bit that is in one of the two only.
    fn differing(self, other: Self) -> Self;
    /// Itself where `mask` is all ones, `other` elsewhere.
    fn pick(self, mask: Self, other: Self) -> Self;
    /// Whether any lane isn't 0.
    fn any(self) -> bool;
    /// The sum of the two as numbers with a sign, held to -128 and 127.
    fn signed_plus(self, other: Self) -> Self;
    /// The difference of the two as numbers with a sign, held to -128 and 127.
    fn signed_minus(self, other: Self) -> Self;
    /// A number with a sign shifted right by 3, and by 1 after 1 is added (it fits).
    fn signed_eighth(self) -> Self;
    fn signed_half_up(self) -> Self;
    /// The low eight lanes and the high ones, each as a number of 16 bits.
    fn halves(self) -> [Self::Half; 2];
    /// The lanes of two halves, each of which fits a byte.
    fn joined(halves: [Self::Half; 2]) -> Self;
}

#[inline(always)]
fn zip(a: [u8; 16], b: [u8; 16], f: impl Fn(u8, u8) -> u8) -> [u8; 16] {
    let mut out = a;
    out.iter_mut().zip(b).for_each(|(o, b)| *o = f(*o, b));
    out
}

impl Bytes for [u8; 16] {
    type Has = ();
    type Half = [i16; 8];

    #[inline(always)]
    fn splat((): (), v: u8) -> Self {
        [v; 16]
    }

    #[inline(always)]
    fn load((): (), from: &[u8; 16]) -> Self {
        *from
    }

    #[inline(always)]
    fn store(self, to: &mut [u8; 16]) {
        *to = self;
    }

    #[inline(always)]
    fn two((): (), low: &[u8; 8], high: &[u8; 8]) -> Self {
        let mut both = [0; 16];
        both.iter_mut()
            .zip(low.iter().chain(high))
            .for_each(|(to, &v)| *to = v);
        both
    }

    #[inline(always)]
    fn store_two(self, low: &mut [u8; 8], high: &mut [u8; 8]) {
        let to = low.iter_mut().chain(high);
        to.zip(self).for_each(|(to, v)| *to = v);
    }

    #[inline(always)]
    fn fours(self) -> [[u8; 4]; 4] {
        let mut fours = [[0; 4]; 4];
        let from = self.as_chunks().0.iter();
        fours
            .iter_mut()
            .zip(from)
            .for_each(|(to, four)| *to = *four);
        fours
    }

    #[inline(always)]
    fn mixed(self, other: Self) -> [Self; 2] {
        let mut both = [[0; 16]; 2];
        let pairs = both.as_flattened_mut().as_chunks_mut::<2>().0;
        for (pair, (a, b)) in pairs.iter_mut().zip(self.into_iter().zip(other)) {
            *pair = [a, b];
        }
        both
    }

    #[inline(always)]
    fn apart(self, other: Self) -> Self {
        zip(self, other, u8::abs_diff)
    }

    #[inline(always)]
    fn most(self, other: Self) -> Self {
        zip(self, other, u8::max)
    }

    #[inline(always)]
    fn over(self, other: Self) -> Self {
        zip(self, other, u8::saturating_sub)
    }

    #[inline(always)]
    fn none(self) -> Self {
        self.map(|a| if a == 0 { 0xFF } else { 0 })
    }

    #[inline(always)]
    fn plus_capped(self, other: Self) -> Self {
        zip(self, other, u8::saturating_add)
    }

    #[inline(always)]
    fn halved(self) -> Self {
        self.map(|a| a >> 1)
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        zip(self, other, |a, b| a & b)
    }

    #[inline(always)]
    fn without(self, mask: Self) -> Self {
        zip(self, mask, |a, m| a & !m)
    }

    #[inline(always)]
    fn or(self, other: Self) -> Self {
        zip(self, other, |a, b| a | b)
    }

    #[inline(always)]
    fn differing(self, other: Self) -> Self {
        zip(self, other, |a, b| a ^ b)
    }

    #[inline(always)]
    fn pick(self, mask: Self, other: Self) -> Self {
        zip(
            zip(self, mask, |a, m| a & m),
            zip(other, mask, |a, m| a & !m),
            |a, b| a | b,
        )
    }

    #[inline(always)]
    fn any(self) -> bool {
        self.iter().any(|&a| a != 0)
    }

    #[inline(always)]
    fn signed_plus(self, other: Self) -> Self {
        zip(self, other, |a, b| (a as i8).saturating_add(b as i8) as u8)
    }

    #[inline(always)]
    fn signed_minus(self, other: Self) -> Self {
        zip(self, other, |a, b| (a as i8).saturating_sub(b as i8) as u8)
    }

    #[inline(always)]
    fn signed_eighth(self) -> Self {
        self.map(|a| (a as i8 >> 3) as u8)
    }

    #[inline(always)]
    fn signed_half_up(self) -> Self {
        self.map(|a| ((a as i8).wrapping_add(1) >> 1) as u8)
    }

    #[inline(always)]
    fn halves(self) -> [[i16; 8]; 2] {
        let [mut low, mut high] = [[0; 8]; 2];
        let to = low.iter_mut().chain(&mut high);
        to.zip(self).for_each(|(to, v)| *to = i16::from(v));
        [low, high]
    }

    #[inline(always)]
    fn joined([low, high]: [[i16; 8]; 2]) -> Self {
        let [low, high] = [low, high].map(|half| half.map(|v| v as u8));
        Self::two((), &low, &high)
    }
}
