use super::*;

/// The header of a stereo test file's first frame, ffmpeg's encoder's.
fn header() -> Header {
    let data = include_bytes!("../../tests/files/stereo-48k.dts");
    Header::read(data, &mut Bits::new(data)).unwrap()
}

#[test]
fn block_codes_as_in_c_3_2() {
    // C.3.2's example: 64 in the 3-level code is the indexes 0, −1, 0, +1.
    let mut h = header();
    h.sel[0][0] = 1;
    let data = [64 << 1 | 1, 0];
    let mut q = [9; 8];
    let mut r = Bits::new(&data);
    assert_eq!(samples(&mut r, &h, 0, 1, &mut q).unwrap(), 1.0);
    assert_eq!(q, [0, -1, 0, 1, 0, -1, 0, 1]);
    assert_eq!(r.position(), 14);
    // 81 and up are past 3^4 codes.
    let data = [81 << 1, 0];
    assert!(matches!(
        samples(&mut Bits::new(&data), &h, 0, 1, &mut q),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn plain_words_past_the_coded_quantizers() {
    // ABITS 11 takes 8-bit two's complement words, whatever SEL says.
    let h = header();
    let data = [0x80, 0x7f, 0xff, 0x01, 0, 0, 0, 0x02];
    let mut q = [0; 8];
    samples(&mut Bits::new(&data), &h, 1, 11, &mut q).unwrap();
    assert_eq!(q, [-128, 127, -1, 1, 0, 0, 0, 2]);
}

#[test]
fn huffman_samples_bring_their_adjustment() {
    // ABITS 1 with SEL 0 is table A3: 0 is "0", 1 is "10", −1 is "11".
    let mut h = header();
    h.adjust[0][0] = 1.25;
    let data = [0b0101_1000, 0b0000_0000];
    let mut q = [9; 8];
    assert_eq!(
        samples(&mut Bits::new(&data), &h, 0, 1, &mut q).unwrap(),
        1.25
    );
    assert_eq!(q, [0, 1, -1, 0, 0, 0, 0, 0]);
}

#[test]
fn joint_intensity_copies_the_source_scaled() {
    // Channel 1 codes 20 subbands and takes 20 to 31 from channel 0, scaled.
    let mut h = header();
    h.joint[1] = Some(0);
    h.subbands[1] = 20;
    let mut side = Side {
        subsubframes: 1,
        pvq: [[None; BANDS]; CHANNELS],
        abits: [[0; BANDS]; CHANNELS],
        tmode: [[0; BANDS]; CHANNELS],
        scales: [[[0.0; 2]; BANDS]; CHANNELS],
        joint: [[0.0; BANDS]; CHANNELS],
    };
    for (n, s) in side.joint[1].iter_mut().enumerate() {
        *s = n as f32;
    }
    let mut out: Box<Subbands> = Box::new([[[0.0; BANDS]; SLOTS]; CHANNELS]);
    for (t, slot) in out[0].iter_mut().enumerate() {
        slot.fill(t as f32 + 1.0);
    }
    out[1][9] = [-1.0; BANDS];
    joint(&h, &side, 8..16, &mut out);
    for t in 0..SLOTS {
        for n in 0..BANDS {
            let want = if (8..16).contains(&t) && n >= 20 {
                (t as f32 + 1.0) * n as f32
            } else if t == 9 {
                -1.0
            } else {
                0.0
            };
            assert_eq!(out[1][t][n], want, "slot {t} band {n}");
        }
    }
}
