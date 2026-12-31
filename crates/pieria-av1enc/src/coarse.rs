//! Small copies of a reference frame's luma plane, each sample the mean of a square of 4 × 4
//! or 8 × 8, for the motion search to begin on: a superblock's vector is searched for among
//! every place in a range on the smaller one, and that of each quarter of it around the
//! result on the larger. The means leave out the fine texture that a search on every fourth
//! sample takes for a match where there is none, and 64 samples of a superblock are measured
//! at a place for its 4096.

use crate::frame::Mv;
use crate::plane::Plane;

/// A plane of means, 8 bits each.
#[derive(Debug, Clone, Default)]
struct Small {
    width: usize,
    height: usize,
    samples: Vec<u8>,
}

/// A reference frame's luma plane at a quarter and at an eighth of its size, and for a
/// frame of 8 bits at its own size with a sample in a byte.
#[derive(Debug, Clone, Default)]
pub(crate) struct Coarse {
    quarter: Small,
    eighth: Small,
    whole: Small,
}

/// A part of a luma plane with a sample in a byte: the samples from column `x0` of row
/// `y0` on, `stride` to a row.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bytes<'a> {
    /// The samples, by rows.
    pub(crate) samples: &'a [u8],
    /// How many a row holds.
    pub(crate) stride: usize,
    /// The first sample's column.
    pub(crate) x0: usize,
    /// Its row.
    pub(crate) y0: usize,
}

impl<'a> Bytes<'a> {
    /// The samples from column `x` of row `y` on, where the part holds `n` rows of `n`
    /// from there.
    pub(crate) fn from(&self, (x, y, n): (usize, usize, usize)) -> Option<&'a [u8]> {
        let (dx, dy) = (x.checked_sub(self.x0)?, y.checked_sub(self.y0)?);
        let first = dy * self.stride + dx;
        let last = first + n.checked_sub(1)? * self.stride + n;
        (dx + n <= self.stride && last <= self.samples.len())
            .then(|| self.samples.get(first..))
            .flatten()
    }
}

/// The samples of `plane` from column `x` of row `y`, `rows` rows of `width`, each in a
/// byte, in place of what `out` held: for a picture of 8 bits.
pub(crate) fn bytes_of(
    plane: &Plane,
    (x, y): (usize, usize),
    (width, rows): (usize, usize),
    out: &mut Vec<u8>,
) {
    out.clear();
    out.reserve(width * rows);
    for i in 0..rows {
        let row = plane.row(x, y + i, width);
        out.extend(row.iter().map(|&s| s.min(255) as u8));
        out.resize((i + 1) * width, 0);
    }
}

/// A block of means to look for, at most 16 × 16, by rows.
pub(crate) type Means = Vec<u8>;

impl Small {
    /// The sum of absolute differences between `block`, `n` × `n`, and the samples at `x`,
    /// `y`, which must hold it.
    fn sad(&self, block: &[u8], n: usize, x: usize, y: usize) -> u32 {
        let mut total = 0u32;
        for (i, row) in block.chunks(n).enumerate() {
            let from = (y + i) * self.width + x;
            let against = self.samples.get(from..from + n).unwrap_or(&[]);
            let line: u32 = row
                .iter()
                .zip(against)
                .map(|(&a, &b)| u32::from(a.abs_diff(b)))
                .sum();
            total += line;
        }
        total
    }

    /// The sums of absolute differences between `block`, 8 × 8, and the samples at each of
    /// the [`SIDE`] places from `x` on in row `y`, all of which the plane must hold: a
    /// sample of the block against a row of the places at each step, which the compiler
    /// makes of two registers.
    fn sads(&self, block: &[u8], x: usize, y: usize) -> Option<[u16; SIDE]> {
        if x + 8 + SIDE - 1 > self.width {
            return None;
        }
        let mut sums = [0u16; SIDE];
        for (i, row) in block.as_chunks::<8>().0.iter().enumerate().take(8) {
            let from = (y + i) * self.width + x;
            let against = self.samples.get(from..from + 8 + SIDE - 1)?;
            for (j, &b) in row.iter().enumerate() {
                let places = against.get(j..)?.first_chunk::<SIDE>()?;
                for (sum, &a) in sums.iter_mut().zip(places) {
                    *sum += u16::from(b.abs_diff(a));
                }
            }
        }
        Some(sums)
    }

    /// The place within `range` samples of `centre` where `block`, `n` × `n` and lying at
    /// `at`, has the least sum of absolute differences, as a vector from `at`; places past
    /// the plane are left out, and of equal sums the vector nearest `centre` wins.
    fn search(
        &self,
        block: &[u8],
        n: usize,
        at: (usize, usize),
        centre: (i32, i32),
        range: i32,
    ) -> (i32, i32) {
        let most = |size: usize| size.saturating_sub(n) as i32;
        let (max_x, max_y) = (most(self.width), most(self.height));
        let (ax, ay) = (at.0 as i32, at.1 as i32);
        let mut best = ((0, 0), u32::MAX);
        let first = ax + centre.0 - range;
        // A row of places all inside the plane is measured at once.
        let row = (n == 8 && block.len() == 64 && 2 * range < SIDE as i32)
            .then_some(first)
            .filter(|&first| first >= 0 && first + SIDE as i32 - 1 <= max_x);
        for dy in centre.1 - range..=centre.1 + range {
            let y = ay + dy;
            if y < 0 || y > max_y {
                continue;
            }
            let sums = row.and_then(|first| self.sads(block, first as usize, y as usize));
            for dx in centre.0 - range..=centre.0 + range {
                let x = ax + dx;
                if x < 0 || x > max_x {
                    continue;
                }
                let far = ((dx - centre.0).abs() + (dy - centre.1).abs()) as u32;
                let sad = match sums.and_then(|sums| sums.get((x - first) as usize).copied()) {
                    Some(sad) => u32::from(sad),
                    None => self.sad(block, n, x as usize, y as usize),
                };
                let cost = sad * 4 + far;
                if cost < best.1 {
                    best = ((dx, dy), cost);
                }
            }
        }
        best.0
    }
}

/// How many places beside each other are measured at once.
const SIDE: usize = 16;

/// The means of squares of `step` × `step` samples of the `size` × `size` block of `plane`
/// at `x`, `y`, scaled to 8 bits from `bit_depth`.
pub(crate) fn means(
    plane: &Plane,
    block: (usize, usize, usize),
    step: usize,
    bit_depth: u8,
) -> Means {
    match step {
        4 => means_by::<4>(plane, block, bit_depth),
        8 => means_by::<8>(plane, block, bit_depth),
        _ => Vec::new(),
    }
}

/// [`means`] of squares of `STEP` × `STEP` samples.
fn means_by<const STEP: usize>(
    plane: &Plane,
    (x, y, size): (usize, usize, usize),
    bit_depth: u8,
) -> Means {
    let n = size / STEP;
    let shift = (STEP * STEP).ilog2() + u32::from(bit_depth.saturating_sub(8));
    let mut sums = vec![0u32; n * n];
    for i in 0..size {
        let row = plane.row(x, y + i, size);
        let into = sums.chunks_mut(n).nth(i / STEP).unwrap_or(&mut []);
        for (sum, part) in into.iter_mut().zip(row.as_chunks::<STEP>().0) {
            *sum += part.iter().map(|&s| u32::from(s)).sum::<u32>();
        }
    }
    sums.into_iter()
        .map(|s| (s >> shift).min(255) as u8)
        .collect()
}

impl Coarse {
    /// The small copies of `plane`, a frame's luma at `bit_depth` extended to whole
    /// superblocks.
    pub(crate) fn of(plane: &Plane, bit_depth: u8) -> Self {
        let (width, height) = (plane.width() / 4, plane.rows() / 4);
        let shift = 4 + u32::from(bit_depth.saturating_sub(8));
        let mut quarter = Small {
            width,
            height,
            samples: Vec::with_capacity(width * height),
        };
        let mut sums = vec![0u32; width];
        for y in 0..height {
            sums.fill(0);
            for i in 0..4 {
                let row = plane.row(0, y * 4 + i, width * 4);
                for (sum, part) in sums.iter_mut().zip(row.chunks(4)) {
                    *sum += part.iter().map(|&s| u32::from(s)).sum::<u32>();
                }
            }
            let means = sums.iter().map(|&s| (s >> shift).min(255) as u8);
            quarter.samples.extend(means);
        }
        let (w8, h8) = (width / 2, height / 2);
        let mut eighth = Small {
            width: w8,
            height: h8,
            samples: Vec::with_capacity(w8 * h8),
        };
        for y in 0..h8 {
            let rows = quarter
                .samples
                .get(2 * y * width..(2 * y + 2) * width)
                .unwrap_or(&[]);
            let (top, bottom) = rows.split_at(rows.len() / 2);
            for (a, b) in top.chunks(2).zip(bottom.chunks(2)) {
                let sum: u32 = a.iter().chain(b).map(|&s| u32::from(s)).sum();
                eighth.samples.push((sum / 4) as u8);
            }
        }
        let mut whole = Small::default();
        if bit_depth == 8 {
            (whole.width, whole.height) = (plane.width(), plane.rows());
            bytes_of(
                plane,
                (0, 0),
                (whole.width, whole.height),
                &mut whole.samples,
            );
        }
        Self {
            quarter,
            eighth,
            whole,
        }
    }

    /// The plane with a sample in a byte, if it is one of 8 bits.
    pub(crate) fn bytes(&self) -> Option<Bytes<'_>> {
        (self.whole.width > 0).then_some(Bytes {
            samples: &self.whole.samples,
            stride: self.whole.width,
            x0: 0,
            y0: 0,
        })
    }

    /// A vector for the superblock of `source` at `x`, `y`: where its means lie in the
    /// smaller copy, at most `reach` of that copy's samples (8 of the frame's each) from
    /// where it is.
    pub(crate) fn superblock(
        &self,
        source: &Plane,
        (x, y): (usize, usize),
        bit_depth: u8,
        reach: i32,
    ) -> Mv {
        let block = means(source, (x, y, 64), 8, bit_depth);
        let (dx, dy) = self.eighth.search(&block, 8, (x / 8, y / 8), (0, 0), reach);
        [dy * 64, dx * 64]
    }

    /// A vector for each quarter of the superblock of `source` at `x`, `y`: the best of
    /// `starts` for it by its means in the larger copy, and around that by 2 of its samples
    /// (8 of the frame's).
    pub(crate) fn quarters(
        &self,
        source: &Plane,
        (x, y): (usize, usize),
        bit_depth: u8,
        starts: &[Mv],
    ) -> [Mv; 4] {
        let block = means(source, (x, y, 64), 4, bit_depth);
        let mut out = [[0, 0]; 4];
        for (k, mv) in out.iter_mut().enumerate() {
            let (ox, oy) = ((k % 2) * 8, (k / 2) * 8);
            let mut part = Vec::with_capacity(64);
            for row in block.chunks(16).skip(oy).take(8) {
                part.extend_from_slice(row.get(ox..ox + 8).unwrap_or(&[]));
            }
            let at = (x / 4 + ox, y / 4 + oy);
            let mut best = ((0, 0), u32::MAX);
            for start in starts {
                let centre = (start[1] >> 5, start[0] >> 5);
                let found = self.quarter.search(&part, 8, at, centre, 0);
                let (px, py) = (at.0 as i32 + found.0, at.1 as i32 + found.1);
                if (found != (0, 0) || centre == (0, 0)) && px >= 0 && py >= 0 {
                    let sad = self.quarter.sad(&part, 8, px as usize, py as usize);
                    if sad < best.1 {
                        best = (centre, sad);
                    }
                }
            }
            let (dx, dy) = self.quarter.search(&part, 8, at, best.0, 2);
            *mv = [dy * 32, dx * 32];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{Bytes, Coarse, SIDE, Small, bytes_of, means};
    use crate::plane::Plane;

    /// A plane of `width` × `rows` samples under `1 << depth` from a fixed seed.
    fn plane(width: usize, rows: usize, depth: u8) -> Plane {
        let mut p = Plane::new(width, rows, 0);
        let mut state = 7u32;
        for y in 0..rows {
            for x in 0..width {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                p.set(x, y, ((state >> 12) % (1 << depth)) as u16);
            }
        }
        p
    }

    #[test]
    fn a_row_of_places_at_once_finds_what_each_place_alone_does() {
        let p = plane(256, 128, 8);
        let coarse = Coarse::of(&p, 8);
        let small = &coarse.quarter;
        assert_eq!((small.width, small.height), (64, 32));
        // A block that lies in the copy itself, so that a best place is known, and one
        // that doesn't; near every edge and in the middle.
        let held: Vec<u8> = (0..8)
            .flat_map(|i| small.samples[(9 + i) * 64 + 20..][..8].to_vec())
            .collect();
        let other: Vec<u8> = (0..64).map(|i| (i * 37 % 251) as u8).collect();
        for block in [&held, &other] {
            for at in [(0, 0), (18, 7), (30, 12), (56, 24), (3, 20), (50, 2)] {
                for centre in [(0, 0), (2, 2), (-3, 1), (9, -9)] {
                    for range in [0, 2, 6, 7, 8] {
                        // Each place alone: the sums the search had before rows of them.
                        let mut best = ((0, 0), u32::MAX);
                        for dy in centre.1 - range..=centre.1 + range {
                            for dx in centre.0 - range..=centre.0 + range {
                                let (x, y) = (at.0 as i32 + dx, at.1 as i32 + dy);
                                if x < 0 || y < 0 || x > 56 || y > 24 {
                                    continue;
                                }
                                let far = ((dx - centre.0).abs() + (dy - centre.1).abs()) as u32;
                                let sad = small.sad(block, 8, x as usize, y as usize);
                                if sad * 4 + far < best.1 {
                                    best = ((dx, dy), sad * 4 + far);
                                }
                            }
                        }
                        let found = small.search(block, 8, at, centre, range);
                        assert_eq!(found, best.0, "{at:?} {centre:?} {range}");
                    }
                }
            }
        }
        assert_eq!(small.search(&held, 8, (18, 7), (0, 0), 6), (2, 2));
        // The sums of a row of places are each place's.
        let sums = small.sads(&other, 40, 3).unwrap();
        for (k, &sum) in sums.iter().enumerate() {
            assert_eq!(u32::from(sum), small.sad(&other, 8, 40 + k, 3));
        }
        assert!(small.sads(&other, 64 - 8 - SIDE + 2, 3).is_none());
        assert!(small.sads(&other, 0, 25).is_none());
        // The largest sums fit their 16 bits.
        let full = Small {
            width: 32,
            height: 8,
            samples: vec![255; 256],
        };
        assert_eq!(full.sads(&[0; 64], 0, 0), Some([255 * 64; SIDE]));
    }

    #[test]
    fn means_are_those_of_each_square_at_8_bits() {
        for depth in [8, 10] {
            let p = plane(128, 64, depth);
            for step in [4, 8] {
                let got = means(&p, (64, 0, 64), step, depth);
                let n = 64 / step;
                assert_eq!(got.len(), n * n);
                for (k, &mean) in got.iter().enumerate() {
                    let (bx, by) = (64 + k % n * step, k / n * step);
                    let sum: u32 = (0..step * step)
                        .map(|i| p.at(bx + i % step, by + i / step) as u32)
                        .sum();
                    let whole = sum / (step * step) as u32;
                    assert_eq!(u32::from(mean), whole >> (depth - 8), "{depth} {step} {k}");
                }
            }
            // The small copies are the same means, of the whole plane.
            let coarse = Coarse::of(&p, depth);
            let quarter = means(&p, (64, 0, 64), 4, depth);
            for (i, row) in quarter.chunks(16).enumerate() {
                assert_eq!(row, &coarse.quarter.samples[i * 32 + 16..][..16]);
            }
            assert_eq!(coarse.bytes().is_some(), depth == 8);
        }
    }

    #[test]
    fn bytes_are_the_samples_and_a_block_is_given_only_where_it_is_held() {
        let p = plane(128, 64, 8);
        let mut copy = vec![9; 3];
        bytes_of(&p, (64, 0), (64, 64), &mut copy);
        assert_eq!(copy.len(), 64 * 64);
        for (i, &b) in copy.iter().enumerate() {
            assert_eq!(i32::from(b), p.at(64 + i % 64, i / 64));
        }
        let bytes = Bytes {
            samples: &copy,
            stride: 64,
            x0: 64,
            y0: 0,
        };
        let from = bytes.from((72, 8, 16)).unwrap();
        assert_eq!(
            (from.len(), from[0]),
            (64 * 64 - 8 * 64 - 8, copy[8 * 64 + 8])
        );
        assert!(bytes.from((64, 0, 64)).is_some());
        for outside in [
            (63, 0, 8),
            (64, 0, 65),
            (120, 0, 16),
            (64, 56, 16),
            (64, 0, 0),
        ] {
            assert!(bytes.from(outside).is_none(), "{outside:?}");
        }
        // Past a plane's rows the copy holds zeros, and a whole plane's copy is addressed
        // as the plane is.
        bytes_of(&p, (0, 60), (8, 6), &mut copy);
        assert_eq!(copy[4 * 8..], [0; 16]);
        let coarse = Coarse::of(&p, 8);
        let whole = coarse.bytes().unwrap();
        assert_eq!(i32::from(whole.from((5, 9, 8)).unwrap()[0]), p.at(5, 9));
    }
}
