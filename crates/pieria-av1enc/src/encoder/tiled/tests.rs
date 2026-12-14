use super::Update;
use crate::cdf::Cdfs;

/// Offers tiles of `lens` bytes in the order `order`, each with CDFs marked by its number.
fn choose(lens: &[usize], order: &[usize]) -> (usize, Option<u16>) {
    let mut update = Update::default();
    for &n in order {
        let mut cdfs = Cdfs::new(0);
        cdfs.skip[0] = n as u16;
        update.offer(n, lens[n], Some(cdfs));
    }
    let (id, cdfs) = update.finish();
    (id, cdfs.map(|c| c.skip[0]))
}

#[test]
fn the_update_tile_is_the_largest_and_keeps_its_own_cdfs_in_any_order() {
    let lens = [10, 40, 25, 40, 5];
    for order in [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0], [2, 3, 0, 4, 1]] {
        // Tiles 1 and 3 tie: the first wins, with its own CDFs, whatever came first.
        assert_eq!(choose(&lens, &order), (1, Some(1)), "{order:?}");
    }
    assert_eq!(choose(&[7], &[0]), (0, Some(0)));
    let mut none = Update::default();
    none.offer(0, 3, None);
    none.offer(1, 9, None);
    assert_eq!(none.finish().0, 1);
}
