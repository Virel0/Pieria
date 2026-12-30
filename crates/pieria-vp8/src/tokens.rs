//! Macroblocks' coefficients (RFC 6386, 13), read from the partitions after the first and
//! multiplied by their quantizer steps (14.1).

use crate::boolean::{Bits, What};
use crate::header::{CoefProbs, Steps};
use crate::tables::{BANDS, CLASSES, ZIGZAG};
use crate::transform;

/// Which blocks around a macroblock had coefficients: of its luma, U and V along an edge, and of
/// the last second-order block.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Edge {
    y: [u8; 4],
    u: [u8; 2],
    v: [u8; 2],
    y2: u8,
}

impl Edge {
    /// Notes a macroblock without coefficients, which has a second-order block or not: one that
    /// hasn't leaves what is known of the last.
    fn clear(&mut self, second_order: bool) {
        *self = Self {
            y2: if second_order { 0 } else { self.y2 },
            ..Self::default()
        };
    }
}

/// A macroblock's coefficients, each block's a row after another.
#[derive(Debug, Clone, Default)]
pub(crate) struct Coefs {
    /// The luma's sixteen blocks, then U's four and V's.
    pub(crate) blocks: [[i16; 16]; 24],
    /// The first coefficients of the luma's blocks, where a second-order block held them.
    pub(crate) firsts: [i16; 16],
    /// Which blocks had coefficients of their own, and which more than the first: a bit for each.
    pub(crate) some: u32,
    pub(crate) more: u32,
}

/// The probabilities of one kind of block's tokens: three for each place of the block, by context, and
/// once more past its last.
type ByPlace = [[u8; 11]; 3 * 17];

/// The kinds of blocks, in the order of [`CoefProbs`]: luma whose first coefficients are in a
/// second-order block, that block, chroma, and luma with all its coefficients.
#[derive(Debug, Clone)]
pub(crate) struct Tables([ByPlace; 4]);

impl Tables {
    pub(crate) fn new(probs: &CoefProbs) -> Self {
        Self(std::array::from_fn(|kind| {
            std::array::from_fn(|i| {
                let band = BANDS.get(i / 3).copied().unwrap_or(7);
                let kind = probs.get(kind);
                let of = kind.and_then(|kind| kind.get(usize::from(band)));
                of.and_then(|of| of.get(i % 3))
                    .copied()
                    .unwrap_or([128; 11])
            })
        }))
    }
}

/// Reads the size of a coefficient larger than 1.
#[inline(always)]
fn large<B: Bits>(bits: &mut B, p: &[u8; 11]) -> i32 {
    if !bits.read(p[3]) {
        if !bits.read(p[4]) {
            return 2;
        }
        return 3 + i32::from(bits.read(p[5]));
    }
    let class = if !bits.read(p[6]) {
        usize::from(bits.read(p[7]))
    } else if !bits.read(p[8]) {
        2 + usize::from(bits.read(p[9]))
    } else {
        4 + usize::from(bits.read(p[10]))
    };
    let (least, probs) = CLASSES.get(class).copied().unwrap_or((0, &[]));
    let add = |v: i32, &p: &u8| 2 * v + i32::from(bits.read(p));
    least + probs.iter().fold(0, add)
}

/// Reads a block's coefficients from place `first` on into `out`, which holds zeros, each multiplied
/// by its step: how many places were read before its end.
#[inline(always)]
fn block<B: Bits>(
    bits: &mut B,
    probs: &ByPlace,
    (first, context): (usize, usize),
    steps: [i16; 2],
    out: &mut [i16; 16],
) -> usize {
    let at = |place: usize, context: usize| -> &[u8; 11] {
        const NONE: &[u8; 11] = &[128; 11];
        probs.get(place * 3 + context).unwrap_or(NONE)
    };
    let mut place = first;
    let mut p = at(place, context);
    bits.about(What::End);
    if !bits.read(p[0]) {
        return first;
    }
    loop {
        bits.about(What::Token);
        while !bits.read(p[1]) {
            // No block ends right after a 0, so that isn't asked.
            place += 1;
            if place >= 16 {
                return 16;
            }
            p = at(place, 0);
        }
        let (size, context) = if bits.read(p[2]) {
            (large(bits, p), 2)
        } else {
            (1, 1)
        };
        let value = if bits.flag() { -size } else { size };
        let to = usize::from(ZIGZAG.get(place).copied().unwrap_or(0));
        let step = if place == 0 { steps[0] } else { steps[1] };
        if let Some(slot) = out.get_mut(to) {
            // In 16 bits, as the specification says.
            *slot = (value * i32::from(step)) as i16;
        }
        place += 1;
        if place >= 16 {
            return 16;
        }
        p = at(place, context);
        bits.about(What::End);
        if !bits.read(p[0]) {
            return place;
        }
    }
}

/// Reads the blocks of a plane, `N` to a row, noting in `some` and `more` how much each has: a bit for
/// each block, the first's being `bit`.
#[inline(always)]
fn plane<B: Bits, const N: usize>(
    bits: &mut B,
    (probs, first, steps): (&ByPlace, usize, [i16; 2]),
    (above, left): (&mut [u8; N], &mut [u8; N]),
    blocks: &mut [[i16; 16]],
    (some, more, bit): (&mut u32, &mut u32, u32),
) {
    let mut bit = bit;
    for (row, left) in blocks.as_chunks_mut::<N>().0.iter_mut().zip(left) {
        for (out, above) in row.iter_mut().zip(above.iter_mut()) {
            let context = usize::from(*above + *left);
            let end = block(bits, probs, (first, context), steps, out);
            (*above, *left) = (u8::from(end > first), u8::from(end > first));
            *some |= if end > first { bit } else { 0 };
            *more |= if end > 1 { bit } else { 0 };
            bit <<= 1;
        }
    }
}

impl Coefs {
    /// Reads a macroblock's coefficients, with the blocks `above` it and to its `left`: whether any
    /// token but the ends of its blocks was there. The coefficients of the last macroblock are to be
    /// taken out before.
    pub(crate) fn read<B: Bits>(
        &mut self,
        bits: &mut B,
        tables: &Tables,
        (above, left): (&mut Edge, &mut Edge),
        steps: &Steps,
        second_order: bool,
    ) -> bool {
        // A copy the compiler can keep in registers.
        let mut local = bits.clone();
        let Tables([after, second, chroma, whole]) = tables;
        let (mut some, mut more) = (0, 0);
        let mut any = false;
        let mut luma = (whole, 0, steps.y);
        if second_order {
            let context = usize::from(above.y2 + left.y2);
            let mut y2 = [0; 16];
            let end = block(&mut local, second, (0, context), steps.y2, &mut y2);
            any = end > 0;
            (above.y2, left.y2) = (u8::from(any), u8::from(any));
            if end > 1 {
                self.firsts = transform::second_order(&y2);
            } else if any {
                // The first alone comes out the same everywhere.
                self.firsts = [y2[0].wrapping_add(3) >> 3; 16];
            }
            luma = (after, 1, steps.y);
        }
        let (y, uv) = self.blocks.split_at_mut(16);
        let (u, v) = uv.split_at_mut(4);
        let edges = (&mut above.y, &mut left.y);
        plane(&mut local, luma, edges, y, (&mut some, &mut more, 1));
        let chroma = (chroma, 0, steps.uv);
        let edges = (&mut above.u, &mut left.u);
        plane(
            &mut local,
            chroma,
            edges,
            u,
            (&mut some, &mut more, 1 << 16),
        );
        let edges = (&mut above.v, &mut left.v);
        plane(
            &mut local,
            chroma,
            edges,
            v,
            (&mut some, &mut more, 1 << 20),
        );
        *bits = local;
        (self.some, self.more) = (some, more);
        any | (some != 0)
    }

    /// Takes out the coefficients of the last macroblock: four blocks at a time, and only those that had
    /// some.
    pub(crate) fn clear(&mut self) {
        for (i, four) in self.blocks.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if self.some >> (4 * i) & 15 != 0 {
                *four = [[0; 16]; 4];
            }
        }
        self.firsts = [0; 16];
        self.some = 0;
    }

    /// Notes a macroblock without coefficients.
    pub(crate) fn skip((above, left): (&mut Edge, &mut Edge), second_order: bool) {
        above.clear(second_order);
        left.clear(second_order);
    }
}

#[cfg(test)]
mod tests;
