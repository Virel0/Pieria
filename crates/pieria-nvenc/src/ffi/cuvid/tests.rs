use super::*;

#[test]
fn bit_fields_are_packed_from_the_lowest_bit() {
    assert_eq!(pack(&[7, 1, 0, 1], &[3, 1, 1, 1]), 0b10_1111);
    assert_eq!(pack(&[0, 0xff], &[2, 4]), 0b11_1100);
    assert_eq!(pack(&[0xff, 0, 0xffff], &TILING_BITS), 0xffff_00ff);
}

/// Each field of `widths` set to all ones alone, as `pack` lays it out.
fn each_alone(widths: &[u32]) -> Vec<u32> {
    (0..widths.len())
        .map(|i| {
            let mut values = vec![0; widths.len()];
            values[i] = u32::MAX;
            pack(&values, widths)
        })
        .collect()
}

#[test]
fn av1_bit_fields_lie_where_a_c_compiler_puts_the_headers() {
    // Each field of CUVIDAV1PICPARAMS set to all ones alone, in a structure compiled from the
    // header by clang for x86-64, read back as the little-endian word holding it.
    assert_eq!(
        each_alone(&SEQUENCE_BITS),
        [
            0x7, 0x8, 0x10, 0x20, 0x40, 0x780, 0x800, 0x1000, 0x2000, 0x4000, 0x8000, 0x1_0000,
            0xe_0000, 0x10_0000, 0x20_0000, 0x40_0000, 0x80_0000, 0x100_0000,
        ]
    );
    assert_eq!(
        each_alone(&FRAME_BITS),
        [
            0x3,
            0x4,
            0x8,
            0x10,
            0x20,
            0x1c0,
            0x200,
            0x400,
            0x3800,
            0x4000,
            0x8000,
            0x1_0000,
            0x2_0000,
            0xc_0000,
            0x10_0000,
            0x20_0000,
            0x40_0000,
            0x180_0000,
            0x200_0000,
            0x400_0000,
            0x800_0000,
            0x1000_0000,
        ]
    );
    assert_eq!(each_alone(&TILING_BITS), [0xff, 0xff00, 0xffff_0000]);
    assert_eq!(each_alone(&CDEF_BITS), [0x3, 0xc]);
    assert_eq!(each_alone(&NIBBLES), [0xf, 0xf0]);
    assert_eq!(each_alone(&SEGMENTATION_BITS), [0x1, 0x2, 0x4, 0x8]);
    assert_eq!(each_alone(&LOOP_FILTER_BITS), [0x1, 0x2, 0x4, 0x18, 0x20]);
    assert_eq!(each_alone(&GLOBAL_MOTION_BITS), [0x1, 0x6]);
}
