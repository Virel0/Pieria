//! What reading a frame's tiles apart leaves, each in grids of its own ([`Part`]), put together
//! as reading them one after another into the frame's grids would have left it ([`Left`]).

use pieria_core::{Error, Limits};

use super::frame::{Found, grids};
use super::tiles::End;
use crate::frame::{FrameCtx, Mi};
use crate::plane::Grid;
use crate::pool::Pool;
use crate::restore::{LrUnit, LrUnits};
use crate::tape::Tape;
use crate::tile::Bounds;
use crate::tools::Tools;

/// The grids a tile is read into: its blocks, `cdef_idx` of each 64x64 block, and the
/// restoration units it reads.
type Grids = (Grid<Mi>, Grid<i8>, LrUnits);

/// What reading a tile left.
#[derive(Debug)]
pub(super) struct Part {
    pub(super) tape: Tape,
    pub(super) mi: Grid<Mi>,
    pub(super) cdef_idx: Grid<i8>,
    pub(super) lr: LrUnits,
    pub(super) end: End,
    pub(super) tools: Tools,
}

/// What reading a frame's tiles left for its painter.
#[derive(Debug)]
pub(super) struct Left {
    /// Each tile's tape; none for a damaged one.
    pub(super) tapes: Vec<Option<Tape>>,
    pub(super) mi: Grid<Mi>,
    pub(super) cdef_idx: Grid<i8>,
    pub(super) lr: LrUnits,
    pub(super) found: Found,
    pub(super) tools: Tools,
}

/// The grids of the tile at `at`, one of several, which hold its own blocks alone. A tile at
/// the frame's right or bottom edge has the frame's margin there.
pub(super) fn part_grids(
    f: &FrameCtx<'_>,
    at: Bounds,
    limits: &Limits,
    pool: &Pool<Mi>,
) -> Result<Grids, Error> {
    let across = [at.col_start, at.col_end, f.mi_cols];
    let down = [at.row_start, at.row_end, f.mi_rows];
    let size = |[start, end, whole]: [usize; 3], blocks: usize, margin: usize| {
        let len = end.saturating_sub(start).div_ceil(blocks);
        len + if end >= whole { margin } else { 0 }
    };
    let mi = Grid::pooled(size(across, 1, 32), size(down, 1, 32), limits, pool)?;
    let cdef_idx = Grid::new(size(across, 16, 2), size(down, 16, 2), limits)?;
    Ok((
        mi.starting_at(at.col_start, at.row_start),
        cdef_idx.starting_at(at.col_start / 16, at.row_start / 16),
        LrUnits::of_tile(f, at, limits)?,
    ))
}

/// The frame `f` describes from its tiles' `parts`, in order, `bounds` saying where each lies.
pub(super) fn merge(
    f: &FrameCtx<'_>,
    parts: Vec<Part>,
    bounds: impl Fn(usize) -> Bounds,
    limits: &Limits,
    pool: &Pool<Mi>,
) -> Result<Left, Error> {
    let mut parts = parts;
    let mut left = match parts.pop() {
        // One tile is read into the frame's grids.
        Some(only) if parts.is_empty() => {
            let mut left = Left {
                tapes: Vec::new(),
                mi: only.mi,
                cdef_idx: only.cdef_idx,
                lr: only.lr,
                found: Found::default(),
                tools: only.tools,
            };
            let damaged = left.found.count(f, bounds(0), only.end);
            left.tapes.push((!damaged).then_some(only.tape));
            return Ok(left);
        }
        last => {
            parts.extend(last);
            let (mi, cdef_idx) = grids(f.mi_cols, f.mi_rows, limits, pool)?;
            Left {
                tapes: Vec::with_capacity(parts.len()),
                mi,
                cdef_idx,
                lr: LrUnits::new(f, limits)?,
                found: Found::default(),
                tools: Tools::default(),
            }
        }
    };
    for (number, part) in parts.into_iter().enumerate() {
        let damaged = left.found.count(f, bounds(number), part.end);
        left.tapes.push((!damaged).then_some(part.tape));
        left.tools.add(&part.tools);
        left.mi.copy_from(&part.mi, |to, &from| *to = from);
        let mut mi = part.mi;
        mi.release(usize::MAX, pool);
        left.cdef_idx
            .copy_from(&part.cdef_idx, |to, &from| *to = from);
        for (to, from) in left.lr.planes.iter_mut().zip(&part.lr.planes) {
            // Each unit is read by one tile, and left at the default by the others.
            to.copy_from(from, |to, from| {
                if *from != LrUnit::default() {
                    *to = *from;
                }
            });
        }
    }
    Ok(left)
}

#[cfg(test)]
mod tests;
