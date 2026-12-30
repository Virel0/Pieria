//! Reconstructing macroblocks: each predicted where it lies in the frame, and its residue added.

use crate::frame::{Frame, Unfinished};
use crate::inter::{self, From8, To};
use crate::intra::{self, Around};
use crate::modes::{Modes, Prediction};
use crate::mvs::Mv;
use crate::simd;
use crate::tables::intra as mode;
use crate::tokens::Coefs;
use crate::transform;

/// What stands for the samples above the frame, and to the left of it.
const ABOVE: u8 = 127;
const LEFT: u8 = 129;

/// The last line of a plane of the row of macroblocks above, as it was before the loop filter:
/// after the sample at the corner left of the frame, and before the four past its right edge.
#[derive(Debug, Default)]
struct Line(Vec<u8>);

impl Line {
    fn new(width: usize) -> Self {
        Self(vec![ABOVE; 1 + width + 4])
    }

    /// The `N` samples from the one before column `x` on.
    #[inline(always)]
    fn from<const N: usize>(&self, x: usize) -> [u8; N] {
        let from = self.0.get(x..).and_then(|line| line.first_chunk());
        from.copied().unwrap_or([ABOVE; N])
    }
}

/// A frame being reconstructed, a row of macroblocks at a time.
pub(crate) struct Recon<'a> {
    pub(crate) frame: &'a Frame,
    pub(crate) rest: &'a mut Unfinished,
    /// The last, golden and altref frames.
    pub(crate) refs: [Option<&'a Frame>; 3],
    /// Whether motion is interpolated from two samples rather than six, and the chroma's kept to
    /// whole samples.
    pub(crate) two_taps: bool,
    pub(crate) whole_chroma: bool,
    /// Whether the chroma is reconstructed too.
    chroma: bool,
    lines: [Line; 3],
    /// Where the row of macroblocks begins in what is left of each plane.
    pub(crate) base: [usize; 3],
}

impl<'a> Recon<'a> {
    pub(crate) fn new(
        frame: &'a Frame,
        rest: &'a mut Unfinished,
        refs: [Option<&'a Frame>; 3],
        version: u8,
    ) -> Self {
        Self {
            lines: [0, 1, 2].map(|i| Line::new(frame.stride(i))),
            frame,
            rest,
            refs,
            two_taps: version != 0,
            whole_chroma: version == 3,
            chroma: !frame.luma_only,
            base: [0; 3],
        }
    }

    /// Keeps the last line of the row of macroblocks just reconstructed, for the next row's.
    pub(crate) fn keep_last(&mut self) {
        for (i, (line, plane)) in self.lines.iter_mut().zip(self.rest.iter()).enumerate() {
            let stride = self.frame.stride(i);
            let last =
                self.base.get(i).copied().unwrap_or(0) + stride * if i == 0 { 15 } else { 7 };
            let (corner, rest) = line.0.split_first_mut().unzip();
            if let Some(corner) = corner {
                *corner = LEFT;
            }
            let from = plane.get(last..last + stride).unwrap_or_default();
            let to = rest.unwrap_or_default();
            if let Some((to, past)) = to.split_at_mut_checked(from.len()) {
                to.copy_from_slice(from);
                // Right of the frame its last sample goes on.
                past.fill(from.last().copied().unwrap_or(ABOVE));
            }
        }
    }

    /// Reconstructs the macroblock at `at`, across and down.
    pub(crate) fn macroblock(&mut self, at: [usize; 2], modes: &Modes, coefs: &mut Coefs) {
        let mut luma_done = false;
        match modes.prediction {
            Prediction::Intra { y, uv } => {
                luma_done = y == mode::B;
                self.intra(at, (y, uv), modes, coefs);
            }
            _ => self.inter(at, modes),
        }
        if !luma_done {
            if !modes.second_order() && coefs.some & 0xFFFF != 0 {
                for (first, block) in coefs.firsts.iter_mut().zip(&coefs.blocks) {
                    *first = block[0];
                }
            }
            self.residue::<4>(
                (0, at[0] * 16),
                &mut coefs.blocks,
                &coefs.firsts,
                coefs.more,
            );
        }
        for (plane, bit) in [(1, 16), (2, 20)] {
            if coefs.some >> bit & 15 == 0 {
                continue;
            }
            let blocks = coefs.blocks.get_mut(bit..bit + 4).unwrap_or_default();
            if self.chroma {
                let mut firsts = [0; 4];
                for (first, block) in firsts.iter_mut().zip(blocks.iter()) {
                    *first = block[0];
                }
                self.residue::<2>((plane, at[0] * 8), blocks, &firsts, coefs.more >> bit);
            }
        }
        coefs.clear();
    }

    /// Adds the residue of a macroblock to `plane`, where it begins at `x`: `N` blocks to a row, whose
    /// first coefficients are `firsts`, those with others too marked in `more`.
    fn residue<const N: usize>(
        &mut self,
        (plane, x): (usize, usize),
        blocks: &mut [[i16; 16]],
        firsts: &[i16],
        more: u32,
    ) {
        let stride = self.frame.stride(plane);
        let base = self.base.get(plane).copied().unwrap_or(0);
        let Some(samples) = self.rest.get_mut(plane) else {
            return;
        };
        let rows = blocks.as_chunks_mut::<N>().0.iter_mut();
        for (y, (blocks, firsts)) in rows.zip(firsts.as_chunks::<N>().0).enumerate() {
            let at = base + x + y * 4 * stride;
            let more = more >> (y * N) & ((1 << N) - 1);
            if more == 0
                && let Some(firsts) = firsts.first_chunk::<4>()
            {
                if *firsts != [0; 4] {
                    simd::add_firsts_4(firsts, samples, at, stride);
                }
                continue;
            }
            let pairs = blocks.as_chunks_mut::<2>().0.iter_mut();
            for (x, (pair, firsts)) in pairs.zip(firsts.as_chunks::<2>().0).enumerate() {
                let at = at + x * 8;
                if more >> (2 * x) & 3 != 0 {
                    (pair[0][0], pair[1][0]) = (firsts[0], firsts[1]);
                    simd::add_two(pair, samples, at, stride);
                } else if *firsts != [0; 2] {
                    simd::add_firsts_2(firsts, samples, at, stride);
                }
            }
        }
    }

    /// The samples of `plane` left of the block of `N` lines that begins at `at`, in column `column`
    /// of macroblocks.
    #[inline(always)]
    fn left<const N: usize>(&self, plane: usize, at: usize, column: usize) -> [u8; N] {
        let mut left = [LEFT; N];
        if column > 0
            && let Some(samples) = self.rest.get(plane)
        {
            let lines = samples.get(at - 1..).unwrap_or_default();
            let lines = lines.chunks(self.frame.stride(plane));
            for (to, line) in left.iter_mut().zip(lines) {
                *to = line.first().copied().unwrap_or(LEFT);
            }
        }
        left
    }

    /// Predicts a macroblock from the samples around it: its luma in mode `y`, adding the residue of
    /// each subblock before the next where they are predicted one by one, and its chroma in mode
    /// `uv`.
    fn intra(&mut self, at: [usize; 2], (y, uv): (u8, u8), modes: &Modes, coefs: &Coefs) {
        let [column, row] = at;
        if y == mode::B {
            self.subblocks(column, modes, coefs);
        } else {
            self.whole::<16>(0, y, [column, row]);
        }
        if self.chroma {
            self.whole::<8>(1, uv, [column, row]);
            self.whole::<8>(2, uv, [column, row]);
        }
    }

    fn whole<const N: usize>(&mut self, plane: usize, mode: u8, [column, row]: [usize; 2]) {
        let at = self.base.get(plane).copied().unwrap_or(0) + column * N;
        let left = self.left::<N>(plane, at, column);
        let stride = self.frame.stride(plane);
        let (Some(line), Some(samples)) = (self.lines.get(plane), self.rest.get_mut(plane)) else {
            return;
        };
        let around = Around {
            corner: line.from::<1>(column * N)[0],
            above: &line.from::<N>(column * N + 1),
            left: &left,
            inside: [row > 0, column > 0],
        };
        intra::whole(mode, &around, samples, at, stride);
    }

    fn subblocks(&mut self, column: usize, modes: &Modes, coefs: &Coefs) {
        let stride = self.frame.stride(0);
        let start = self.base[0] + column * 16;
        // The samples left of the macroblock, and those above it: the corner, sixteen, and four to
        // the right of those, which every row of subblocks ends with.
        let edge = self.left::<16>(0, start, column);
        let top = self.lines[0].from::<21>(column * 16);
        let [.., r0, r1, r2, r3] = top;
        let samples = &mut self.rest[0];
        let mut above = top;
        let mut corner = top[0];
        let (mut some, mut more) = (coefs.some, coefs.more);
        let rows = coefs.blocks.as_chunks::<4>().0.iter();
        let rows = rows.zip(modes.submodes.as_chunks::<4>().0).enumerate();
        for ((y, (blocks, modes)), left) in rows.zip(edge.as_chunks::<4>().0) {
            let mut left = *left;
            let line = start + y * 4 * stride;
            for (x, (block, &mode)) in blocks.iter().zip(modes).enumerate() {
                let at = line + x * 4;
                let over = above.get(1 + x * 4..).and_then(|a| a.first_chunk::<8>());
                let over = over.unwrap_or(&[ABOVE; 8]);
                let corner = if x == 0 {
                    corner
                } else {
                    above.get(x * 4).copied().unwrap_or(ABOVE)
                };
                intra::subblock(mode, (corner, over, &left), samples, at, stride);
                if more & 1 != 0 {
                    simd::add_one(block, samples, at, stride);
                } else if some & 1 != 0 {
                    transform::add_firsts(&[block[0]], samples, at, stride);
                }
                (some, more) = (some >> 1, more >> 1);
                let lines = samples.get(at + 3..).unwrap_or_default().chunks(stride);
                left.iter_mut()
                    .zip(lines)
                    .for_each(|(to, line)| *to = line.first().copied().unwrap_or(0));
            }
            // The row's last line is above the next row's subblocks.
            let last = samples.get(line + 3 * stride..).unwrap_or_default();
            let (_, to) = above.split_at_mut(1);
            to.iter_mut()
                .take(16)
                .zip(last)
                .for_each(|(to, &s)| *to = s);
            if let Some(slot) = above.last_chunk_mut() {
                *slot = [r0, r1, r2, r3];
            }
            corner = edge.get(y * 4 + 3).copied().unwrap_or(LEFT);
        }
    }

    /// Predicts a macroblock from another frame.
    fn inter(&mut self, [column, row]: [usize; 2], modes: &Modes) {
        let from = usize::from(modes.reference).checked_sub(1);
        let Some(from) = from.and_then(|i| self.refs.get(i).copied().flatten()) else {
            return;
        };
        let at = [column * 16, row * 16];
        match modes.prediction {
            Prediction::Whole(mv) => {
                self.luma_block(from, (at, [0, 0], 16), mv);
                let mv = self.chroma_mv([mv; 4]);
                self.chroma_blocks(from, (at.map(|a| a / 2), [0, 0], 8), mv);
                return;
            }
            Prediction::Quarters => {
                for (i, x, y) in [(0, 0, 0), (2, 8, 0), (8, 0, 8), (10, 8, 8)] {
                    let mv = modes.mvs.get(i).copied().unwrap_or_default();
                    self.luma_block(from, (at, [x, y], 8), mv);
                }
            }
            _ => {
                for (i, &mv) in modes.mvs.iter().enumerate() {
                    self.luma_block(from, (at, [i % 4 * 4, i / 4 * 4], 4), mv);
                }
            }
        }
        for (i, x, y) in [(0, 0, 0), (2, 4, 0), (8, 0, 4), (10, 4, 4)] {
            let four = [i, i + 1, i + 4, i + 5];
            let mv = self.chroma_mv(four.map(|i| modes.mvs.get(i).copied().unwrap_or_default()));
            self.chroma_blocks(from, (at.map(|a| a / 2), [x, y], 4), mv);
        }
    }

    /// The vector of a block of chroma, in eighths of its samples, from those of the four blocks of
    /// luma in its place (18.1).
    fn chroma_mv(&self, four: [Mv; 4]) -> Mv {
        let mean = |part: fn(&Mv) -> i16| {
            let sum: i32 = four.iter().map(|mv| i32::from(part(mv))).sum();
            let mean = (sum.abs() + 2) >> 2;
            let mean = if sum < 0 { -mean } else { mean };
            (if self.whole_chroma { mean & !7 } else { mean }) as i16
        };
        Mv {
            row: mean(|mv| mv.row),
            col: mean(|mv| mv.col),
        }
    }

    /// Predicts a square block of luma by `mv`, in quarters of a sample.
    fn luma_block(&mut self, from: &Frame, place: Place, mv: Mv) {
        let (source, last) = source(place, mv, 2);
        from.wait(last);
        let stride = self.frame.stride(0);
        let at = self.base[0] + place.1[1] * stride + place.0[0] + place.1[0];
        let to = To {
            plane: &mut self.rest[0],
            at,
            stride,
            size: [place.2; 2],
        };
        inter::predict(&from.view(0), source, self.two_taps, to);
    }

    /// Predicts a square block of each plane of chroma, if they are reconstructed, by `mv`, in eighths
    /// of a sample.
    fn chroma_blocks(&mut self, from: &Frame, place: Place, mv: Mv) {
        if !self.chroma {
            return;
        }
        let (source, last) = source(place, mv, 3);
        from.wait(2 * last);
        let stride = self.frame.stride(1);
        let at = place.1[1] * stride + place.0[0] + place.1[0];
        let ([_, u, v], [_, base_u, base_v]) = (&mut *self.rest, self.base);
        let to = [(u, base_u), (v, base_v)].map(|(plane, base)| To {
            plane,
            at: base + at,
            stride,
            size: [place.2; 2],
        });
        let views = [&from.view(1), &from.view(2)];
        inter::predict_two(views, source, self.two_taps, to);
    }
}

/// A square block of a plane: where its macroblock's samples begin, across and down, where it lies
/// in those, and its width.
type Place = ([usize; 2], [usize; 2], usize);

/// Where the block at a `place` comes from by `mv`, of whose bits the last `bits` are fractions of a
/// sample; and how many lines of the plane its filter reads up to.
#[inline(always)]
fn source((mb, offset, size): Place, mv: Mv, bits: u32) -> (From8, usize) {
    let part = |at: usize, v: i16| {
        let v = isize::from(v);
        let part = (v & ((1 << bits) - 1)) << (3 - bits);
        (at as isize + (v >> bits), part as usize)
    };
    let (x, across) = part(mb[0] + offset[0], mv.col);
    let (y, down) = part(mb[1] + offset[1], mv.row);
    let from = From8 {
        whole: [x, y],
        part: [across, down],
    };
    (from, (y + (size + 3) as isize).max(1) as usize)
}
