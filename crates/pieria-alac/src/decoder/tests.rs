use super::*;

/// A 16-bit mono cookie of 4,096-sample frames at 44.1 kHz.
fn mono() -> Config {
    Config::parse(&[
        0, 0, 0x10, 0, 0, 16, 40, 10, 14, 1, 0, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xAC, 0x44,
    ])
    .unwrap()
}

#[test]
fn decodes_both_encoders_silent_frames() {
    // ffmpeg's and Apple's frames of 4,096 silent samples, and ffmpeg's last frame, of 628
    // (`docs/observations/alac-frames.md`).
    let frames: [&[u8]; 3] = [
        &[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x08, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0xFF, 0x87, 0xFF, 0xF0,
        ],
        &[
            0x00, 0x00, 0x00, 0x00, 0x00, 0x13, 0x08, 0x09, 0x81, 0xF8, 0xC1, 0xFF, 0x80, 0x00,
            0x00, 0xFF, 0x87, 0xFF, 0xF0,
        ],
        &[
            0x00, 0x00, 0x10, 0x00, 0x00, 0x04, 0xE8, 0x00, 0x00, 0x0F, 0x08, 0x01, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x81, 0x39, 0xF0,
        ],
    ];
    let mut decoder = Decoder::new(mono(), Limits::default());
    for (frame, len) in frames.iter().zip([4096, 4096, 628]) {
        let block = decoder.decode(frame).unwrap();
        assert_eq!(
            (block.len, block.channels, block.bits_per_sample),
            (len, 1, 16)
        );
        assert!(block.samples.iter().all(|&s| s == 0));
    }
}

#[test]
fn refuses_damage_and_stays_within_the_limits() {
    let mut decoder = Decoder::new(mono(), Limits::default());
    // A frame cut off before its end tag.
    let cut = [0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x08, 0x01, 0x00, 0x00];
    assert!(matches!(decoder.decode(&cut), Err(Error::Truncated { .. })));
    // An end tag alone: no channels.
    assert!(matches!(
        decoder.decode(&[0xE0]),
        Err(Error::Invalid { .. })
    ));
    let tight = Limits {
        max_allocation: 1000,
        ..Limits::default()
    };
    let silent = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0x08, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0xFF, 0x87, 0xFF, 0xF0,
    ];
    assert!(matches!(
        Decoder::new(mono(), tight).decode(&silent),
        Err(Error::TooLarge { .. })
    ));
}
