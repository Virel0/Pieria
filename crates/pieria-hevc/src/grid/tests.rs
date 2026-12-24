use super::*;

#[test]
fn a_grid_holds_the_lines_still_needed() {
    let mut grid = Grid::<u8>::default();
    let limits = Limits::default();
    grid.reset(3, 9, &limits).unwrap();
    assert_eq!(grid.get(0, 0), 0, "no line is held yet");
    grid.cover(4);
    grid.each(0, 0, 9, 9, |v| *v = 5);
    grid.each(1, 3, 1, 1, |v| *v = 7);
    assert_eq!((grid.row(3), grid.get(0, 4)), (&[5, 7, 5][..], 0));
    // Lines let go stay until there is a need for more, whose values are the default.
    grid.let_go(3);
    assert_eq!(grid.get(1, 0), 5);
    grid.cover(6);
    assert_eq!((grid.get(1, 0), grid.row(2)), (0, &[][..]));
    assert_eq!((grid.row(3), grid.row(4)), (&[5, 7, 5][..], &[0; 3][..]));
    // Covering less changes nothing, and covering past the end stops there.
    grid.each(0, 5, 3, 1, |v| *v = 9);
    grid.cover(2);
    grid.cover(100);
    assert_eq!((grid.get(2, 5), grid.get(2, 8)), (9, 0));
    assert!(grid.row(9).is_empty());
    // The next picture's grid starts with nothing in it.
    grid.reset(3, 9, &limits).unwrap();
    grid.cover(9);
    assert!((0..9).all(|y| grid.row(y) == [0; 3]));
}
