use super::find;
use crate::frame::{Entry, Grid, inter_mode};

/// An inter block's entry: `size` as `Mi_Width_Log2`, coded with `mode` and `mv`.
fn inter(size: u8, mode: u8, mv: [i32; 2]) -> Entry {
    Entry {
        size,
        y_mode: mode,
        skip: false,
        inter: true,
        mv,
        written: true,
    }
}

fn written(grid: &Grid) -> impl Fn(usize, usize) -> bool + '_ {
    |r, c| grid.entry(r, c).written
}

#[test]
fn without_neighbours_the_stack_is_two_zero_vectors() {
    let grid = Grid::new(16, 16);
    let s = find(&grid, written(&grid), 0, 0, 2, false);
    assert_eq!(s.found, 0);
    assert_eq!((s.mv(0), s.mv(1)), ([0, 0], [0, 0]));
    assert_eq!((s.new_ctx, s.ref_ctx, s.zero_ctx), (0, 0, 0));
}

#[test]
fn neighbours_with_one_vector_make_one_heavy_candidate() {
    // A 16 × 16 block at 4, 4: an 8 × 8 NEWMV block left of it, 8 × 8 NEARESTMV blocks above,
    // all with the same vector.
    let mut grid = Grid::new(16, 16);
    grid.fill(0, 0, 4, inter(1, inter_mode::NEARESTMV, [8, -16]));
    grid.fill(0, 4, 4, inter(1, inter_mode::NEARESTMV, [8, -16]));
    grid.fill(4, 2, 2, inter(1, inter_mode::NEWMV, [8, -16]));
    grid.fill(6, 2, 2, inter(1, inter_mode::NEWMV, [8, -16]));
    let s = find(&grid, written(&grid), 4, 4, 2, false);
    assert_eq!(s.found, 1);
    assert_eq!(s.mv(0), [8, -16]);
    // Both sides match (CloseMatches 2) and a NEWMV neighbour was found: NewMvContext 4,
    // RefMvContext 5.
    assert_eq!((s.new_ctx, s.ref_ctx), (4, 5));
    assert_eq!(
        s.pred(inter_mode::NEARMV, 1),
        [0, 0],
        "the global vector fills in"
    );
}

#[test]
fn the_nearer_vector_sorts_first_and_odd_vectors_lose_their_last_bit() {
    let mut grid = Grid::new(32, 32);
    // Above: a 32-wide block with an odd vector; far left (column -3): another vector.
    grid.fill(4, 8, 8, inter(3, inter_mode::NEARMV, [3, -5]));
    grid.fill(12, 4, 4, inter(2, inter_mode::NEARESTMV, [40, 40]));
    let s = find(&grid, written(&grid), 12, 8, 1, false);
    assert_eq!(s.found, 2);
    assert_eq!(s.mv(0), [2, -4], "near and lowered to quarter samples");
    assert_eq!(s.mv(1), [40, 40]);
    // With high precision kept, the vector stays odd.
    let s = find(&grid, written(&grid), 12, 8, 1, true);
    assert_eq!(s.mv(0), [3, -5]);
}

#[test]
fn the_top_right_counts_only_once_coded() {
    let mut grid = Grid::new(16, 16);
    // Only the 8 × 8 block above and to the right of the block at 2, 0 holds a vector.
    let mut e = inter(1, inter_mode::NEARESTMV, [16, 16]);
    e.written = false;
    grid.fill(0, 2, 2, e);
    let s = find(&grid, written(&grid), 2, 0, 1, false);
    assert_eq!(s.found, 0);
    e.written = true;
    grid.fill(0, 2, 2, e);
    let s = find(&grid, written(&grid), 2, 0, 1, false);
    assert_eq!((s.found, s.mv(0)), (1, [16, 16]));
}

#[test]
fn candidates_are_clamped_near_the_frame() {
    // MV_BORDER (128) plus the block's height in eighths (64) past the top edge, at row 2.
    let mut grid = Grid::new(16, 16);
    grid.fill(0, 0, 2, inter(1, inter_mode::NEWMV, [-4000, 0]));
    let s = find(&grid, written(&grid), 2, 0, 1, false);
    assert_eq!(s.mv(0), [-2 * 32 - 128 - 64, 0]);
}
