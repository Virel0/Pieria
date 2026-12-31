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
        if let (8, Some(total)) = (n, self.sad_eight(block, x, y)) {
            return total;
        }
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

    /// [`Small::sad`] of a block of 8 × 8 that the samples hold whole: rows of a known
    /// length, each of which the compiler makes of a register.
    fn sad_eight(&self, block: &[u8], x: usize, y: usize) -> Option<u32> {
        let (rows, []) = block.as_chunks::<8>() else {
            return None;
        };
        if rows.len() != 8 || x + 8 > self.width {
            return None;
        }
        let mut total = 0u32;
        for (i, row) in rows.iter().enumerate() {
            let against = self.samples.get((y + i) * self.width + x..)?;
            let pairs = row.iter().zip(against.first_chunk::<8>()?);
            total += pairs.map(|(&a, &b)| u32::from(a.abs_diff(b))).sum::<u32>();
        }
        Some(total)
    }

    /// [`Small::sad`] at the place `centre` from `at`, if the plane holds a block of `n` ×
    /// `n` there.
    fn placed(
        &self,
        block: &[u8],
        n: usize,
        at: (usize, usize),
        centre: (i32, i32),
    ) -> Option<u32> {
        let most = |size: usize| size.saturating_sub(n) as i32;
        let (x, y) = (at.0 as i32 + centre.0, at.1 as i32 + centre.1);
        let inside = x >= 0 && y >= 0 && x <= most(self.width) && y <= most(self.height);
        inside.then(|| self.sad(block, n, x as usize, y as usize))
    }

    /// [`Small::row`]'s sums for `S` places, a sample of the block against a row of the
    /// places at each step: what the tests hold it to.
    #[cfg(test)]
    fn sads<const S: usize>(&self, block: &[u8], x: usize, y: usize) -> Option<[u16; S]> {
        if x + 8 + S - 1 > self.width {
            return None;
        }
        // A sum for each column of the block, so that an addition doesn't wait for the one
        // before: each takes 8 differences.
        let mut sums = [[0u16; S]; 8];
        for (i, row) in block.as_chunks::<8>().0.iter().enumerate().take(8) {
            let from = (y + i) * self.width + x;
            let against = self.samples.get(from..from + 8 + S - 1)?;
            for (j, (&b, sums)) in row.iter().zip(&mut sums).enumerate() {
                let places = against.get(j..)?.first_chunk::<S>()?;
                for (sum, &a) in sums.iter_mut().zip(places) {
                    *sum += u16::from(b.abs_diff(a));
                }
            }
        }
        let mut all = [0u16; S];
        for column in sums {
            for (sum, v) in all.iter_mut().zip(column) {
                *sum += v;
            }
        }
        Some(all)
    }

    /// The sums of absolute differences between `block`, 8 × 8, and the samples at each of
    /// the `places` places from `x` on in row `y`, 16 at most, all of which the plane must
    /// hold; zeros for the places past those. A row of the block goes against each run of
    /// eight samples of the plane's row in turn, eight bytes a step.
    fn row(&self, block: &[u8], (x, y): (usize, usize), places: usize) -> Option<[u16; SIDE]> {
        let (rows, []) = block.as_chunks::<8>() else {
            return None;
        };
        let places = places.min(SIDE);
        if rows.len() < 8 || x + places + 7 > self.width {
            return None;
        }
        let mut sums = [0u16; SIDE];
        for (i, own) in rows.iter().enumerate().take(8) {
            let from = (y + i) * self.width + x;
            let against = self.samples.get(from..from + places + 7)?;
            for (sum, at) in sums.iter_mut().zip(against.array_windows::<8>()) {
                let apart = own.iter().zip(at).map(|(&a, &b)| u16::from(a.abs_diff(b)));
                *sum += apart.sum::<u16>();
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
        // A row of places all inside the plane is measured at once, eight or sixteen.
        let places = (2 * range + 1) as usize;
        let last = first + if places > 8 { SIDE as i32 } else { 8 } - 1;
        let row = (n == 8 && block.len() == 64 && places <= SIDE)
            .then_some(first)
            .filter(|&first| first >= 0 && last <= max_x);
        for dy in centre.1 - range..=centre.1 + range {
            let y = ay + dy;
            if y < 0 || y > max_y {
                continue;
            }
            let sums = row.and_then(|first| self.row(block, (first as usize, y as usize), places));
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

/// How many samples past each edge of the frame the copy in bytes holds: a block of 64 as
/// far out as a search looks (16 samples past the frame), and the sample a mean is taken
/// with.
pub(crate) const PAD: usize = 96;

/// The `visible` columns and rows of `plane`, a sample in a byte, with [`PAD`] more on
/// every side that repeat the nearest of them.
fn padded(plane: &Plane, (width, height): (usize, usize)) -> Small {
    let mut out = Small {
        width: width + 2 * PAD,
        height: height + 2 * PAD,
        samples: Vec::new(),
    };
    if width == 0 || height == 0 {
        return Small::default();
    }
    out.samples.reserve_exact(out.width * out.height);
    for y in 0..out.height {
        let row = plane.row(0, y.saturating_sub(PAD).min(height - 1), width);
        let (first, last) = (row.first().copied(), row.last().copied());
        let edge = |s: Option<u16>| std::iter::repeat_n(s.unwrap_or(0).min(255) as u8, PAD);
        out.samples.extend(edge(first));
        out.samples.extend(row.iter().map(|&s| s.min(255) as u8));
        out.samples.extend(edge(last));
        out.samples.resize((y + 1) * out.width, 0);
    }
    out
}

impl Coarse {
    /// The small copies of `plane`, a frame's luma at `bit_depth` extended to whole
    /// superblocks, of which `visible` columns and rows are the frame's.
    pub(crate) fn of(plane: &Plane, visible: (usize, usize), bit_depth: u8) -> Self {
        let (width, height) = (plane.width() / 4, plane.rows() / 4);
        let shift = 4 + u32::from(bit_depth.saturating_sub(8));
        let mut quarter = Small {
            width,
            height,
            samples: Vec::with_capacity(width * height),
        };
        // Sixteen samples of 10 bits at most fit a sum of 16 bits, which the compiler adds
        // several at a time.
        let mut sums = vec![0u16; width];
        for y in 0..height {
            sums.fill(0);
            for i in 0..4 {
                let row = plane.row(0, y * 4 + i, width * 4);
                for (sum, part) in sums.iter_mut().zip(row.as_chunks::<4>().0) {
                    *sum += part.iter().sum::<u16>();
                }
            }
            let means = sums.iter().map(|&s| (s >> shift).min(255) as u8);
            quarter.samples.extend(means);
        }
        let eighth = quarter.halved();
        let whole = match bit_depth {
            8 => padded(plane, visible),
            _ => Small::default(),
        };
        Self {
            quarter,
            eighth,
            whole,
        }
    }

    /// The frame with a sample in a byte and [`PAD`] samples more on every side, each the
    /// frame's nearest, as a reference is read past its edges: the sample at column `x` of
    /// row `y` of the frame is at `x + PAD`, `y + PAD`. None unless the frame is one of 8
    /// bits.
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
        self.superblock_of(&means(source, (x, y, 64), 8, bit_depth), (x, y), reach)
    }

    /// [`Coarse::superblock`] for the superblock whose means of 8 × 8 are `block`.
    pub(crate) fn superblock_of(&self, block: &[u8], (x, y): (usize, usize), reach: i32) -> Mv {
        let (dx, dy) = self.eighth.search(block, 8, (x / 8, y / 8), (0, 0), reach);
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
        self.quarters_of(&means(source, (x, y, 64), 4, bit_depth), (x, y), starts)
    }

    /// [`Coarse::quarters`] for the superblock whose means of 4 × 4 are `block`.
    pub(crate) fn quarters_of(
        &self,
        block: &[u8],
        (x, y): (usize, usize),
        starts: &[Mv],
    ) -> [Mv; 4] {
        let mut out = [[0, 0]; 4];
        for (k, mv) in out.iter_mut().enumerate() {
            let (ox, oy) = ((k % 2) * 8, (k / 2) * 8);
            let mut part = [0u8; 64];
            let rows = block.chunks(16).skip(oy).take(8);
            for (into, row) in part.chunks_mut(8).zip(rows) {
                into.copy_from_slice(row.get(ox..ox + 8).unwrap_or(&[0; 8]));
            }
            let at = (x / 4 + ox, y / 4 + oy);
            let mut best = ((0, 0), u32::MAX);
            for start in starts {
                let centre = (start[1] >> 5, start[0] >> 5);
                // A start past the plane is left out.
                if let Some(sad) = self.quarter.placed(&part, 8, at, centre)
                    && sad < best.1
                {
                    best = (centre, sad);
                }
            }
            let (dx, dy) = self.quarter.search(&part, 8, at, best.0, 2);
            *mv = [dy * 32, dx * 32];
        }
        out
    }
}

mod lean;
pub(crate) use lean::{Part, fill};

#[cfg(test)]
mod tests {
    use super::{Bytes, Coarse, PAD, SIDE, Small, bytes_of, means};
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
        let coarse = Coarse::of(&p, (250, 120), 8);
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
        let alone: u32 = (0..64)
            .map(|i| u32::from(other[i].abs_diff(small.samples[(3 + i / 8) * 64 + 40 + i % 8])))
            .sum();
        assert_eq!(small.sad(&other, 8, 40, 3), alone);
        assert_eq!(small.placed(&other, 8, (38, 1), (2, 2)), Some(alone));
        assert_eq!(small.placed(&other, 8, (38, 1), (19, 2)), None);
        assert_eq!(small.placed(&other, 8, (38, 1), (0, -2)), None);
        let sums = small.sads::<SIDE>(&other, 40, 3).unwrap();
        for (k, &sum) in sums.iter().enumerate() {
            assert_eq!(u32::from(sum), small.sad(&other, 8, 40 + k, 3));
        }
        assert!(small.sads::<SIDE>(&other, 64 - 8 - SIDE + 2, 3).is_none());
        assert_eq!(small.sads::<8>(&other, 40, 3).unwrap(), sums[..8]);
        assert!(small.sads::<SIDE>(&other, 0, 25).is_none());
        // The largest sums fit their 16 bits.
        let full = Small {
            width: 32,
            height: 8,
            samples: vec![255; 256],
        };
        assert_eq!(full.sads::<SIDE>(&[0; 64], 0, 0), Some([255 * 64; SIDE]));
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
            let coarse = Coarse::of(&p, (128, 64), depth);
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
        // A frame's copy holds its visible samples, and past them the nearest again.
        let coarse = Coarse::of(&p, (100, 50), 8);
        let whole = coarse.bytes().unwrap();
        assert_eq!(whole.stride, 100 + 2 * PAD);
        assert_eq!(whole.samples.len(), (100 + 2 * PAD) * (50 + 2 * PAD));
        for (x, y) in [
            (-96i32, -96i32),
            (-1, 0),
            (5, 9),
            (99, 49),
            (100, 49),
            (195, 145),
            (40, -7),
        ] {
            let at = ((x + PAD as i32) as usize, (y + PAD as i32) as usize, 1);
            let held = p.at(x.clamp(0, 99) as usize, y.clamp(0, 49) as usize);
            assert_eq!(i32::from(whole.from(at).unwrap()[0]), held, "{x} {y}");
        }
        assert!(whole.from((100 + 2 * PAD, 0, 1)).is_none());
    }
    #[test]
    fn a_row_of_places_eight_bytes_a_step_sums_as_a_sample_against_a_row_of_them() {
        let p = plane(256, 128, 8);
        let coarse = Coarse::of(&p, (250, 120), 8);
        let small = &coarse.quarter;
        let block: Vec<u8> = (0..64).map(|i| (i * 53 % 241) as u8).collect();
        for (x, y) in [(0, 0), (17, 5), (40, 24), (48, 3)] {
            let all = small.sads::<SIDE>(&block, x, y);
            for places in [1, 5, 8, 13, SIDE] {
                // The places asked for, and zeros past them; none past the plane's last.
                let got = small.row(&block, (x, y), places);
                let fits = x + places + 7 <= small.width;
                assert_eq!(got.is_some(), fits, "{x} {y} {places}");
                let (Some(got), Some(all)) = (got, all) else {
                    continue;
                };
                assert_eq!(got[..places], all[..places]);
                assert!(got[places..].iter().all(|&sum| sum == 0));
            }
        }
        assert!(small.row(&block, (0, 25), 5).is_none());
        assert!(small.row(&block[..60], (0, 0), 5).is_none());
    }
}
