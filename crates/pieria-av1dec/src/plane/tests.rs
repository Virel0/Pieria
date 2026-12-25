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

/// A plane of `width` by `height` whose samples are their line's number, counted from 1.
fn numbered(width: usize, height: usize) -> Plane<u8> {
    let mut plane = Plane::of(width, height, 0u8, &Limits::default()).unwrap();
    for y in 0..height {
        plane.row_mut(0, y, width).fill(y as u8 + 1);
    }
    plane
}

#[test]
fn a_band_holds_its_own_lines_and_reads_the_one_above_as_it_is_handed_down() {
    let mut plane = numbered(6, 10);
    let mut bands = plane.bands(4, &Limits::default()).unwrap();
    assert_eq!(bands.len(), 3, "of 4, 4 and 2 lines");
    assert!(plane.row(0, 0, 6).is_empty(), "the plane keeps no line");
    let [first, second, third] = &mut bands[..] else {
        panic!("three bands");
    };
    // Lines are where they were in the plane, and only a band's own are there.
    assert_eq!((second.row(1, 4, 9), second.get(5, 7)), (&[5; 5][..], 8));
    assert!(second.row(0, 8, 6).is_empty() && second.row(0, 2, 6).is_empty());
    second.row_mut(0, 3, 6).fill(99);
    second.row_mut(0, 8, 6).fill(99);
    assert_eq!(first.get(0, 3), 4);
    // The line above comes as the band above hands it down, changed since or not.
    assert!(second.row(0, 3, 6).is_empty());
    first.row_mut(0, 3, 3).fill(40);
    first.hand_down(2);
    first.row_mut(0, 3, 6).fill(50);
    assert_eq!(second.row(0, 3, 6), [40, 40]);
    assert_eq!((second.get(1, 3), second.get(2, 3)), (40, 0));
    first.hand_down(usize::MAX);
    assert_eq!(second.row(1, 3, 3), [40, 50, 50]);
    assert_eq!(second.row(4, 3, 9), [50, 50]);
    // The first band has none above, and the last hands none down.
    assert!(first.row(0, 4, 6).is_empty());
    third.hand_down(6);
    assert_eq!(
        third.row(0, 7, 6),
        [] as [u8; 0],
        "not before the band above hands it"
    );
}

#[test]
fn a_plane_takes_its_bands_back_in_order_with_what_was_painted() {
    let mut plane = numbered(3, 5);
    let shared = plane.data.shared();
    let mut bands = plane.bands(2, &Limits::default()).unwrap();
    bands[1].row_mut(0, 2, 3).fill(30);
    let last = bands.pop().unwrap();
    let second = bands.pop().unwrap();
    let first = bands.pop().unwrap();
    assert!(!plane.join(last.clone()), "a copy is no band of the plane");
    assert!(plane.join(first));
    assert_eq!(
        (plane.row(0, 1, 3), plane.row(0, 2, 3)),
        (&[2; 3][..], &[][..])
    );
    // Lines are final as far as the bands are back.
    plane.publish(5);
    assert_eq!(shared.filled(), [1, 1, 1, 2, 2, 2]);
    assert!(plane.join(second) && plane.join(last));
    assert_eq!(
        (plane.row(0, 2, 3), plane.row(0, 4, 3)),
        (&[30; 3][..], &[5; 3][..])
    );
    plane.publish(5);
    assert_eq!(shared.filled().len(), 15);
    // A plane with no sample has no band.
    let mut none = Plane::<u8>::default();
    assert!(none.bands(4, &Limits::default()).unwrap().is_empty());
}
