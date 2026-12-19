use super::*;
use pieria_headers::h264::ScalingLists;

#[test]
fn a_dc_only_block_adds_its_rounded_value() {
    let mut d = [0; 16];
    d[0] = 640; // (640 + 32) >> 6 = 10
    let mut plane = [100u8; 16];
    add_4x4(&d, &mut plane, 0, 4);
    assert!(plane.iter().all(|&s| s == 110));
    let mut other = [100u8; 16];
    add_dc_4x4(640, &mut other, 0, 4);
    assert_eq!(plane, other);
}

#[test]
fn the_4x4_transform_follows_8_5_12_2() {
    // One coefficient at row 0, column 1: each row is (d1 + 0, d1 >> 1, −(d1 >> 1), −d1), the
    // same in every row as the columns pass the first row's values down.
    let mut d = [0; 16];
    d[1] = 128;
    let mut plane = [128u8; 16];
    add_4x4(&d, &mut plane, 0, 4);
    assert_eq!(&plane[..4], &[130, 129, 127, 126]);
    assert_eq!(&plane[12..], &[130, 129, 127, 126]);
}

#[test]
fn the_8x8_transform_of_a_dc_block_is_flat() {
    let mut d = [0; 64];
    d[0] = -64 * 5;
    let mut plane = [50u8; 64];
    add_8x8(&d, &mut plane, 0, 8);
    assert!(plane.iter().all(|&s| s == 45));
}

#[test]
fn level_scales_take_the_lists_into_raster_order() {
    let mut lists = ScalingLists::FLAT;
    lists.list_4x4[0][1] = 32; // second in zig-zag order: raster position 1
    let scales = LevelScales::new(&lists);
    assert_eq!(scales.s4[0][0][1], 32 * 13);
    assert_eq!(scales.s4[0][0][4], 16 * 13);
    assert_eq!(scales.s8[1][5][0], 16 * 36);
}

#[test]
fn scaling_rounds_below_qp_24_and_shifts_above() {
    let scale = [16 * 10; 16];
    let mut c = [0; 16];
    c[0] = 1;
    scale_4x4(&mut c, &scale, 0, false);
    assert_eq!(c[0], 10); // (160 + 8) >> 4
    let mut c = [0; 16];
    c[0] = 1;
    scale_4x4(&mut c, &scale, 30, false);
    assert_eq!(c[0], 160 << 1);
}

#[test]
fn dc_transforms_and_their_scaling() {
    let mut dc = [0; 4];
    dc[0] = 4;
    chroma_dc(&mut dc, 16, 6);
    // f is 4 in every place; (4 × 16) << 1 >> 5 = 4.
    assert_eq!(dc, [4; 4]);
    let mut luma = [0; 16];
    luma[0] = 1;
    luma_dc(&mut luma, 16, 36);
    assert_eq!(luma, [16; 16]);
}

#[test]
fn hostile_coefficients_saturate() {
    let mut c = [i32::MAX; 64];
    scale_8x8(&mut c, &[255 * 58; 64], 51);
    assert!(c.iter().all(|&v| v == 32767));
    let mut plane = [0u8; 64];
    add_8x8(&c, &mut plane, 0, 8);
}

#[test]
fn scaling_in_one_form_gives_both_clauses_numbers() {
    // 8.5.12.1 and 8.5.13.1 as they are written: a rounding shift down below QP 24 (4x4) or 36
    // (8x8), a shift up from there on.
    let by_the_clause = |c: i32, scale: i32, qp: u8, bits: u32| {
        let (product, shift) = (i64::from(c) * i64::from(scale), u32::from(qp / 6));
        let v = if shift >= bits {
            product << (shift - bits)
        } else {
            (product + (1 << (bits - 1 - shift))) >> (bits - shift)
        };
        v.clamp(-32768, 32767) as i32
    };
    let levels = [
        0, 1, -1, 2, -2, 3, 7, -8, 100, -101, 2047, -2048, 32767, -32768,
    ];
    // Scales from the least a flat list gives to the most any list can: 255 times 18 or 36.
    for scale in [16 * 10, 16 * 13, 16 * 29, 1, 9, 255 * 18, 255 * 36] {
        for qp in 0..=51u8 {
            let mut four: [i32; 16] = std::array::from_fn(|i| levels[i % levels.len()]);
            let mut eight: [i32; 64] = std::array::from_fn(|i| levels[i % levels.len()]);
            let (before4, before8) = (four, eight);
            scale_4x4(&mut four, &[scale; 16], qp, false);
            scale_8x8(&mut eight, &[scale; 64], qp);
            for (got, c) in four.iter().zip(before4) {
                assert_eq!(
                    *got,
                    by_the_clause(c, scale, qp, 4),
                    "{c} by {scale} at {qp}"
                );
            }
            for (got, c) in eight.iter().zip(before8) {
                assert_eq!(
                    *got,
                    by_the_clause(c, scale, qp, 6),
                    "{c} by {scale} at {qp}"
                );
            }
        }
    }
}
