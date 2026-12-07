//! The code book of a coupled channel pair's noise floor balances across time. Measured from
//! ffmpeg's and Apple's AudioToolbox decoders by `sbr_layout_measure.py`, which wrote this
//! file (`docs/observations/aac-sbr-syntax.md`).

/// Noise floor balances across time: codeword, length, value in steps, shortest first.
#[rustfmt::skip]
pub static NOISE_BALANCE_TIME: [(u32, u8, i8); 25] = [
    (0b0, 1, 0), (0b10, 2, -1), (0b110, 3, 1), (0b11100, 5, -2), (0b111010, 6, 2), (0b11101100, 8, -12),
    (0b11101101, 8, -11), (0b11101110, 8, -10), (0b11101111, 8, -9), (0b11110000, 8, -8), (0b11110001, 8, -7), (0b11110010, 8, -6),
    (0b11110011, 8, -5), (0b11110100, 8, -4), (0b11110101, 8, -3), (0b11110110, 8, 3), (0b11110111, 8, 4), (0b11111000, 8, 5),
    (0b11111001, 8, 6), (0b11111010, 8, 7), (0b11111011, 8, 8), (0b11111100, 8, 9), (0b11111101, 8, 10), (0b11111110, 8, 11),
    (0b11111111, 8, 12),
];
