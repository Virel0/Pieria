//! A row of coding tree blocks as one thread codes it: its samples, what is known of its
//! blocks, and its part of the stream.

use crate::cabac::{BIT, Contexts, Kept};
use crate::cu::{Cell, Cu};
use crate::intra::{DC, Edge, likely};
use crate::params::Shape;
use crate::plane::Strip;
use crate::sample::Sample;
use crate::syntax::Near;
use crate::trial::Scratch;

/// What a row leaves of one coding tree block for the row below, and for the filters.
#[derive(Debug, Clone)]
pub(crate) struct Below<T> {
    /// Each plane's last line as reconstructed, before any filter.
    pub(crate) lines: [Vec<T>; 3],
    /// What is known of its last line of blocks.
    pub(crate) cells: Vec<Cell>,
    /// The context variables after it.
    pub(crate) contexts: Contexts,
    /// The bits of the row up to its end, as [`Row::bits`] has them.
    pub(crate) bits: u64,
}

/// A row at work.
#[derive(Debug)]
pub(crate) struct Row<T> {
    /// Which row of the picture.
    pub(crate) number: usize,
    /// The next coding tree block to code.
    pub(crate) column: usize,
    /// The luma quantiser of the last unit coded, or the slice's.
    pub(crate) before: u8,
    /// The samples reconstructed.
    pub(crate) strip: Strip<T>,
    /// What is known of each 8x8 samples: a line for the last of the row above, then the
    /// row's, each with one cell before the picture's and one after.
    cells: Vec<Cell>,
    /// Cells across the picture.
    wide: usize,
    /// The coding tree block's units, each at the place in coding order of its first 8x8.
    pub(crate) cus: [Cu; 64],
    /// The coding tree block's levels: each plane's by unit in coding order.
    pub(crate) levels: [Vec<i16>; 3],
    /// The context variables before the next coding tree block, but for those of sample
    /// adaptive offset, which stay as the row's stream starts with them.
    pub(crate) contexts: Contexts,
    /// The bins of those coded.
    pub(crate) bins: Kept,
    /// What those bins cost by the count that chose them, in [`BIT`]s.
    pub(crate) counted: u64,
    /// The luma quantiser each of those was given.
    pub(crate) quantised: Vec<u8>,
    /// Buffers for trying ways to code a unit.
    pub(crate) scratch: Scratch,
    /// What the stream's pictures share.
    pub(crate) shape: std::sync::Arc<Shape>,
}

/// The place in coding order, among a coding tree block's 8x8 samples, of those at
/// (`x`, `y`) samples within it.
pub(crate) fn place(x: usize, y: usize) -> usize {
    let spread = |v: usize| {
        let v = v >> 3 & 7;
        (v & 1) | (v & 2) << 1 | (v & 4) << 2
    };
    spread(x) | spread(y) << 1
}

impl<T: Sample> Row<T> {
    /// Row `number` of a picture of `shape`, starting with `contexts`.
    pub(crate) fn new(shape: &std::sync::Arc<Shape>, number: usize, contexts: Contexts) -> Self {
        let wide = shape.coded[0] / 8;
        let ctu = 1usize << shape.ctu_log2;
        Self {
            number,
            column: 0,
            before: 0,
            strip: Strip::new(shape),
            cells: vec![Cell::NONE; (wide + 2) * (ctu / 8 + 1)],
            wide,
            cus: [Cu::NONE; 64],
            levels: [
                vec![0; ctu * ctu],
                vec![0; ctu * ctu / 4],
                vec![0; ctu * ctu / 4],
            ],
            contexts,
            bins: Kept::default(),
            counted: 0,
            quantised: Vec::with_capacity(shape.columns()),
            scratch: Scratch::new(),
            shape: std::sync::Arc::clone(shape),
        }
    }

    /// The bits of the row so far, as counted: the arithmetic coder comes later, when the row's
    /// offsets are known, which aren't in the count.
    pub(crate) fn bits(&self) -> u64 {
        self.counted / BIT
    }

    /// The row's first line of luma.
    pub(crate) fn top(&self) -> usize {
        self.number << self.shape.ctu_log2
    }

    /// Where the cell of luma sample (`x`, `y`) is kept, if it is in the row or just above.
    fn slot(&self, x: isize, y: isize) -> Option<usize> {
        let (cx, line) = (x >> 3, (y >> 3) - (self.top() >> 3) as isize + 1);
        let high = 1isize << (self.shape.ctu_log2 - 3);
        (cx >= -1 && cx <= self.wide as isize && line >= 0 && line <= high)
            .then(|| (line as usize) * (self.wide + 2) + (cx + 1) as usize)
    }

    /// What is known of the 8x8 samples that hold luma sample (`x`, `y`): nothing if they
    /// aren't coded yet, or are outside the picture or the lines kept.
    #[inline]
    pub(crate) fn cell(&self, x: isize, y: isize) -> Cell {
        let slot = self.slot(x, y).and_then(|s| self.cells.get(s));
        slot.copied().unwrap_or(Cell::NONE)
    }

    /// Records `cell` for the block of `n` luma samples at (`x`, `y`).
    pub(crate) fn set_cells(&mut self, [x, y]: [usize; 2], n: usize, cell: Cell) {
        for line in (y..y + n).step_by(8) {
            let Some(from) = self.slot(x as isize, line as isize) else {
                continue;
            };
            if let Some(cells) = self.cells.get_mut(from..from + n / 8) {
                cells.fill(cell);
            }
        }
    }

    /// Takes in what the row above left of its coding tree block `column`.
    pub(crate) fn take_above(&mut self, column: usize, below: &Below<T>) {
        let ctu = 1usize << self.shape.ctu_log2;
        let from = 1 + column * ctu / 8;
        if let Some(cells) = self.cells.get_mut(from..) {
            for (to, from) in cells.iter_mut().zip(&below.cells) {
                *to = *from;
            }
        }
        for (p, (plane, line)) in self.strip.planes.iter_mut().zip(&below.lines).enumerate() {
            let at = Strip::<T>::pad(p) + column * if p == 0 { ctu } else { ctu / 2 };
            if let Some(to) = plane.line_mut(0).get_mut(at..) {
                for (t, f) in to.iter_mut().zip(line) {
                    *t = *f;
                }
            }
        }
    }

    /// What the row leaves of its coding tree block `column`, with the context variables after it.
    pub(crate) fn leave(&self, column: usize) -> Below<T> {
        let ctu = 1usize << self.shape.ctu_log2;
        let x = column * ctu;
        let last = (self.top() + ctu - 8) as isize;
        let cells = (x..(x + ctu).min(self.shape.coded[0])).step_by(8);
        let lines = [0, 1, 2].map(|p| {
            let (at, n, line) = if p == 0 {
                (Strip::<T>::pad(0) + x, ctu, ctu)
            } else {
                (Strip::<T>::pad(p) + x / 2, ctu / 2, ctu / 2)
            };
            let line = self
                .strip
                .planes
                .get(p)
                .map_or(&[][..], |plane| plane.line(line));
            line.iter().skip(at).take(n).copied().collect()
        });
        Below {
            lines,
            cells: cells.map(|x| self.cell(x as isize, last)).collect(),
            contexts: self.contexts,
            bits: self.bits(),
        }
    }

    /// Keeps the row's motion with its samples, once all of it is coded.
    pub(crate) fn keep_motion(&mut self) {
        let [wide, high] = self.shape.coded;
        let bottom = (self.top() + (1 << self.shape.ctu_log2)).min(high);
        let places = (self.top()..bottom).step_by(16);
        let places = places.flat_map(|y| (0..wide).step_by(16).map(move |x| (x, y)));
        self.strip.motion = places
            .map(|(x, y)| self.cell(x as isize, y as isize).motion)
            .collect();
    }

    /// How many of the blocks to the left of and above the block at (`x`, `y`) are split
    /// further than to `log2` (9.3.4.2.2).
    pub(crate) fn deeper(&self, [x, y]: [usize; 2], log2: u32) -> usize {
        let (x, y) = (x as isize, y as isize);
        let deeper = |cell: Cell| usize::from(cell.there() && u32::from(cell.log2) < log2);
        deeper(self.cell(x - 1, y)) + deeper(self.cell(x, y - 1))
    }

    /// What the bins of a unit at (`x`, `y`) depend on.
    pub(crate) fn near(&self, [x, y]: [usize; 2]) -> Near {
        let (xi, yi) = (x as isize, y as isize);
        let (left, above) = (self.cell(xi - 1, yi), self.cell(xi, yi - 1));
        let mode = |cell: Cell| cell.intra.unwrap_or(DC);
        // A block in the coding tree block above counts as one of one value.
        let in_block = y & ((1 << self.shape.ctu_log2) - 1) != 0;
        Near {
            skips: usize::from(left.skip) + usize::from(above.skip),
            likely: likely(mode(left), if in_block { mode(above) } else { DC }),
        }
    }

    /// The samples around the block of `n` samples at (`x`, `y`) of plane `p`, as intra
    /// prediction takes them (8.4.4.2.2).
    pub(crate) fn edge(&self, p: usize, [x, y]: [usize; 2], n: usize) -> Edge {
        let shift = usize::from(p > 0);
        let unit = 8 >> shift;
        let mut edge = Edge::new(n);
        let mut there = [false; 129];
        let (pad, top) = (Strip::<T>::pad(p) as isize, (self.top() >> shift) as isize);
        let Some(plane) = self.strip.planes.get(p) else {
            return edge;
        };
        let (x, y) = (x as isize, y as isize);
        // A sample of the plane, if its block is coded.
        let sample = |sx: isize, sy: isize| -> Option<T> {
            let line = plane.line((sy - top + 1) as usize);
            line.get((pad + sx) as usize).copied()
        };
        let known = |sx: isize, sy: isize| self.cell(sx << shift, sy << shift).there();
        let mut put = |place: usize, sx: isize, sy: isize| {
            if let (Some(v), Some(t), Some(s)) = (
                edge.line.get_mut(place),
                there.get_mut(place),
                sample(sx, sy),
            ) {
                *v = Into::<u32>::into(s) as u16;
                *t = true;
            }
        };
        for k in (0..2 * n).step_by(unit) {
            let k = k as isize;
            if known(x - 1, y + k) {
                for i in 0..unit as isize {
                    put(Edge::CORNER - 1 - (k + i) as usize, x - 1, y + k + i);
                }
            }
            if known(x + k, y - 1) {
                for i in 0..unit as isize {
                    put(Edge::CORNER + 1 + (k + i) as usize, x + k + i, y - 1);
                }
            }
        }
        if known(x - 1, y - 1) {
            put(Edge::CORNER, x - 1, y - 1);
        }
        edge.substitute(&there, self.shape.depth);
        edge
    }

    /// Writes the block `recon`, `n` samples a line, to plane `p` at (`x`, `y`).
    pub(crate) fn put(&mut self, p: usize, [x, y]: [usize; 2], n: usize, recon: &[u16]) {
        let shift = usize::from(p > 0);
        let (pad, top) = (Strip::<T>::pad(p), self.top() >> shift);
        let Some(plane) = self.strip.planes.get_mut(p) else {
            return;
        };
        let lines = plane.lines_from_mut(pad + x, y - top + 1);
        for (to, from) in lines.zip(recon.chunks_exact(n)).take(n) {
            for (t, &f) in to.iter_mut().zip(from) {
                *t = T::of(i32::from(f));
            }
        }
    }
}
