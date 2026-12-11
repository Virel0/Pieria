use super::*;
use crate::tables::TABLES;

fn bytes(code: &str) -> Vec<u8> {
    let bits: Vec<bool> = code
        .bytes()
        .filter(|b| *b != b' ')
        .map(|b| b == b'1')
        .collect();
    let mut out = vec![0u8; bits.len().div_ceil(8) + 4];
    for (i, b) in bits.iter().enumerate() {
        out[i / 8] |= u8::from(*b) << (7 - i % 8);
    }
    out
}

#[test]
fn decodes_and_wraps_components() {
    // f_code 2: motion_code 3 ("0001 0") with residual 1: delta = (3 - 1) * 2 + 1 + 1 = 6.
    let data = bytes("00010 1");
    let mut b = Bits::new(&data);
    assert_eq!(component(&mut b, &TABLES, 2, 5), Ok(11));
    // From 30, +6 passes the top of [-32, 31] and wraps round: 36 - 64.
    let mut b = Bits::new(&data);
    assert_eq!(component(&mut b, &TABLES, 2, 30), Ok(-28));
    let mut b = Bits::new(&data);
    assert_eq!(component(&mut b, &TABLES, 10, 0), Err(Corrupt));
}

#[test]
fn halves_field_vector_predictors_in_frame_pictures() {
    // Field-based in a frame picture: select, then horizontal "1" (0) and vertical "010" (+1),
    // twice. The vertical predictor 8 is a frame value, 4 in field units.
    let data = bytes("1 1 010 0 1 010");
    let mut b = Bits::new(&data);
    let mut pmv = [[[0, 8], [0, 0]], [[0, 8], [0, 0]]];
    let mut v = Vectors::default();
    let pic = Picture {
        f_code: [[1, 1], [15, 15]],
        frame: true,
    };
    read(&mut b, &TABLES, &pic, Motion::Field, 0, &mut pmv, &mut v).unwrap();
    assert_eq!(v.v[0][0], [0, 5]);
    assert_eq!(v.v[1][0], [0, 5]);
    assert!(v.select[0][0]);
    assert!(!v.select[1][0]);
    assert_eq!(pmv[0][0], [0, 10]);
}

#[test]
fn derives_dual_prime_vectors() {
    let mut v = Vectors::default();
    v.v[0][0] = [3, -3];
    // Frame picture, top field first: m[1][0] = 1, m[0][1] = 3.
    dual_prime(&mut v, [1, -1], true, true, 0);
    assert_eq!(v.v[2][0], [2 + 1, -2 - 1 - 1]);
    assert_eq!(v.v[3][0], [5 + 1, -5 + 1 - 1]);
    // Bottom field picture: from the top field, e = +1.
    dual_prime(&mut v, [0, 0], false, false, 1);
    assert_eq!(v.v[2][0], [2, -2 + 1]);
}
