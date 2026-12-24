use super::*;

fn grid(width: usize, height: usize, pool: &Pool<u16>) -> Grid<u16> {
    Grid::pooled(width, height, &Limits::default(), pool).unwrap()
}

/// Each value its place, counted from 1.
fn number(grid: &mut Grid<u16>, [width, height]: [usize; 2]) {
    for y in 0..height {
        for x in 0..width {
            grid.each(x, y, 1, 1, |v| *v = (y * width + x + 1) as u16);
        }
    }
}

#[test]
fn a_grid_lets_go_the_rows_before_one_and_keeps_the_rest() {
    let pool = Pool::default();
    // Three bands, the last of 10 rows.
    let mut g = grid(5, 2 * BAND + 10, &pool);
    number(&mut g, [5, 2 * BAND + 10]);
    let at = |y: usize| (y * 5 + 1) as u16;
    g.release(BAND - 1, &pool);
    assert_eq!(g.get(0, 0), 1, "a band with a row still read stays whole");
    g.release(BAND, &pool);
    assert!(g.row(0).is_empty() && g.row(BAND - 1).is_empty());
    assert_eq!((g.get(0, 0), g.get(0, BAND)), (0, at(BAND)));
    g.release(2 * BAND + 9, &pool);
    assert_eq!((g.get(0, BAND), g.get(0, 2 * BAND)), (0, at(2 * BAND)));
    g.release(usize::MAX, &pool);
    assert!((0..2 * BAND + 10).all(|y| g.row(y).is_empty()));
    // What comes back holds nothing of the frame before.
    let again = grid(5, 2 * BAND + 10, &pool);
    assert!((0..2 * BAND + 10).all(|y| again.row(y) == [0; 5]));
}

#[test]
fn a_part_of_a_grid_keeps_the_places_of_the_whole() {
    let pool = Pool::default();
    let mut part = grid(4, 3, &pool).starting_at(8, 100);
    // A block may reach past the part, and its rows start before it.
    part.each(8, 90, 200, 200, |v| *v += 1);
    part.each(10, 101, 100, 1, |v| *v += 1);
    assert_eq!(part.row(100), [1, 1, 1, 1]);
    assert_eq!(part.row(101), [1, 1, 2, 2]);
    for (x, y) in [(7, 100), (12, 100), (8, 99), (8, 103), (0, 0)] {
        assert_eq!(part.get(x, y), 0, "({x}, {y})");
    }
    assert!(part.row(99).is_empty() && part.row(103).is_empty());
    let mut whole = grid(16, 110, &pool);
    whole.each(0, 0, 16, 110, |v| *v = 7);
    whole.copy_from(&part, |to, &from| *to = from);
    let row = |y: usize| whole.row(y)[7..13].to_vec();
    assert_eq!(row(99), [7; 6]);
    assert_eq!(row(101), [7, 1, 1, 2, 2, 7]);
    assert_eq!(row(103), [7; 6]);
}

#[test]
fn a_subsampled_planes_values_lie_at_the_luma_places_they_cover() {
    let set = |sub: [usize; 2]| {
        let mut g = grid(6, 4, &Pool::default());
        g.spread([2, 0], [2, 1], sub, |v| *v = 1);
        let rows = (0..4).map(|y| g.row(y).to_vec());
        rows.collect::<Vec<_>>()
    };
    let none = vec![0; 6];
    let two = |first: Vec<u16>| vec![first, none.clone(), none.clone(), none.clone()];
    assert_eq!(set([0, 0]), two(vec![0, 0, 1, 1, 0, 0]));
    assert_eq!(set([1, 1]), two(vec![0, 0, 1, 0, 1, 0]));
}
