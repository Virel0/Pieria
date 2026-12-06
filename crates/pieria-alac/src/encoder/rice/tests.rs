use crate::bits::Bits;
use crate::rice::residuals;

use super::*;

const CODER: Coder = Coder {
    pb: 40,
    mb: 10,
    kb: 14,
};

/// Codes `r` and reads it back.
fn round_trip(r: &[i32], width: u32, coder: Coder) {
    let mut w = BitWriter::default();
    code(r, width, coder, &mut w);
    w.put(0b101, 3);
    w.align();
    let mut bits = Bits::new(w.bytes());
    let mut back = vec![0x5555; r.len()];
    residuals(&mut bits, &mut back, width, coder).unwrap();
    assert_eq!(back, r);
    assert_eq!(bits.read(3), 0b101);
}

#[test]
fn folds_as_the_decoder_unfolds() {
    assert_eq!([0, -1, 1, -2, 2].map(fold), [0, 1, 2, 3, 4]);
    assert_eq!(fold(i32::MIN), u32::MAX);
}

#[test]
fn writes_ffmpegs_silent_frame() {
    // ffmpeg's frame of 4,096 silent mono samples ends with these residuals' bits
    // (`docs/observations/alac-entropy.md`): a zero, then a run of 4,095.
    let mut w = BitWriter::default();
    code(&[0; 4096], 16, CODER, &mut w);
    w.put(7, 3);
    w.align();
    assert_eq!(
        w.bytes(),
        [0b0111_1111, 0b1100_0011, 0b1111_1111, 0b1111_1000]
    );
}

#[test]
fn round_trips_values_runs_and_escapes() {
    let mut seed = 0x1234_5678u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for width in [16, 17, 20, 21] {
        let top = 1i32 << (width - 1);
        for shape in 0..6 {
            let r: Vec<i32> = (0..3000)
                .map(|i| match shape {
                    0 => 0,
                    1 => (next() % 7) as i32 - 3,
                    2 if i % 50 < 40 => 0,
                    2 => (next() % 100) as i32 - 50,
                    3 => (next() as i32) >> (33 - width),
                    4 if i % 2 == 0 => top - 1,
                    4 => -top,
                    _ => ((next() % 2000) as i32 - 1000) * (i % 3),
                })
                .collect();
            round_trip(&r, width, CODER);
            round_trip(
                &r,
                width,
                Coder {
                    pb: 10,
                    mb: 0,
                    kb: 9,
                },
            );
        }
    }
    round_trip(&[], 16, CODER);
    round_trip(&[0], 16, CODER);
    round_trip(&[5, 0, 0, 0], 16, CODER);
}
