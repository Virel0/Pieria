use pieria_core::Limits;

use super::*;

/// An MBAFF picture of 2 pairs across and 1 pair row down, nothing decoded.
fn picture() -> Current {
    let mut pic = Current::new(2, 2, &Limits::default()).unwrap();
    pic.reset(true);
    pic
}

#[test]
fn a_pair_an_earlier_slice_decoded_keeps_its_kind() {
    // The first pair (grid 0 and 2) decoded as a field pair by slice 1; a later slice reaching
    // it breaks off without making it a frame pair, which would leave the field lines the
    // decoded macroblock didn't write uncovered when the rest is concealed.
    let mut pic = picture();
    let mut rows = Rows::new(&pic, None);
    set_field(&mut pic, 0, true, &rows).unwrap();
    for g in [0, 2] {
        pic.mbs[g].slice = 1;
        pic.mbs[g].kind = Kind::Inter;
        rows.decoded(&mut pic, g);
    }
    assert!(set_field(&mut pic, 0, false, &rows).is_err());
    assert!(pic.mb(0).field && pic.mb(2).field);
    // A pair not yet decoded takes the flag.
    set_field(&mut pic, 1, true, &rows).unwrap();
    assert!(pic.mb(1).field && pic.mb(3).field);
}

#[test]
fn a_skipped_pair_takes_its_flag_from_the_left_then_from_above() {
    let mut pic = Current::new(2, 4, &Limits::default()).unwrap();
    pic.reset(true);
    // Pair (0, 0) a field pair in slice 1: the pair right of it and the one below take it.
    for g in [0, 2] {
        pic.mbs[g].slice = 1;
        pic.mbs[g].field = true;
    }
    assert!(inferred(&pic, 1, 1));
    assert!(inferred(&pic, 4, 1));
    // In another slice, or with nothing decoded around, a frame pair.
    assert!(!inferred(&pic, 1, 2));
    assert!(!inferred(&pic, 0, 1));
}
