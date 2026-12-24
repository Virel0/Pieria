use super::*;

fn map_of(rows: &[&[u8]]) -> Vec<u8> {
    let mut map = vec![0; 64 * 64];
    for (r, row) in rows.iter().enumerate() {
        map[r * MAP_STRIDE..r * MAP_STRIDE + row.len()].copy_from_slice(row);
    }
    map
}

#[test]
fn the_colour_order_puts_the_neighbours_first() {
    // Left and above both colour 2, above left colour 1: scores 4 for 2 and 1 for 1.
    let map = map_of(&[&[1, 2], &[2, 0]]);
    let (order, ctx) = color_context(&map, 1, 1, 4);
    assert_eq!(&order[..4], &[2, 1, 0, 3]);
    // The hash is 4 * 1 + 1 * 2, which the specification's table maps to context 3.
    assert_eq!(ctx, usize::try_from(PALETTE_COLOR_CONTEXT[6]).unwrap());
}

#[test]
fn the_first_row_has_only_a_left_neighbour() {
    let map = map_of(&[&[3, 0]]);
    let (order, ctx) = color_context(&map, 0, 1, 4);
    assert_eq!(&order[..4], &[3, 0, 1, 2]);
    assert_eq!(ctx, usize::try_from(PALETTE_COLOR_CONTEXT[2]).unwrap());
}
