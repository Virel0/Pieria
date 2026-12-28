use super::*;

fn edge_of(n: usize, sample: impl Fn(isize, isize) -> u16) -> Edge {
    let mut edge = Edge::new(n);
    edge.line[Edge::CORNER] = sample(-1, -1);
    for k in 0..2 * n {
        edge.line[Edge::CORNER - 1 - k] = sample(-1, k as isize);
        edge.line[Edge::CORNER + 1 + k] = sample(k as isize, -1);
    }
    edge
}

#[test]
fn the_pure_modes_repeat_the_samples_beside_the_block() {
    // Above the block 102 + 3x, to its left 97 - 2y, and 99 at the corner.
    let around = |x: isize, y: isize| (100 + 3 * x - 2 * y) as u16;
    for n in [4, 8, 16, 32] {
        let edge = edge_of(n, around);
        let mut out = vec![0u16; n * n];
        let mut check = |mode: u8, expect: &dyn Fn(isize, isize) -> u16| {
            // Chroma has no smoothing of the first line or column.
            edge.predict(mode, (false, 8), &mut out);
            for (i, &v) in out.iter().enumerate() {
                let (x, y) = ((i % n) as isize, (i / n) as isize);
                assert_eq!(v, expect(x, y), "mode {mode} of {n} at {x},{y}");
            }
        };
        check(VERTICAL, &|x, _| around(x, -1));
        check(HORIZONTAL, &|_, y| around(-1, y));
        // Along the diagonals: down from the right, up from the left, and from the corner.
        check(34, &|x, y| around(x + y + 1, -1));
        check(2, &|x, y| around(-1, x + y + 1));
        check(18, &|x, y| {
            if x >= y {
                around(x - y - 1, -1)
            } else {
                around(-1, y - x - 1)
            }
        });
    }
}

#[test]
fn flat_surroundings_predict_a_flat_block() {
    for n in [4usize, 8, 16, 32] {
        let mut out = vec![0u16; n * n];
        let flat = edge_of(n, |_, _| 77);
        let smoothed = flat.smoothed(8);
        for mode in 0..35 {
            flat.predict(mode, (true, 8), &mut out);
            assert!(out.iter().all(|&v| v == 77), "mode {mode} of {n}");
        }
        assert!(
            smoothed.line[Edge::CORNER - 2 * n..=Edge::CORNER + 2 * n]
                .iter()
                .all(|&v| v == 77)
        );
        // The planar mode stays between the samples it is made from.
        let slope = edge_of(n, |x, y| (300 + 4 * x + 2 * y) as u16);
        slope.predict(PLANAR, (true, 10), &mut out);
        let most = 300 + 4 * n as u16;
        assert!(
            out.iter()
                .all(|&v| (294..=most + 2 * n as u16).contains(&v))
        );
    }
}

#[test]
fn the_mean_mode_smooths_lumas_first_line_and_column() {
    let edge = edge_of(8, |x, y| {
        if y < 0 {
            100
        } else if x < 0 {
            60
        } else {
            0
        }
    });
    let mut out = vec![0u16; 64];
    edge.predict(DC, (true, 8), &mut out);
    assert_eq!((out[0], out[1], out[8], out[9]), (80, 85, 75, 80));
    edge.predict(DC, (false, 8), &mut out);
    assert!(out.iter().all(|&v| v == 80));
}

#[test]
fn samples_that_are_not_there_take_their_neighbours() {
    let mut there = [false; 129];
    let mut edge = Edge::new(8);
    edge.substitute(&there, 10);
    assert!(edge.line.iter().all(|&v| v == 512));
    // Only the samples above the block: the left side and the corner take the first of them,
    // and those past the last take it.
    for k in 0..8 {
        edge.line[Edge::CORNER + 1 + k] = 10 + k as u16;
        there[Edge::CORNER + 1 + k] = true;
    }
    edge.substitute(&there, 10);
    assert!(
        edge.line[Edge::CORNER - 16..=Edge::CORNER]
            .iter()
            .all(|&v| v == 10)
    );
    assert!(
        edge.line[Edge::CORNER + 9..=Edge::CORNER + 16]
            .iter()
            .all(|&v| v == 17)
    );
    assert_eq!(edge.line[Edge::CORNER + 8], 17);
}

#[test]
fn which_modes_filter_follows_the_block_size() {
    let filtered = |n: usize| (0..35).filter(|&m| Edge::smooths(n, m)).count();
    // Blocks of 8: the planar mode and the three diagonals; of 16: all but the mean and the
    // pure modes with their nearest; of 32: all but the mean and the pure modes.
    assert_eq!([4, 8, 16, 32].map(filtered), [0, 4, 28, 32]);
    assert!(Edge::smooths(8, PLANAR) && Edge::smooths(8, 2) && Edge::smooths(8, 18));
    assert!(!Edge::smooths(32, DC) && !Edge::smooths(32, VERTICAL) && !Edge::smooths(16, 11));
}

#[test]
fn the_likeliest_modes_are_the_specifications() {
    assert_eq!(likely(DC, DC), [PLANAR, DC, VERTICAL]);
    assert_eq!(likely(PLANAR, PLANAR), [PLANAR, DC, VERTICAL]);
    assert_eq!(likely(10, 10), [10, 9, 11]);
    assert_eq!(likely(2, 2), [2, 33, 3]);
    assert_eq!(likely(34, 34), [34, 33, 3]);
    assert_eq!(likely(10, 26), [10, 26, PLANAR]);
    assert_eq!(likely(PLANAR, 26), [PLANAR, 26, DC]);
    assert_eq!(likely(PLANAR, DC), [PLANAR, DC, VERTICAL]);
    assert_eq!(chroma_mode(10, 4), 10);
    assert_eq!(
        [0, 1, 2, 3].map(|c| chroma_mode(26, c)),
        [PLANAR, 34, HORIZONTAL, DC]
    );
}
