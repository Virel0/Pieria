use super::*;
use crate::boolean::BoolDecoder;
use crate::craft::{Rng, Taste, Writer};
use crate::tables::DEFAULT_COEF_PROBS;

/// The steps the tests multiply by.
const STEPS: Steps = Steps {
    y: [2, 3],
    y2: [5, 7],
    uv: [11, 13],
};

#[test]
fn a_block_s_coefficients_land_where_the_zig_zag_puts_them() {
    let tables = Tables::new(&DEFAULT_COEF_PROBS);
    let Tables([.., whole]) = &tables;
    let mut w = Writer::new(Rng::new(1), Taste::default());
    // -1 at place 0, 0 at 1, 70 at 2 and then the end.
    let p = &whole[0];
    for (p, bit) in [(p[0], true), (p[1], true), (p[2], false), (128, true)] {
        w.put(p, bit);
    }
    let p = &whole[3 + 1];
    w.put(p[0], true);
    w.put(p[1], false);
    // After a 0 the end isn't asked for. 70 is in the last class, 3 past its least.
    let p = &whole[2 * 3];
    for (p, bit) in [(p[1], true), (p[2], true), (p[3], true), (p[6], true)] {
        w.put(p, bit);
    }
    w.put(p[8], true);
    w.put(p[10], true);
    for (i, &p) in CLASSES[5].1.iter().enumerate() {
        w.put(p, i >= 9);
    }
    w.put(128, false);
    w.put(whole[3 * 3 + 2][0], false);
    let data = w.finish();
    let mut out = [0; 16];
    let end = block(
        &mut BoolDecoder::new(&data),
        whole,
        (0, 0),
        STEPS.y,
        &mut out,
    );
    assert_eq!(end, 3);
    let mut want = [0; 16];
    (want[0], want[4]) = (-2, 210);
    assert_eq!(out, want);
}

#[test]
fn a_macroblock_without_coefficients_keeps_what_is_known_of_the_last_second_order_block() {
    let full = Edge {
        y: [1; 4],
        u: [1; 2],
        v: [1; 2],
        y2: 1,
    };
    let (mut above, mut left) = (full, full);
    Coefs::skip((&mut above, &mut left), false);
    assert_eq!((above.y, above.y2, left.y2), ([0; 4], 1, 1));
    Coefs::skip((&mut above, &mut left), true);
    assert_eq!((above.y2, left.y2), (0, 0));
}

#[test]
fn data_that_ran_out_ends_every_block_it_can() {
    let tables = Tables::new(&DEFAULT_COEF_PROBS);
    let mut coefs = Coefs::default();
    let mut bits = BoolDecoder::new(&[]);
    let (mut above, mut left) = (Edge::default(), Edge::default());
    let edges = (&mut above, &mut left);
    assert!(!coefs.read(&mut bits, &tables, edges, &STEPS, true));
    assert!(bits.overrun());
    assert_eq!(coefs.blocks, [[0; 16]; 24]);
}
