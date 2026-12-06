use super::*;

/// A frame whose blocks' mantissas take `per[b]` bits for every step of offset above 100,
/// with `side` bits of header and side information in each.
fn layout(
    per: [usize; BLOCKS],
    side: usize,
) -> (
    impl Fn(&Fill) -> [usize; BLOCKS + 1],
    impl Fn(u16) -> [usize; BLOCKS],
) {
    let side_bits = move |f: &Fill| {
        let mut bits = [side; BLOCKS + 1];
        for (b, slot) in bits.iter_mut().skip(1).enumerate() {
            let changed = b > 0 && f.offsets[b] != f.offsets[b - 1];
            *slot += if changed { 40 } else { 0 }
                + f.skip[b] as usize * 8
                + if f.skip[b] > 0 { 9 } else { 0 };
        }
        bits
    };
    let mantissas = move |v: u16| per.map(|p| p * usize::from(v.saturating_sub(100)));
    (side_bits, mantissas)
}

#[test]
fn eac3_takes_one_offset_that_fills_the_frame() {
    let (side, mantissas) = layout([10; BLOCKS], 50);
    let total = 7 * 50 + CLOSING + 6000;
    let f = fill(false, total, side, mantissas).unwrap();
    assert_eq!(f.offsets, [200; BLOCKS]);
    assert_eq!(f.skip, [0; BLOCKS]);
    // Side information alone too big: no filling.
    let (side, mantissas) = layout([10; BLOCKS], 50);
    assert_eq!(fill(false, 7 * 50, side, mantissas), None);
}

#[test]
fn ac3_keeps_blocks_0_and_1_in_the_first_five_eighths() {
    let total = 8 * 1792;
    let boundary = 8 * crate::crc::first_part(total / 8);
    let (side, mantissas) = layout([60, 60, 1, 1, 1, 1], 30);
    let f = fill(true, total, &side, &mantissas).unwrap();
    let m0 = mantissas(f.offsets[0]);
    assert!(30 * 3 + m0[0] + m0[1] <= boundary);
    assert!(f.offsets[2] > f.offsets[0]);
    let m2 = mantissas(f.offsets[2]);
    let used: usize =
        side(&f).iter().sum::<usize>() + m0[0] + m0[1] + m2[2..].iter().sum::<usize>();
    assert!(used + CLOSING <= total);
}

#[test]
fn ac3_moves_a_short_last_block_past_five_eighths() {
    let total = 8 * 1792;
    let boundary = 8 * crate::crc::first_part(total / 8);
    // Everything fits in a fraction of the frame even at the highest offset.
    let (side, mantissas) = layout([1; BLOCKS], 30);
    let f = fill(true, total, &side, &mantissas).unwrap();
    assert_eq!(f.offsets, [MAX_OFFSET; BLOCKS]);
    let m = mantissas(MAX_OFFSET);
    let start5 = side(&f).iter().sum::<usize>() + m[..5].iter().sum::<usize>();
    assert!(
        start5 >= boundary && start5 + m[5] + CLOSING <= total,
        "{start5} {boundary}"
    );
}
