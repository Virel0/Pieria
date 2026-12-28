use super::*;

const B: Lists = Lists {
    kind: Kind::B,
    order: 4,
    refs: [0, 8],
};

fn inter(mv: [Mv; 2], refs: [i8; 2]) -> Cell {
    Cell {
        log2: 3,
        intra: None,
        skip: false,
        coded: false,
        qp: 30,
        motion: Motion { mv, refs },
    }
}

#[test]
fn a_block_with_no_neighbours_merges_with_no_motion() {
    let none = |_: isize, _: isize| Cell::NONE;
    let zero = Motion {
        mv: [[0; 2]; 2],
        refs: [0, 0],
    };
    assert_eq!(merge(&B, &none, [64, 64], 16, 3), [zero; 3]);
    let p = Lists { kind: Kind::P, ..B };
    assert_eq!(
        merge(&p, &none, [0, 0], 8, 2),
        [Motion {
            refs: [0, -1],
            ..zero
        }; 2]
    );
    assert_eq!(predictors(&B, &none, [64, 64], 16, 1), [[0; 2]; 2]);
}

#[test]
fn neighbours_come_in_the_order_of_the_specification_and_once() {
    // The block of 16 at (32, 32): left at (31, 47), above at (47, 31), above right at
    // (48, 31), below left at (31, 48), above left at (31, 31).
    let left = inter([[4, 0], [0; 2]], [0, -1]);
    let above = inter([[0; 2], [-8, 4]], [-1, 0]);
    let cell = |x: isize, y: isize| match (x, y) {
        (31, 47) => left,
        (47, 31) | (48, 31) => above,
        (31, 31) => left,
        _ => Cell::NONE,
    };
    let found = merge(&B, &cell, [32, 32], 16, 5);
    // The one above right and the one above left are the same as others, so the third pairs
    // the first's list 0 with the second's list 1, and no motion fills the rest.
    let paired = Motion {
        mv: [[4, 0], [-8, 4]],
        refs: [0, 0],
    };
    let zero = Motion {
        mv: [[0; 2]; 2],
        refs: [0, 0],
    };
    assert_eq!(found, [left.motion, above.motion, paired, zero, zero]);
    // Into list 0 the left one's vector is taken as it is; the ones above point into the
    // other picture, and are scaled only where nothing is to the left. Into list 1 the left
    // one's is turned round, as that picture is as far the other way.
    assert_eq!(predictors(&B, &cell, [32, 32], 16, 0), [[4, 0], [0, 0]]);
    assert_eq!(predictors(&B, &cell, [32, 32], 16, 1), [[-4, 0], [-8, 4]]);
    let above_only = |_: isize, y: isize| if y == 31 { above } else { Cell::NONE };
    assert_eq!(
        predictors(&B, &above_only, [32, 32], 16, 0),
        [[8, -4], [0, 0]]
    );
}

#[test]
fn vectors_scale_with_the_distance_in_time() {
    assert_eq!(scaled([8, -8], 4, 4), [8, -8]);
    assert_eq!(scaled([8, -8], 4, 2), [4, -4]);
    assert_eq!(scaled([8, -8], 2, 4), [16, -16]);
    assert_eq!(scaled([8, -8], 4, -4), [-8, 8]);
    assert_eq!(scaled([7, -7], 3, 1), [2, -2]);
    assert_eq!(scaled([32767, -32768], 1, 127), [32767, -32768]);
}
