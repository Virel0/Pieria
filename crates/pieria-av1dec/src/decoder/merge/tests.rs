use pieria_core::Limits;

use super::*;
use crate::craft::test_frame;

/// Four tiles of 32 by 32 samples in a frame of 64 by 64.
fn bounds(number: usize) -> Bounds {
    let (row, col) = (number / 2 * 8, number % 2 * 8);
    Bounds {
        row_start: row,
        row_end: row + 8,
        col_start: col,
        col_end: col + 8,
    }
}

/// What reading tile `number` of `f` left, each of its blocks holding `number + 1`.
fn part(f: &FrameCtx<'_>, number: usize, end: End, pool: &Pool<Mi>) -> Part {
    let at = bounds(number);
    let (mut mi, mut cdef_idx, lr) = part_grids(f, at, &Limits::default(), pool).unwrap();
    // A block may reach past its tile, into the margin at the frame's edges alone.
    mi.each(at.col_start, at.row_start, 16, 16, |m| {
        m.segment_id = number as u8 + 1;
    });
    cdef_idx.each(at.col_start / 16, at.row_start / 16, 1, 1, |v| {
        *v = number as i8 + 1;
    });
    Part {
        tape: Tape::default(),
        mi,
        cdef_idx,
        lr,
        end,
        tools: Tools::default(),
    }
}

#[test]
fn each_tile_fills_its_own_part_of_the_frame() {
    test_frame(|f| {
        let pool = Pool::default();
        let ends = [End::Well, End::Past, End::Untidy, End::Well];
        let parts = ends.iter().enumerate();
        let parts = parts.map(|(number, &end)| part(f, number, end, &pool));
        let left = merge(f, parts.collect(), bounds, &Limits::default(), &pool).unwrap();
        for (row, col, tile) in [
            (0, 0, 1),
            (7, 7, 1),
            (0, 8, 2),
            (7, 15, 2),
            (8, 7, 3),
            (15, 0, 3),
            (8, 8, 4),
            (15, 15, 4),
            // The margins right of the frame and below it.
            (7, 16, 2),
            (15, 23, 4),
            (16, 7, 3),
            (23, 8, 4),
            (24, 24, 0),
        ] {
            assert_eq!(left.mi.get(col, row).segment_id, tile, "row {row}, {col}");
        }
        // The damaged tile is not painted; its blocks are filtered as they were read.
        let kept: Vec<bool> = left.tapes.iter().map(Option::is_some).collect();
        assert_eq!(kept, [true, false, true, true]);
        let found = &left.found;
        assert_eq!((found.damaged_tiles, found.untidy_tiles), (1, 1));
        assert_eq!(found.concealed_blocks, 1);
    });
}

#[test]
fn one_tile_keeps_the_grids_it_was_read_into() {
    test_frame(|f| {
        let (limits, pool) = (Limits::default(), Pool::default());
        let (mut mi, cdef_idx) = grids(f.mi_cols, f.mi_rows, &limits, &pool).unwrap();
        mi.each(3, 4, 1, 1, |m| m.segment_id = 5);
        let only = Part {
            tape: Tape::default(),
            mi,
            cdef_idx,
            lr: LrUnits::default(),
            end: End::Past,
            tools: Tools::default(),
        };
        let left = merge(f, vec![only], bounds, &limits, &pool).unwrap();
        assert_eq!(left.mi.get(3, 4).segment_id, 5);
        assert!(matches!(left.tapes[..], [None]));
        assert_eq!(left.found.damaged_tiles, 1);
    });
}
