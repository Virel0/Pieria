use crate::coeffs::Frame;
use crate::frame::{Block, Grid, Inter, inter_mode};
use crate::write::TileWriter;

/// An 8 × 8 NEWMV block without residual at row 0, column `c`, with vector `mv`.
fn new_mv(c: usize, mv: [i32; 2]) -> Block {
    Block {
        r: 0,
        c,
        bsl: 1,
        skip: true,
        y_mode: inter_mode::NEWMV,
        inter: Some(Inter {
            mode: inter_mode::NEWMV,
            ref_mv_idx: 0,
            mv,
        }),
        ..Block::default()
    }
}

#[test]
fn a_vector_past_the_range_is_refused_even_when_its_difference_codes() {
    // A wide frame, so the stack doesn't clamp the left neighbour's vector: the block at
    // column 2 predicts from [0, 8000], and [0, 18000] differs from it by a codable 10000
    // but breaks is_mv_valid.
    let mut grid = Grid::new(1024, 4);
    let (left, block) = (new_mv(0, [0, 8000]), new_mv(2, [0, 18000]));
    grid.store(&left);
    grid.store(&block);
    let frame = Frame {
        mi_cols: 1024,
        mi_rows: 4,
        qindex: 100,
    };
    let mut tile = TileWriter::new(&grid, frame, usize::MAX, true);
    tile.block(&left).unwrap();
    assert!(tile.block(&block).is_err());
    // Within the range, the same difference codes.
    let mut grid = Grid::new(1024, 4);
    let block = new_mv(2, [0, 16000]);
    grid.store(&left);
    grid.store(&block);
    let mut tile = TileWriter::new(&grid, frame, usize::MAX, true);
    tile.block(&left).unwrap();
    assert!(tile.block(&block).is_ok());
}
