use super::*;

#[test]
fn exponents_follow_the_measured_table() {
    // Measured through crafted blocks (`docs/observations/wavpack-blocks.md`).
    assert_eq!(exp2s(0x900), 256);
    assert_eq!(exp2s(0x901), 257);
    assert_eq!(exp2s(0x9FF), 511);
    assert_eq!(exp2s(0x5A5), 25);
    assert_eq!(exp2s(0xF77), 22_592);
    assert_eq!(exp2s(-0xF77), -22_592);
    assert_eq!(exp2s(0x1FFF), 2_143_289_344);
    assert_eq!(exp2s(0x2000), i32::MIN);
    assert_eq!(exp2s(-0x2000), i32::MIN);
    assert_eq!(exp2s(0), 0);
}

#[test]
fn weights_are_eighths_rounded_up_above_zero() {
    assert_eq!(weight(127), 1024);
    assert_eq!(weight(0), 0);
    assert_eq!(weight(0x81), -1016);
    assert_eq!(weight(0xF0), -128);
}

#[test]
fn reads_level_0s_sub_blocks() {
    // ffmpeg's first block at level 0: terms 18 and 17 with delta 2, their weights, term 18's
    // samples and the medians, and a two-byte bitstream.
    let mut body = Vec::new();
    for (id, data) in [
        (2u8, &[0x57, 0x56][..]),
        (3, &[0x7A, 0x7D, 0xF0, 0xEF]),
        (4, &[0x6B, 0x08, 0xCB, 0x09, 0xC5, 0xF5, 0x0B, 0xF5]),
        (
            5,
            &[
                0x24, 0x0F, 0x37, 0x0E, 0x16, 0x0D, 0x3D, 0x0E, 0x39, 0x0D, 0x83, 0x0C,
            ],
        ),
        (0xA, &[0x30, 0x6B]),
    ] {
        body.push(id);
        body.push((data.len() / 2) as u8);
        body.extend(data);
    }
    let setup = Setup::read(&body, true).unwrap();
    let terms: Vec<i32> = setup.passes.iter().map(|p| p.term).collect();
    assert_eq!(terms, [17, 18]);
    assert_eq!(setup.passes[1].weight, [weight(0x7A), weight(0x7D)]);
    assert_eq!(setup.passes[0].weight, [weight(0xF0), weight(0xEF)]);
    assert_eq!(
        setup.passes[1].samples[0][..2],
        [exp2s(0x086B), exp2s(0x09CB)]
    );
    assert_eq!(setup.passes[0].samples, [[0; 8]; 2]);
    assert_eq!(setup.medians[0], [18_048, 9504, 4352]);
    assert_eq!(setup.bitstream, [0x30, 0x6B]);
    // Without its bitstream, a block is refused.
    let cut = &body[..body.len() - 4];
    assert!(Setup::read(cut, true).is_err());
}

#[test]
fn reads_channel_info_and_rates() {
    assert_eq!(channel_info(&[6, 0x3F, 0, 0, 0]), Some((6, 0x3F)));
    assert_eq!(channel_info(&[8, 0x3F, 0x06, 0, 0]), Some((8, 0x63F)));
    assert_eq!(channel_info(&[]), None);
}

#[test]
fn layout_reads_channels_and_rate_and_steps_over_the_rest() {
    // A hybrid profile sub-block (0x6) of one word, channel info (0xD) of 6 channels and mask
    // 0x3F padded to three words with an odd-size flag (0x40), and a sample rate (0x27) of
    // 44 100 in two words, the odd byte flagged.
    let body = [
        0x06, 1, 0xAA, 0xBB, //
        0x4D, 3, 6, 0x3F, 0, 0, 0, 0, //
        0x67, 2, 0x44, 0xAC, 0x00, 0, //
    ];
    let l = layout(&body).unwrap();
    assert_eq!(l.channels, Some((6, 0x3F)));
    assert_eq!(l.sample_rate, Some(44_100));
    assert_eq!(layout(&[]).unwrap(), Layout::default());
    assert!(layout(&[0x0D, 4, 1]).is_err());
}
