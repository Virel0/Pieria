use super::*;
use crate::test_bits::{pack, se, ue};

/// The lists in syntax order, each given by `list(size_id, matrix_id)`.
fn data(list: impl Fn(usize, usize) -> Vec<(u64, u32)>) -> Vec<u8> {
    let mut f = Vec::new();
    for size_id in 0..4 {
        for matrix_id in (0..6).step_by(if size_id == 3 { 3 } else { 1 }) {
            f.extend(list(size_id, matrix_id));
        }
    }
    pack(&f)
}

/// A list predicted from the one `delta` before it, or from the default with 0.
fn copied(delta: u64) -> Vec<(u64, u32)> {
    vec![(0, 1), ue(delta)]
}

#[test]
fn lists_predicted_from_nothing_are_the_defaults() {
    let bits = data(|_, _| copied(0));
    assert_eq!(read(&mut BitReader::new(&bits)), Ok(ScalingLists::DEFAULT));
    assert_eq!(ScalingLists::DEFAULT.list_16x16[4][63], 91);
    assert_eq!(ScalingLists::DEFAULT.list_32x32[0][63], 115);
}

#[test]
fn explicit_and_copied_lists_with_their_dc_factors() {
    let bits = data(|size_id, matrix_id| match (size_id, matrix_id) {
        // 9, 10, … 24: each a step of 1 from the 8 before the first.
        (0, 0) => {
            let mut f = vec![(1, 1)];
            f.extend((0..16).map(|_| se(1)));
            f
        }
        (0, 1) | (2, 3) | (3, 3) => copied(1),
        // DC 10, and every factor 10: steps of 0 from the DC.
        (2, 2) => {
            let mut f = vec![(1, 1), se(2)];
            f.extend((0..64).map(|_| se(0)));
            f
        }
        _ => copied(0),
    });
    let s = read(&mut BitReader::new(&bits)).unwrap();
    let counted: Vec<u8> = (9..=24).collect();
    assert_eq!(s.list_4x4[0].to_vec(), counted);
    assert_eq!(s.list_4x4[1], s.list_4x4[0]);
    assert_eq!(s.list_4x4[2], [16; 16]);
    assert_eq!((s.list_16x16[2], s.dc_16x16[2]), ([10; 64], 10));
    assert_eq!((s.list_16x16[3], s.dc_16x16[3]), ([10; 64], 10));
    // 32x32's inter list copies its intra one, the default (7-42 counts its matrices by 3).
    assert_eq!((s.list_32x32[1], s.dc_32x32[1]), (DEFAULT_INTRA, 16));
}

#[test]
fn refuses_impossible_lists() {
    // The first 4x4 list predicted from one before it.
    let bits = data(|size_id, matrix_id| copied(u64::from(size_id == 0 && matrix_id == 0)));
    assert!(read(&mut BitReader::new(&bits)).is_err());
    // The 32x32 inter list predicted from two lists of its size back.
    let bits =
        data(|size_id, matrix_id| copied(if (size_id, matrix_id) == (3, 3) { 2 } else { 0 }));
    assert!(read(&mut BitReader::new(&bits)).is_err());
    // A factor of 0: a step of −8 from 8.
    let bits = data(|size_id, matrix_id| match (size_id, matrix_id) {
        (0, 0) => vec![(1, 1), se(-8)],
        _ => copied(0),
    });
    assert!(read(&mut BitReader::new(&bits)).is_err());
    // A DC factor of 0.
    let bits = data(|size_id, matrix_id| match (size_id, matrix_id) {
        (2, 0) => vec![(1, 1), se(-8)],
        _ => copied(0),
    });
    assert!(read(&mut BitReader::new(&bits)).is_err());
}
