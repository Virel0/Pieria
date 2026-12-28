//! The edges found a block at a time beside the process as the specification words it, an
//! edge at a time.

use super::*;
use crate::util::{pair, put};

/// `BLOCK_8X8`, `BLOCK_16X16` and `BLOCK_64X64`.
const BLOCK_8X8: usize = 3;
const BLOCK_16X16: usize = 6;
const BLOCK_64X64: usize = 12;

/// The frame's size in blocks of 8 by 8 samples.
struct Grid {
    rows: usize,
    cols: usize,
}

/// The blocks of a superblock that are filtered.
type Cells<'a> = [[Option<&'a Mi>; 8]; 8];

/// Row `r` of `cells`.
fn row_of<'c, 'a>(cells: &'c Cells<'a>, r: usize) -> &'c [Option<&'a Mi>] {
    cells.get(r).map_or(&[], |row| row.as_slice())
}

/// What the loop filter needs of a block of 8 by 8 samples of a plane to find its edges.
#[derive(Debug, Clone, Copy)]
struct Cell {
    /// The transform size of the plane.
    tx: u8,
    /// Whether its block has a residual: its transforms' edges are filtered then.
    coded: bool,
    /// The low bits of `x` and of `y`, in luma samples, that are 0 at an edge of its block:
    /// the block's sizes are powers of two.
    masks: [usize; 2],
}

/// The edges of a plane of a superblock.
#[derive(Debug, Clone, Copy, Default)]
struct Worded {
    /// The level of each block of 8 by 8 samples, by row; 0 where it isn't filtered.
    level: [[u8; 8]; 8],
    /// How far the filter of each block's edges reaches ([`Edges::reach`]): for the vertical
    /// ones and the horizontal ones, that at its start and that within it, by row of blocks.
    reach: [[[[u8; 8]; 8]; 2]; 2],
}

/// Finds the edges of `plane` of the superblock at (`row`, `col`), in 8x8 blocks.
fn as_worded(
    grid: &Grid,
    cells: &Cells<'_>,
    plane: usize,
    sub: [usize; 2],
    place: [usize; 2],
) -> Worded {
    let [row, col] = place;
    let [sx, sy] = if plane > 0 { sub } else { [0, 0] };
    let (rows, cols) = (grid.rows, grid.cols);
    let mut found = Worded::default();
    for cy in 0..8 >> sy {
        for cx in 0..8 >> sx {
            let Some(mi) = row_of(cells, cy << sy).get(cx << sx).copied().flatten() else {
                continue;
            };
            let size = usize::from(mi.size);
            let tx = if plane > 0 {
                uv_tx_size(size, mi.tx_size, sub)
            } else {
                mi.tx_size
            };
            // In a plane of half the size a block's edges are those of 16 by 16 at least.
            let size_in = |s: usize| if s == 0 { size } else { size.max(BLOCK_16X16) };
            let coded = !mi.is_inter() || !mi.skip;
            let cell = Cell {
                tx,
                coded,
                masks: [
                    8 * idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, size_in(sx)) - 1,
                    8 * idx(&t::NUM_8X8_BLOCKS_HIGH_LOOKUP, size_in(sy)) - 1,
                ],
            };
            if let Some(levels) = found.level.get_mut(cy) {
                put(levels, cx, mi.level);
            }
            // No edge lies within its 8 samples without a residual or with transforms of
            // 8 by 8 samples or more.
            let halves = if coded && tx == 0 { 2 } else { 1 };
            for (pass, reaches) in found.reach.iter_mut().enumerate() {
                for (e, reaches) in reaches.iter_mut().enumerate().take(halves) {
                    let (ex, ey) = if pass == 0 { (e, 0) } else { (0, e) };
                    let x = (col + (cx << sx)) * 8 + ex * (4 << sx);
                    let y = (row + (cy << sy)) * 8 + ey * (4 << sy);
                    if x >= cols * 8 || y >= rows * 8 || pair(&[x, y], pass) == 0 {
                        continue;
                    }
                    if pass == 1 && sx == 1 && cols % 2 == 1 && e == 1 && x + 8 >= cols * 8 {
                        continue;
                    }
                    let edge = Edge {
                        pass,
                        edge: if pass == 0 { 2 * cx + e } else { 2 * cy + e },
                        x,
                        y,
                    };
                    if let Some(size) = filter_size(&cell, edge, [sx, sy], grid)
                        && let Some(reaches) = reaches.get_mut(cy)
                    {
                        put(reaches, cx, size + 1);
                    }
                }
            }
        }
    }
    found
}

/// An edge of a block of 8 by 8 samples of a plane: which pass it is filtered in, and where
/// it is.
#[derive(Debug, Clone, Copy)]
struct Edge {
    /// 0 for vertical edges, 1 for horizontal ones.
    pass: usize,
    /// `edge`: its place across the superblock, in steps of 4 samples of the plane.
    edge: usize,
    /// `x` and `y` of its first sample, in luma samples.
    x: usize,
    y: usize,
}

/// The filter size an edge is filtered with at most (8.8.2, 8.8.3), none where it
/// isn't filtered. `sub` is the plane's subsampling.
fn filter_size(cell: &Cell, e: Edge, [sx, sy]: [usize; 2], grid: &Grid) -> Option<u8> {
    let tx = cell.tx;
    let block_edge = pair(&[e.x, e.y], e.pass) & pair(&cell.masks, e.pass) == 0;
    let tx_edge = e.edge & ((1 << tx) - 1) == 0;
    if !(block_edge || (tx_edge && cell.coded)) {
        return None;
    }
    let base = if tx == 0 && e.edge.is_multiple_of(8) {
        1
    } else {
        tx.min(2)
    };
    let at_end = (e.pass == 0 && sx == 1 && e.x >> 3 == grid.cols - 1)
        || (e.pass == 1 && sy == 1 && e.y >> 3 == grid.rows - 1);
    Some(if base == 2 && at_end { 1 } else { base })
}

/// Fills `size` by `size` blocks from (`r`, `c`) of `cells` with blocks as a partition of
/// a superblock gives them, chosen by `next`.
fn split(cells: &mut [[Mi; 8]; 8], next: &mut impl FnMut() -> usize, [r, c]: [usize; 2], n: usize) {
    let half = n / 2;
    // The sizes in `BLOCK_*` order: a square, and before it the two halves of it.
    let whole = BLOCK_8X8 + 3 * n.trailing_zeros() as usize;
    let kind = next() % 4;
    let blocks: &[(usize, usize, usize)] = match kind {
        _ if n == 1 => &[(whole - next() % 4, 0, 0)],
        0 => &[(whole, 0, 0)],
        1 => &[(whole - 1, 0, 0), (whole - 1, half, 0)],
        2 => &[(whole - 2, 0, 0), (whole - 2, 0, half)],
        _ => {
            for (dr, dc) in [(0, 0), (0, half), (half, 0), (half, half)] {
                split(cells, next, [r + dr, c + dc], half);
            }
            return;
        }
    };
    for &(size, dr, dc) in blocks {
        let mi = Mi {
            size: size as u8,
            tx_size: at(&t::MAX_TXSIZE_LOOKUP, size).min((next() % 4) as u8),
            level: [0, 1, 20, 63][next() % 4],
            skip: next().is_multiple_of(2),
            ref_frame: [(next() % 2) as i8, -1],
            ..Mi::default()
        };
        let (w, h) = (
            idx(&t::NUM_8X8_BLOCKS_WIDE_LOOKUP, size),
            idx(&t::NUM_8X8_BLOCKS_HIGH_LOOKUP, size),
        );
        for row in cells.iter_mut().skip(r + dr).take(h) {
            row.iter_mut()
                .skip(c + dc)
                .take(w)
                .for_each(|cell| *cell = mi);
        }
    }
}

#[test]
fn a_block_s_edges_are_those_found_one_by_one() {
    assert_eq!(BLOCK_8X8 + 9, BLOCK_64X64);
    let mut seed = 0x0E1D_6E5E_ED00_0BADu64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 33) as usize
    };
    for round in 0..if cfg!(miri) { 40 } else { 20000 } {
        let mut cells = [[Mi::default(); 8]; 8];
        split(&mut cells, &mut next, [0, 0], 8);
        // The superblock may be the frame's first and may be cut by its end.
        let place = [next() % 2 * 8, next() % 2 * 8];
        let [rows, cols] = place.map(|p| p + 1 + (next() % 16).min(11));
        let held: [&[Mi]; 8] = std::array::from_fn(|r| {
            let n = if place[0] + r < rows {
                cols - place[1]
            } else {
                0
            };
            &cells[r][..n.min(8)]
        });
        let filtered: Cells<'_> = std::array::from_fn(|r| {
            std::array::from_fn(|c| held[r].get(c).filter(|mi| mi.level > 0))
        });
        let grid = Grid { rows, cols };
        for (plane, edges) in Edges::of(&held, place, [rows, cols]).iter().enumerate() {
            let wanted = as_worded(&grid, &filtered, plane, [1, 1], place);
            let of = |rows: &[u64; 8]| rows.map(u64::to_le_bytes);
            assert_eq!(
                edges.reach.each_ref().map(|p| p.each_ref().map(of)),
                wanted.reach,
                "round {round}, plane {plane}, {place:?} of {rows} by {cols}"
            );
            for (r, levels) in of(&edges.level).iter().enumerate() {
                for (c, &level) in levels.iter().enumerate() {
                    // A block's level matters where it has an edge.
                    let used = wanted.reach.iter().flatten().any(|e| e[r][c] > 0);
                    assert!(!used || level == wanted.level[r][c], "round {round}");
                }
            }
        }
    }
}
