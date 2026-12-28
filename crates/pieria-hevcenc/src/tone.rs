//! Fades: how much a picture's brightness and contrast differ from those of the one it is
//! predicted from, which explicit weighted prediction (ITU-T H.265, 8.5.3.3.4.3) makes up for.
//!
//! A plane's weight and offset are those that give the one picture's samples the mean and the
//! deviation of the other's. They are taken for a fade where they bring the means of blocks
//! much nearer: a cut, or something large that moves, isn't mended by them.

use std::sync::Arc;

use crate::look::Half;
use crate::plane::{Plane, Source};
use crate::sample::Sample;

/// The mean difference of blocks' means, at 8 bits, that is no fade; and the share of it that
/// weights must leave less than.
const LEAST: f64 = 0.25;
const NEARER: f64 = 0.7;

/// The most chroma's weight may be: past it its offset can't be sent, which is against what the
/// weight makes of the middle grey.
const CHROMA: f64 = 3.9;

/// The deviation under which a plane is flat, and has no contrast to go by.
const FLAT: f64 = 0.5;

/// A plane's weight and offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Weight {
    /// The weight, in parts of 2 to the power `down`.
    pub(crate) by: i32,
    /// The binary point of the weight, 4 to 6.
    pub(crate) down: u32,
    /// The offset, at 8 bits.
    pub(crate) add: i32,
}

/// The mean and the deviation of a plane's samples, at 8 bits.
pub(crate) type Spread = [f64; 2];

/// That of `count` samples that add up to `sum`, their squares to `squares`.
pub(crate) fn spread(sum: u64, squares: u64, count: usize) -> Spread {
    let count = count.max(1) as f64;
    let mean = sum as f64 / count;
    [mean, (squares as f64 / count - mean * mean).max(0.0).sqrt()]
}

/// What a fade from a picture, or to it, is found by.
#[derive(Debug, Clone)]
pub(crate) struct Tone {
    half: Arc<Half>,
    chroma: [Spread; 2],
}

/// The contrast and the brightness that take `from` to `to`.
fn between([from, wide]: Spread, [to, wider]: Spread) -> [f64; 2] {
    let by = if wide < FLAT {
        1.0
    } else {
        (wider / wide).clamp(0.05, 7.0)
    };
    [by, to - by * from]
}

impl Tone {
    /// The tone of `source`, of `depth` bits, whose half size is `half`.
    pub(crate) fn new<T: Sample>(half: &Arc<Half>, source: &Source<T>, depth: u32) -> Self {
        let [_, cb, cr] = &source.planes;
        let of = |plane: &Plane<T>| {
            let (mut sum, mut squares) = (0u64, 0u64);
            for &v in &plane.data {
                let v: u32 = v.into();
                sum += u64::from(v);
                squares += u64::from(v * v);
            }
            let one = f64::from(1u32 << (depth - 8));
            spread(sum, squares, plane.data.len()).map(|v| v / one)
        };
        Self {
            half: Arc::clone(half),
            chroma: [of(cb), of(cr)],
        }
    }

    /// The weights that predict `self` from `from`, if it is a fade between them.
    pub(crate) fn weights(&self, from: &Self) -> Option<[Weight; 3]> {
        let luma = faded(&from.half, &self.half)?;
        let [[cb, cr], [to_cb, to_cr]] = [from.chroma, self.chroma];
        let chroma = [between(cb, to_cb), between(cr, to_cr)];
        // A weight is sent as what it is past one, in a byte.
        let down = |most: f64| match most {
            ..2.9 => 6,
            2.9..4.9 => 5,
            _ => 4,
        };
        // What brightens `from` by `by` and `add`, `by` being no more than `most`.
        let coded = |[by, add]: [f64; 2], from: Spread, down: u32, most: f64| {
            let one = f64::from(1u32 << down);
            let whole = (by.min(most) * one + 0.5).floor().clamp(1.0, one + 127.0);
            let add = add + (by - whole / one) * from[0];
            Weight {
                by: whole as i32,
                down,
                add: (add + 0.5).floor().clamp(-128.0, 127.0) as i32,
            }
        };
        let share = down(f64::max(chroma[0][0], chroma[1][0]).min(CHROMA));
        Some([
            coded(luma, from.half.spread, down(luma[0]), f64::MAX),
            coded(chroma[0], cb, share, CHROMA),
            coded(chroma[1], cr, share, CHROMA),
        ])
    }
}

/// The contrast and brightness that take `from` to `to`, if blocks' means come much nearer by them.
pub(crate) fn faded(from: &Half, to: &Half) -> Option<[f64; 2]> {
    let [by, add] = between(from.spread, to.spread);
    let (mut plain, mut weighted) = (0.0, 0.0);
    for (&a, &b) in from.means.iter().zip(&to.means) {
        let (a, b) = (f64::from(a) / 64.0, f64::from(b) / 64.0);
        plain += (b - a).abs();
        weighted += (b - by * a - add).abs();
    }
    let least = LEAST * from.means.len() as f64;
    (plain > least && weighted < NEARER * plain).then_some([by, add])
}

/// `plane` of `depth` bits as it would be without the fade of `weight`.
pub(crate) fn without<T: Sample>(plane: &Plane<T>, weight: Weight, depth: u32) -> Plane<T> {
    let most = (1i32 << depth) - 1;
    let add = weight.add << (depth - 8);
    let by = weight.by.max(1);
    let table: Vec<T> = (0..=most)
        .map(|v| {
            T::of(
                (((v - add) << weight.down) + by / 2)
                    .div_euclid(by)
                    .clamp(0, most),
            )
        })
        .collect();
    let data = plane.data.iter().map(|&v| {
        let v: u32 = v.into();
        table.get(v as usize).copied().unwrap_or_default()
    });
    Plane {
        data: data.collect(),
        stride: plane.stride,
    }
}

/// The samples of a block predicted from one picture, `from` at 14 bits, weighted (8-265).
pub(crate) fn weighted(from: &[i16], weight: Weight, depth: u32, out: &mut [u16]) {
    const MIDDLE: i16 = 1 << 13;
    let (down, most) = (weight.down + 14 - depth, (1i32 << depth) - 1);
    let (round, add) = (1 << (down - 1), weight.add << (depth - 8));
    for (o, &v) in out.iter_mut().zip(from) {
        let v = i32::from(v.wrapping_sub(MIDDLE)) + i32::from(MIDDLE);
        *o = (((v * weight.by + round) >> down) + add).clamp(0, most) as u16;
    }
}

#[cfg(test)]
mod tests;
