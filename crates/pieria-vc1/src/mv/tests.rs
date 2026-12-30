use super::*;

#[test]
fn medians_and_the_signed_modulus() {
    assert_eq!(median3(5, -2, 9), 5);
    assert_eq!(median3(1, 1, -7), 1);
    assert_eq!(median4([4, -8, 2, 20]), 3);
    // The mean of the middle two is taken towards zero.
    assert_eq!(median4([-3, -8, 0, 20]), -1);
    assert_eq!(smod(255, 256), 255);
    assert_eq!(smod(256, 256), -256);
    assert_eq!(smod(-257, 256), 255);
}

#[test]
fn colour_difference_vectors_prefer_half_samples() {
    // Table s_RndTbl: 3 rounds up before halving, the others down.
    assert_eq!(chroma_mv(3, 7, false), (2, 4));
    assert_eq!(chroma_mv(-1, -3, false), (0, -2));
    assert_eq!(chroma_mv(2, 5, false), (1, 2));
    // FASTUVMC: quarter positions go to the half or whole one nearer zero.
    assert_eq!(chroma_mv(2, 6, true), (0, 2));
    assert_eq!(chroma_mv(-2, -6, true), (0, -2));
}

#[test]
fn differentials_read_as_figure_50_lays_them_out() {
    let t = &crate::tables::TABLES;
    // Table 246's index 36 is 0b010 over 3 bits: with one added, 37: no difference, and
    // coefficients follow.
    let mut bits = Bits::new(&[0b0100_0000], 0);
    let d = read_mv_data(&mut bits, &t.mv_diff[0], 0, false).unwrap();
    assert_eq!((d.dx, d.dy, d.intra, d.more), (0, 0, false, true));
    assert_eq!(bits.position(), 3);
}
