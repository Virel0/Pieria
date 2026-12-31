//! Global motion: an S-picture's macroblocks predicted from a frame moved, turned or scaled as a
//! whole, as the movements of up to three of its corners say.

use pieria_core::Error;
use pieria_mpeg2::parts::Bits;

use crate::frame::Out;
use crate::headers::{Sequence, Sprite};
use crate::parse::Vector;
use crate::predict::{Style, Target, View};
use crate::rebuild::target;

/// Where a plane's samples come from in the frame before, in parts of a sample: `origin`, and
/// `across` and `down` more for each sample to the right and each line down, all shifted up by
/// `shift`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Map {
    origin: [i64; 2],
    across: [i64; 2],
    down: [i64; 2],
    shift: u32,
}

/// How a picture's reference frame is moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Warp {
    luma: Map,
    chroma: Map,
    /// A place counts 1 << `parts` parts of a sample.
    parts: u32,
    /// The picture's size, where the frame is only moved and not turned or scaled.
    moved: Option<[i64; 2]>,
}

/// Reads the movements of a picture's points.
pub(crate) fn read(
    b: &mut Bits<'_>,
    sprite: Sprite,
    sequence: &Sequence,
    at: u64,
) -> Result<Warp, Error> {
    let mut points = [[0; 2]; 3];
    for p in points.iter_mut().take(sprite.points as usize) {
        for v in p {
            *v = movement(b).filter(|_| b.bit()).ok_or(Error::Invalid {
                at,
                what: "an MPEG-4 Part 2 picture's global motion",
            })?;
        }
    }
    let size = [sequence.width, sequence.height].map(i64::from);
    Ok(warp(points, sprite, size))
}

/// Reads a point's movement along one axis, in half samples: its length in bits, then its bits, with
/// a first one of 0 for a negative one.
fn movement(b: &mut Bits<'_>) -> Option<i64> {
    let len = match b.read(2) {
        0 => return Some(0),
        1 => 1 + b.read(1),
        2 => 3 + b.read(1),
        _ => {
            let ones = (!(b.peek(16) << 16)).leading_zeros();
            if ones > 9 {
                return None;
            }
            b.skip(ones + 1);
            5 + ones
        }
    };
    let v = i64::from(b.read(len));
    Some(if v >> (len - 1) == 0 {
        v + 1 - (1 << len)
    } else {
        v
    })
}

/// The nearest whole number to `a` / `b`, halves going away from zero.
fn nearest(a: i64, b: i64) -> i64 {
    (2 * a.abs() + b) / (2 * b) * a.signum()
}

/// The map that the movements of a picture's corners give, the second's and third's counted from the
/// first's.
fn warp(points: [[i64; 2]; 3], sprite: Sprite, [width, height]: [i64; 2]) -> Warp {
    let parts = 1 + sprite.accuracy;
    let s = 1i64 << parts;
    let r = 16 / s;
    let [first, second, third] = points;
    let origin = first.map(|v| v * s / 2);
    if sprite.points < 2 {
        let straight = Map {
            origin,
            across: [s, 0],
            down: [0, s],
            shift: 0,
        };
        let chroma = Map {
            origin: origin.map(|v| (v >> 1) | (v & 1)),
            ..straight
        };
        return Warp {
            luma: straight,
            chroma,
            parts,
            moved: Some([width, height]),
        };
    }
    // How far the second and third corners move against the first, over powers of two of samples rather
    // than the picture's size, in sixteenths.
    let whole = [width, height].map(|v| 1i64 << (64 - (v.max(1) - 1).leading_zeros()));
    let turn = |size: i64, whole: i64, moved: [i64; 2]| {
        let mut out = [0; 2];
        for (o, (m, f)) in out.iter_mut().zip(moved.into_iter().zip(first)) {
            *o = nearest(8 * (size * f + whole * m), size.max(1)) - 8 * f;
        }
        out
    };
    let [w, h] = whole;
    let [tx, ty] = turn(width, w, second);
    let (across, down, unit) = if sprite.points == 2 {
        // Two corners turn and scale the frame alike both ways.
        ([16 * w + tx, ty], [-ty, 16 * w + tx], w)
    } else {
        let [ux, uy] = turn(height, h, third);
        let least = w.min(h);
        let (by_h, by_w) = (h / least, w / least);
        (
            [(16 * w + tx) * by_h, ty * by_h],
            [ux * by_w, (16 * h + uy) * by_w],
            w * by_h,
        )
    };
    let unit = unit * r;
    let mut luma = Map {
        origin: origin.map(|v| v * unit),
        across,
        down,
        shift: unit.ilog2(),
    };
    // A chroma sample lies half a luma sample further along both ways than the luma sample with
    // twice its place.
    let mut chroma = Map {
        origin: [0; 2],
        across: across.map(|v| 4 * v),
        down: down.map(|v| 4 * v),
        shift: luma.shift + 2,
    };
    for (c, (o, (a, d))) in chroma
        .origin
        .iter_mut()
        .zip(luma.origin.into_iter().zip(across.into_iter().zip(down)))
    {
        *c = 2 * o + a + d - s * unit;
    }
    for m in [&mut luma, &mut chroma] {
        // Places go to the nearest part, halves up.
        m.origin = m.origin.map(|v| v + (1 << m.shift >> 1));
    }
    Warp {
        luma,
        chroma,
        parts,
        moved: None,
    }
}

impl Map {
    /// Where the sample at (x, y) comes from.
    #[inline(always)]
    fn place(&self, x: i64, y: i64) -> [i64; 2] {
        let mut out = [0; 2];
        for (o, (f, (a, d))) in out.iter_mut().zip(
            self.origin
                .into_iter()
                .zip(self.across.into_iter().zip(self.down)),
        ) {
            *o = (f + a * x + d * y) >> self.shift;
        }
        out
    }

    /// Predicts the `N` by `N` block at (x, y) of `src`.
    fn block<const N: usize>(
        &self,
        src: &View<'_>,
        (x, y): (i64, i64),
        (parts, style): (u32, Style),
        t: &mut Target<'_>,
    ) {
        let one = 1i64 << parts;
        let round = (one * one / 2) as i32 - i32::from(style.down);
        let last = [src.width, src.height].map(|v| v as i64 - 1);
        let n = N as i64 - 1;
        // What the corners take is as far out as the block goes.
        let inside = [(0, 0), (n, 0), (0, n), (n, n)].iter().all(|(i, j)| {
            let place = self.place(x + i, y + j);
            place
                .iter()
                .zip(last)
                .all(|(p, l)| (0..l).contains(&(p >> parts)))
        });
        let mut lines = [[0u8; N]; N];
        for (line, j) in lines.iter_mut().zip(0..) {
            for (o, i) in line.iter_mut().zip(0..) {
                let [px, py] = self.place(x + i, y + j);
                let (fx, fy) = ((px & (one - 1)) as i32, (py & (one - 1)) as i32);
                let (px, py) = (px >> parts, py >> parts);
                let at = |x: i64, y: i64| {
                    let (x, y) = if inside {
                        (x, y)
                    } else {
                        (x.clamp(0, last[0]), y.clamp(0, last[1]))
                    };
                    let at = y as usize * src.stride + x as usize;
                    src.data.get(at).copied().map_or(128, i32::from)
                };
                let one = one as i32;
                let above = (one - fx) * at(px, py) + fx * at(px + 1, py);
                let below = (one - fx) * at(px, py + 1) + fx * at(px + 1, py + 1);
                *o = (((one - fy) * above + fy * below + round) >> (2 * parts)) as u8;
            }
        }
        t.put(&lines, style.average);
    }
}

impl Warp {
    /// The mean movement of the macroblock at (`col`, `row`), as the vector the macroblocks after it
    /// see, in half samples or quarters, within `range`.
    pub(crate) fn mean(&self, col: usize, row: usize, quarter: bool, range: u8) -> Vector {
        let (x, y) = (col as i64 * 16, row as i64 * 16);
        let mut sum = [0; 2];
        for (j, i) in (0..16).flat_map(|j| (0..16).map(move |i| (j, i))) {
            let place = self.luma.place(x + i, y + j);
            for (s, (p, from)) in sum.iter_mut().zip(place.into_iter().zip([x + i, y + j])) {
                *s += p - (from << self.parts);
            }
        }
        let most = 16i64 << range.max(1);
        let parts = 256 << (self.parts - 1);
        sum.map(|s| {
            let v = if quarter {
                nearest(2 * s, parts)
            } else {
                nearest(s, parts)
            };
            v.clamp(-most, most - 1) as i16
        })
    }

    /// Predicts the macroblock at (`col`, `row`) from `planes`, a frame's, into the one at column
    /// `to` of `out`.
    pub(crate) fn predict(
        &self,
        planes: &[View<'_>; 3],
        (col, row, to): (usize, usize, usize),
        style: Style,
        out: &mut Out<'_>,
    ) {
        let (x, y) = (col as i64 * 16, row as i64 * 16);
        let how = (self.parts, style);
        let mut t = target(out, 0, (to * 16, 0), 16, 1);
        let [luma, ..] = planes;
        let map = self.limited(self.luma, (x, y), 1);
        map.block::<16>(luma, (x, y), how, &mut t);
        for (plane, view) in planes.iter().enumerate().skip(1) {
            let mut t = target(out, plane, (to * 8, 0), 8, 1);
            let at = (x / 2, y / 2);
            let chroma = self.limited(self.chroma, at, 2);
            chroma.block::<8>(view, at, how, &mut t);
        }
    }

    /// `map` for the block at (x, y) of a plane with every `part`th sample. Where the frame is only
    /// moved, no block comes from more than a macroblock before the picture or from past its size as
    /// shown, which matters where that isn't whole macroblocks.
    fn limited(&self, map: Map, (x, y): (i64, i64), part: i64) -> Map {
        let Some(size) = self.moved else {
            return map;
        };
        let mut out = map;
        for (o, (size, at)) in out.origin.iter_mut().zip(size.into_iter().zip([x, y])) {
            let size = (size + part - 1) / part;
            let from = *o + (at << self.parts);
            let limited = from.clamp((-16 / part) << self.parts, size << self.parts);
            // At the far limit nothing is taken between samples; before it, what was still is.
            let between = if from < limited {
                from & ((1 << self.parts) - 1)
            } else {
                0
            };
            *o = limited + between - (at << self.parts);
        }
        out
    }
}
