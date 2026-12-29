use super::*;

const B: Lists = Lists {
    kind: Kind::B,
    order: 4,
    refs: [0, 8],
};

/// The merge candidates with no motion of another picture's.
fn merge(
    lists: &Lists,
    cell: &impl Fn(isize, isize) -> Cell,
    at: [usize; 2],
    n: usize,
    most: usize,
) -> Vec<Motion> {
    super::merge(lists, cell, &|_| None, at, n, most)
}

/// The predictors, the same way.
fn predictors(
    lists: &Lists,
    cell: &impl Fn(isize, isize) -> Cell,
    at: [usize; 2],
    n: usize,
    list: usize,
) -> [Mv; 2] {
    super::predictors(lists, cell, &|_| None, at, n, list)
}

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

/// What stands for the picture at order count 8 of a slice of [`B`], predicted from the ones
/// at 0 and 16, with `motion` at each multiple of 16.
fn past(motion: &dyn Fn([usize; 2]) -> Motion) -> Past<'_> {
    Past {
        lists: Lists {
            kind: Kind::B,
            order: 8,
            refs: [0, 16],
        },
        motion,
        size: [128, 96],
        ctu_log2: 6,
    }
}

#[test]
fn a_vector_in_time_comes_from_the_block_past_the_corner_or_the_one_in_the_middle() {
    // Each block's vector says where it is.
    let all = |[x, y]: [usize; 2]| Motion {
        mv: [[x as i16, y as i16], [0; 2]],
        refs: [0, -1],
    };
    // The picture at 8 points 8 back, and into list 1 the slice points 4 ahead.
    let get = |at, n| past(&all).vector(&B, 1, at, n);
    assert_eq!(get([16, 32], 16), Some([-16, -24]));
    assert_eq!(get([24, 40], 8), Some([-16, -24]));
    // Not past the row of coding tree blocks, the picture's side or its last line.
    assert_eq!(get([16, 48], 16), Some([-8, -24]));
    assert_eq!(get([112, 32], 16), Some([-56, -16]));
    assert_eq!(get([16, 80], 16), Some([-8, -40]));
    // An intra block there: the middle again. Intra blocks everywhere: none.
    let some = |at: [usize; 2]| {
        if at == [32, 48] {
            Motion::NONE
        } else {
            all(at)
        }
    };
    assert_eq!(past(&some).vector(&B, 1, [16, 32], 16), Some([-8, -16]));
    let none = |_: [usize; 2]| Motion::NONE;
    assert_eq!(past(&none).vector(&B, 1, [16, 32], 16), None);
}

#[test]
fn a_block_with_two_vectors_gives_the_one_the_specification_picks() {
    let two = |_: [usize; 2]| Motion {
        mv: [[80, 0], [40, 0]],
        refs: [0, 0],
    };
    // A picture of the slice's comes after it, so list 0's, from 8 back, is taken for both.
    assert_eq!(past(&two).vector(&B, 0, [0, 0], 16), Some([40, 0]));
    assert_eq!(past(&two).vector(&B, 1, [0, 0], 16), Some([-40, 0]));
    // None does: each list's own, list 1's from 8 ahead.
    let after = Lists { order: 9, ..B };
    assert_eq!(past(&two).vector(&after, 1, [0, 0], 16), Some([-5, 0]));
}

#[test]
fn motion_in_time_comes_after_the_neighbours() {
    let left = inter([[4, 0], [0; 2]], [0, -1]);
    let cell = |x: isize, _: isize| if x == 31 { left } else { Cell::NONE };
    let past = |list: usize| [Some([2, 2]), None][list];
    let zero = [0; 2];
    let found = super::merge(&B, &cell, &past, [32, 32], 16, 3);
    let from_past = Motion {
        mv: [[2, 2], zero],
        refs: [0, -1],
    };
    assert_eq!(found[..2], [left.motion, from_past]);
    // A second predictor where the neighbours give one, and none where they give two.
    let get = |cell: &dyn Fn(isize, isize) -> Cell, list| {
        super::predictors(&B, &|x, y| cell(x, y), &past, [32, 32], 16, list)
    };
    assert_eq!(get(&cell, 0), [[4, 0], [2, 2]]);
    assert_eq!(get(&cell, 1), [[-4, 0], zero]);
    let above = inter([[8, 8], [0; 2]], [0, -1]);
    let both = |x: isize, _: isize| if x == 31 { left } else { above };
    assert_eq!(get(&both, 0), [[4, 0], [8, 8]]);
}
