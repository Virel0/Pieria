use super::*;

/// Shaping from sub-block 0x7 words of a mono block.
fn mono(words: &[u16], flags: u32) -> Shaping {
    let data: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    Shaping::new(&data, flags, false)
}

#[test]
fn a_positive_weight_takes_off_its_share_of_the_last_correction() {
    // Weight 0.5 (logarithm 0x1A00), no error before the block.
    let mut shaping = mono(&[0, 0x1A00], flag::IIR);
    let lossy = [0, 0, 0];
    let mut exact = [100, 7, -3];
    shaping.apply(&mut exact, &lossy, 1);
    assert_eq!(exact, [100, 7 - 50, -3 - 3]);
}

#[test]
fn a_negative_weight_with_feedback_shapes_the_total_error_short_of_its_size() {
    // Weight -1000/1024 (0xE509): -0.977 of a total error of 1 is 0, not -1.
    let mut shaping = mono(&[0, 0xE509], flag::IIR);
    let mut exact = [1, 0];
    shaping.apply(&mut exact, &[0, 0], 1);
    assert_eq!(exact, [1, 0]);
    // Of 100: -98, so the next sample gains 98, the total error then being 98, of which -96.
    let mut shaping = mono(&[0, 0xE509], flag::IIR);
    let mut exact = [100, 0, 0];
    shaping.apply(&mut exact, &[0, 0, 0], 1);
    assert_eq!(exact, [100, 98, 96]);
}

#[test]
fn the_error_before_the_block_is_a_negated_logarithm() {
    // 0xF565 is -2715 as a logarithm: -778; the block starts from an error of 778, half of
    // which, 389, the first sample loses.
    let mut shaping = mono(&[0xF565, 0x1A00], 0);
    let mut exact = [0];
    shaping.apply(&mut exact, &[0], 1);
    assert_eq!(exact, [-389]);
}

#[test]
fn reads_a_correction_blocks_sub_blocks() {
    let body = [
        0x07, 1, 0, 0, 0x8B, 1, 0, 0, 0xAA, 0x55, 0x4C, 1, 0x12, 0x34,
    ];
    let c = correction(&body, 7).unwrap();
    assert_eq!(c.shaping, Some(&[0u8, 0][..]));
    assert_eq!(c.bitstream, [0xAA, 0x55]);
    assert_eq!(c.extra, Some(&[0x12u8][..]));
    assert_eq!(c.crc, 7);
}
