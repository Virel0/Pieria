use super::*;

#[test]
fn zigzag_is_figure_a6() {
    let start = [0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5];
    assert_eq!(ZIGZAG[..16], start);
    let end = [
        58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
    ];
    assert_eq!(ZIGZAG[48..], end);
    let mut seen = ZIGZAG;
    seen.sort_unstable();
    assert!(seen.iter().enumerate().all(|(i, &v)| usize::from(v) == i));
}

#[test]
fn scaling_rounds_and_stays_within_a_byte() {
    assert_eq!(scaled(&LUMA, 100), LUMA);
    assert_eq!(scaled(&LUMA, 50)[0], 8);
    // 11 × 0.5 = 5.5 rounds up.
    assert_eq!(scaled(&LUMA, 50)[1], 6);
    assert!(scaled(&LUMA, 1).iter().all(|&q| q == 1));
    let tenfold = scaled(&CHROMA, 1000);
    let want = CHROMA.map(|c| (u32::from(c) * 10).min(255) as u8);
    assert_eq!(tenfold, want);
}
