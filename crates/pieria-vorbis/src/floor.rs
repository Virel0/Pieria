//! Floors (Vorbis I, 6 and 7): the spectral envelope each channel's residue is multiplied by.
//! Floor 1 is a piecewise line in a decibel scale; floor 0, which no current encoder writes, is
//! a line spectral pair filter's response.

use pieria_core::Error;

use crate::bits::{Bits, ilog};
use crate::codebook::Codebook;
use crate::floor0::Floor0;
use crate::setup::{invalid, short};

/// The most points a floor 1 may have (Vorbis I, 7.2.2).
pub(crate) const MAX_POINTS: usize = 65;

/// A floor, as the setup header describes it.
#[derive(Debug, Clone)]
pub(crate) enum Floor {
    /// Floor 0.
    Zero(Floor0),
    /// Floor 1.
    One(Floor1),
}

/// What decoding a channel's floor gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decoded {
    /// The channel has a floor; its values are held for the curve.
    Used,
    /// The channel is silent in this packet.
    Unused,
    /// The packet ended: every channel is silent (Vorbis I, 4.3.2).
    Ended,
}

/// Reads a floor's description from a setup header.
pub(crate) fn read_floor(b: &mut Bits<'_>, books: &[Codebook]) -> Result<Floor, Error> {
    match b.read(16).ok_or(short())? {
        0 => Ok(Floor::Zero(Floor0::read(b, books)?)),
        1 => Ok(Floor::One(Floor1::read(b, books)?)),
        _ => Err(invalid("a Vorbis floor type other than 0 and 1")),
    }
}

/// A floor 1 class: how many points each partition of the class codes, and the books it codes
/// them with.
#[derive(Debug, Clone)]
struct Class {
    dimensions: usize,
    subclass_bits: u32,
    masterbook: Option<usize>,
    /// The book of each subclass, or none for points left at 0.
    books: Vec<Option<usize>>,
}

/// Floor 1 (Vorbis I, 7.2.2).
#[derive(Debug, Clone)]
pub(crate) struct Floor1 {
    partition_classes: Vec<usize>,
    classes: Vec<Class>,
    multiplier: i32,
    /// Each point's position, in the order the packet codes them.
    xs: Vec<i32>,
    /// Each point's low and high neighbours, for the points after the first two.
    neighbours: Vec<(usize, usize)>,
    /// The points in order of position.
    sorted: Vec<usize>,
}

impl Floor1 {
    fn read(b: &mut Bits<'_>, books: &[Codebook]) -> Result<Self, Error> {
        let partitions = b.read(5).ok_or(short())? as usize;
        let mut partition_classes = Vec::with_capacity(partitions);
        for _ in 0..partitions {
            partition_classes.push(b.read(4).ok_or(short())? as usize);
        }
        let count = partition_classes.iter().max().map_or(0, |&m| m + 1);
        let book = |n: u32| -> Result<usize, Error> {
            let n = n as usize;
            if n >= books.len() {
                return Err(invalid("a Vorbis floor naming a codebook that isn't there"));
            }
            Ok(n)
        };
        let mut classes = Vec::with_capacity(count);
        for _ in 0..count {
            let dimensions = b.read(3).ok_or(short())? as usize + 1;
            let subclass_bits = b.read(2).ok_or(short())?;
            let masterbook = if subclass_bits > 0 {
                Some(book(b.read(8).ok_or(short())?)?)
            } else {
                None
            };
            let mut subclass_books = Vec::with_capacity(1 << subclass_bits);
            for _ in 0..1 << subclass_bits {
                let n = b.read(8).ok_or(short())?;
                subclass_books.push(n.checked_sub(1).map(book).transpose()?);
            }
            classes.push(Class {
                dimensions,
                subclass_bits,
                masterbook,
                books: subclass_books,
            });
        }
        let multiplier = b.read(2).ok_or(short())? as i32 + 1;
        let range_bits = b.read(4).ok_or(short())?;
        let mut xs = vec![0, 1 << range_bits];
        for &class in &partition_classes {
            let dimensions = classes.get(class).map_or(0, |c| c.dimensions);
            for _ in 0..dimensions {
                if xs.len() >= MAX_POINTS {
                    return Err(invalid("a Vorbis floor of more than 65 points"));
                }
                xs.push(b.read(range_bits).ok_or(short())? as i32);
            }
        }
        let mut sorted: Vec<usize> = (0..xs.len()).collect();
        sorted.sort_by_key(|&i| xs.get(i).copied().unwrap_or(0));
        let at = |i: usize| xs.get(i).copied().unwrap_or(0);
        if sorted
            .iter()
            .zip(sorted.iter().skip(1))
            .any(|(&a, &b)| at(a) == at(b))
        {
            return Err(invalid("a Vorbis floor with two points in one place"));
        }
        let neighbours = (2..xs.len()).map(|i| neighbours(&xs, i)).collect();
        Ok(Self {
            partition_classes,
            classes,
            multiplier,
            xs,
            neighbours,
            sorted,
        })
    }

    /// Reads a packet's points for a channel into `ys` (Vorbis I, 7.2.3).
    #[inline(always)]
    pub(crate) fn decode(
        &self,
        b: &mut Bits<'_>,
        books: &[Codebook],
        ys: &mut Vec<i32>,
    ) -> Decoded {
        ys.clear();
        let Some(nonzero) = b.flag() else {
            return Decoded::Ended;
        };
        if !nonzero {
            return Decoded::Unused;
        }
        let bits = ilog(self.range() as u32 - 1);
        for _ in 0..2 {
            let Some(y) = b.read(bits) else {
                return Decoded::Ended;
            };
            ys.push(y as i32);
        }
        for &class in &self.partition_classes {
            let Some(c) = self.classes.get(class) else {
                return Decoded::Ended;
            };
            let mut value = 0;
            if let Some(master) = c.masterbook.and_then(|m| books.get(m)) {
                let Some(v) = master.entry(b) else {
                    return Decoded::Ended;
                };
                value = v;
            }
            let mask = (1u32 << c.subclass_bits) - 1;
            for _ in 0..c.dimensions {
                let book = c.books.get((value & mask) as usize).copied().flatten();
                value >>= c.subclass_bits;
                let y = match book.and_then(|n| books.get(n)) {
                    Some(book) => match book.entry(b) {
                        Some(y) => y as i32,
                        None => return Decoded::Ended,
                    },
                    None => 0,
                };
                ys.push(y);
            }
        }
        Decoded::Used
    }

    fn range(&self) -> i32 {
        match self.multiplier {
            1 => 256,
            2 => 128,
            3 => 86,
            _ => 64,
        }
    }

    /// Multiplies `spectrum` by the curve through the points `ys` decoded (Vorbis I, 7.2.4),
    /// using the decibel table `db`.
    #[inline(always)]
    pub(crate) fn apply(&self, ys: &[i32], spectrum: &mut [f32], db: &[f32; 256]) {
        let mut final_y = [0i32; MAX_POINTS];
        let mut used = [false; MAX_POINTS];
        let range = self.range();
        for i in 0..ys.len().min(MAX_POINTS) {
            let y = ys.get(i).copied().unwrap_or(0);
            if i < 2 {
                if let (Some(f), Some(u)) = (final_y.get_mut(i), used.get_mut(i)) {
                    (*f, *u) = (y, true);
                }
                continue;
            }
            let (lo, hi) = self.neighbours.get(i - 2).copied().unwrap_or((0, 1));
            let x = |n: usize| self.xs.get(n).copied().unwrap_or(0);
            let fy = |n: usize| final_y.get(n).copied().unwrap_or(0);
            let predicted = render_point(x(lo), fy(lo), x(hi), fy(hi), x(i));
            let high_room = range - predicted;
            let low_room = predicted;
            let room = 2 * high_room.min(low_room);
            let value = if y == 0 {
                predicted
            } else {
                for n in [lo, hi, i] {
                    if let Some(u) = used.get_mut(n) {
                        *u = true;
                    }
                }
                if y >= room {
                    if high_room > low_room {
                        y - low_room + predicted
                    } else {
                        predicted - y + high_room - 1
                    }
                } else if y % 2 == 1 {
                    predicted - (y + 1) / 2
                } else {
                    predicted + y / 2
                }
            };
            if let Some(f) = final_y.get_mut(i) {
                *f = value;
            }
        }
        let n = spectrum.len() as i32;
        let (mut lx, mut ly) = (0, final_y[0] * self.multiplier);
        let (mut hx, mut hy) = (0, 0);
        for &i in self.sorted.iter().skip(1) {
            if !used.get(i).copied().unwrap_or(false) {
                continue;
            }
            hy = final_y.get(i).copied().unwrap_or(0) * self.multiplier;
            hx = self.xs.get(i).copied().unwrap_or(0);
            render_line(lx, ly, hx, hy, spectrum, db);
            (lx, ly) = (hx, hy);
        }
        if hx < n {
            render_line(hx, hy, n, hy, spectrum, db);
        }
    }
}

/// The low and high neighbours of point `i` (Vorbis I, 9.2.4 and 9.2.5): the points before it
/// nearest below and above it.
fn neighbours(xs: &[i32], i: usize) -> (usize, usize) {
    let x = xs.get(i).copied().unwrap_or(0);
    let before = xs.iter().take(i).enumerate();
    let low = before
        .clone()
        .filter(|&(_, &v)| v < x)
        .max_by_key(|&(_, &v)| v);
    let high = before.filter(|&(_, &v)| v > x).min_by_key(|&(_, &v)| v);
    (low.map_or(0, |(n, _)| n), high.map_or(1, |(n, _)| n))
}

/// The point at `x` on the line from (`x0`, `y0`) to (`x1`, `y1`), in whole numbers (Vorbis I,
/// 9.2.6).
fn render_point(x0: i32, y0: i32, x1: i32, y1: i32, x: i32) -> i32 {
    let dy = y1 - y0;
    let adx = (x1 - x0).max(1);
    let off = dy.abs() * (x - x0) / adx;
    if dy < 0 { y0 - off } else { y0 + off }
}

/// Multiplies `v` from `x0` up to `x1` by the decibel table at the line from (`x0`, `y0`) to
/// (`x1`, `y1`), in whole numbers (Vorbis I, 9.2.7); points past `v`'s end are left out.
///
/// The specification steps along the line carrying an error term, each point waiting on the
/// one before. The k-th point's state follows from k directly (the error is k times `ady`,
/// less whole `adx`s, each of which took a step of `sy` instead of `base`), so a long line is
/// cut into four runs whose first states are worked out that way, and the four are stepped side
/// by side: the same points, without the wait.
#[inline(always)]
fn render_line(x0: i32, y0: i32, x1: i32, y1: i32, v: &mut [f32], db: &[f32; 256]) {
    let dy = y1 - y0;
    let adx = x1 - x0;
    if adx <= 0 {
        return;
    }
    let base = dy / adx;
    let sy = if dy < 0 { base - 1 } else { base + 1 };
    let ady = dy.abs() - base.abs() * adx;
    let end = (x1.max(0) as usize).min(v.len());
    let start = x0.max(0) as usize;
    let Some(run) = v.get_mut(start..end) else {
        return;
    };
    let line = Line { adx, ady, base, sy };
    let q = run.len() / 4;
    if q < 8 {
        line.walk(run, (y0, 0), db);
        return;
    }
    // The state at point q, then at 2q and 3q by adding it on, so one division for the line.
    let t = q as i32 * ady;
    let (whole, part) = (t / adx, t % adx);
    let at_q = (q as i32 * base + whole * (sy - base), part);
    let next = |(y, e): (i32, i32)| {
        let (y, e) = (y + at_q.0, e + at_q.1);
        if e >= adx {
            (y + sy - base, e - adx)
        } else {
            (y, e)
        }
    };
    let s1 = next((y0, 0));
    let s2 = next(s1);
    let s3 = next(s2);
    let (a, rest) = run.split_at_mut(q);
    let (b, rest) = rest.split_at_mut(q);
    let (c, rest) = rest.split_at_mut(q);
    let (d, tail) = rest.split_at_mut(q);
    let mut s = [(y0, 0), s1, s2, s3];
    for (((pa, pb), pc), pd) in a.iter_mut().zip(b).zip(c).zip(d) {
        for (slot, state) in [pa, pb, pc, pd].into_iter().zip(s.iter_mut()) {
            *slot *= line.value(state.0, db);
            *state = line.step(*state);
        }
    }
    line.walk(tail, s[3], db);
}

/// A line's steps along x (Vorbis I, 9.2.7).
#[derive(Clone, Copy)]
struct Line {
    adx: i32,
    ady: i32,
    base: i32,
    sy: i32,
}

impl Line {
    /// The state `(y, error)` at the next point.
    #[inline(always)]
    fn step(self, (y, err): (i32, i32)) -> (i32, i32) {
        let err = err + self.ady;
        if err >= self.adx {
            (y + self.sy, err - self.adx)
        } else {
            (y + self.base, err)
        }
    }

    /// The table's value at `y`. Valid streams keep y within the table; a damaged one wraps
    /// around it rather than read past it.
    #[inline(always)]
    fn value(self, y: i32, db: &[f32; 256]) -> f32 {
        db.get((y & 0xFF) as usize).copied().unwrap_or(1.0)
    }

    /// Multiplies `run` by the line from state `state` on, one point after another.
    fn walk(self, run: &mut [f32], mut state: (i32, i32), db: &[f32; 256]) {
        for slot in run {
            *slot *= self.value(state.0, db);
            state = self.step(state);
        }
    }
}

/// Floor 1's decibel table (Vorbis I, 10.1): 256 steps of 140/256 dB up to 1. Its printed values
/// are these, worked out as the table's own maker did and rounded to the eight significant
/// figures printed, which then round to the nearest `f32` as the printed ones do.
pub(crate) fn db_table() -> [f32; 256] {
    let mut table = [0f32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let value = ((i as f64 - 255.0) * 0.546_875 * 0.115_129_25).exp();
        let printed = format!("{value:.7e}");
        *slot = printed.parse().unwrap_or(value as f32);
    }
    table
}

#[cfg(test)]
mod tests;
