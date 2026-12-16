//! LBR's tonal tables: the index-hopping code tables of 9.9.10 as printed, the code for a
//! secondary channel's phase difference and the frequency steps as measured, and the amplitude
//! of each quantized level as ffmpeg's decoder gives it (`docs/observations/dts-lbr.md`).

use pieria_core::Error;

use super::bits::Lsb;

/// Table 9-58's prsDist[0], for the fifth tonal group: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(super) const DIST_0: [(u8, u8); 74] = [
    (1, 0), (1, 56), (1, 4), (1, 2), (255, 5), (255, 4), (1, 38), (1, 36), (1, 34), (1, 32),
    (1, 24), (1, 2), (255, 19), (1, 20), (1, 6), (1, 4), (1, 2), (255, 33), (255, 31), (255, 28),
    (1, 12), (1, 10), (1, 4), (1, 2), (255, 34), (255, 37), (1, 4), (1, 2), (255, 35), (255, 0),
    (255, 36), (255, 32), (255, 30), (255, 24), (1, 2), (255, 22), (1, 2), (255, 23), (1, 2), (255, 29),
    (255, 27), (255, 17), (255, 14), (255, 7), (1, 12), (1, 2), (255, 12), (1, 2), (255, 1), (1, 6),
    (1, 4), (1, 2), (255, 26), (255, 3), (255, 25), (255, 20), (255, 8), (1, 14), (1, 4), (1, 2),
    (255, 10), (255, 13), (1, 8), (1, 4), (1, 2), (255, 15), (255, 16), (1, 2), (255, 18), (255, 21),
    (255, 11), (1, 2), (255, 9), (255, 6),
];
/// Table 9-58's prsDist[1], for the fourth tonal group: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(super) const DIST_1: [(u8, u8); 68] = [
    (1, 0), (1, 48), (1, 22), (1, 4), (1, 2), (255, 4), (255, 7), (1, 2), (255, 10), (1, 14),
    (1, 12), (1, 10), (1, 8), (1, 4), (1, 2), (255, 3), (255, 27), (1, 2), (255, 29), (255, 28),
    (255, 22), (255, 21), (255, 15), (255, 14), (1, 24), (1, 2), (255, 8), (1, 20), (1, 2), (255, 16),
    (1, 2), (255, 19), (1, 2), (255, 23), (1, 2), (255, 26), (1, 2), (255, 30), (1, 8), (1, 6),
    (1, 2), (255, 33), (1, 2), (255, 34), (255, 0), (255, 32), (255, 31), (255, 12), (255, 5), (1, 14),
    (1, 2), (255, 9), (1, 2), (255, 1), (1, 8), (1, 6), (1, 2), (255, 20), (1, 2), (255, 25),
    (255, 24), (255, 18), (255, 17), (1, 2), (255, 6), (1, 2), (255, 11), (255, 13),
];
/// Table 9-58's prsDist[2], for the third tonal group: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(super) const DIST_2: [(u8, u8); 62] = [
    (1, 0), (1, 56), (1, 28), (1, 24), (1, 22), (1, 20), (1, 4), (1, 2), (255, 14), (255, 17),
    (1, 2), (255, 15), (1, 12), (1, 2), (255, 23), (1, 2), (255, 28), (1, 2), (255, 29), (1, 4),
    (1, 2), (255, 30), (255, 0), (255, 31), (255, 25), (255, 10), (255, 8), (1, 2), (255, 9), (255, 4),
    (1, 26), (1, 14), (1, 12), (1, 10), (1, 4), (1, 2), (255, 22), (255, 3), (1, 2), (255, 21),
    (1, 2), (255, 26), (255, 27), (255, 12), (255, 11), (1, 10), (1, 4), (1, 2), (255, 16), (255, 18),
    (1, 4), (1, 2), (255, 20), (255, 24), (255, 19), (255, 13), (255, 5), (1, 2), (255, 1), (1, 2),
    (255, 6), (255, 7),
];
/// Table 9-58's prsDist[3], for the second tonal group: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(super) const DIST_3: [(u8, u8); 56] = [
    (1, 0), (1, 54), (1, 34), (1, 12), (1, 10), (1, 4), (1, 2), (255, 8), (255, 2), (1, 2),
    (255, 7), (1, 2), (255, 23), (255, 12), (255, 5), (1, 16), (1, 14), (1, 2), (255, 10), (1, 10),
    (1, 2), (255, 20), (1, 2), (255, 25), (1, 2), (255, 26), (1, 2), (255, 27), (255, 0), (255, 22),
    (255, 9), (1, 4), (1, 2), (255, 13), (255, 17), (255, 4), (1, 18), (1, 10), (1, 6), (1, 2),
    (255, 14), (1, 2), (255, 19), (255, 24), (1, 2), (255, 3), (255, 11), (1, 4), (1, 2), (255, 21),
    (255, 18), (1, 2), (255, 16), (255, 15), (255, 6), (255, 1),
];
/// Table 9-58's prsDist[4], for the first tonal group: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(super) const DIST_4: [(u8, u8); 46] = [
    (1, 0), (1, 44), (1, 2), (255, 2), (1, 18), (1, 16), (1, 8), (1, 6), (1, 2), (255, 7),
    (1, 2), (255, 15), (255, 21), (255, 3), (1, 2), (255, 6), (1, 2), (255, 13), (1, 2), (255, 14),
    (255, 18), (255, 4), (1, 8), (1, 2), (255, 5), (1, 4), (1, 2), (255, 11), (255, 10), (255, 20),
    (1, 12), (1, 10), (1, 8), (1, 2), (255, 12), (1, 2), (255, 16), (1, 2), (255, 22), (255, 0),
    (255, 17), (255, 19), (1, 2), (255, 8), (255, 9), (255, 1),
];
/// Table 9-58's `tnlScf`, a tone's quantized amplitude: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(super) const AMPLITUDE: [(u8, u8); 40] = [
    (1, 0), (1, 26), (1, 22), (1, 2), (255, 3), (1, 18), (1, 16), (1, 2), (255, 11), (1, 12),
    (1, 10), (1, 2), (255, 16), (1, 2), (255, 17), (1, 2), (255, 18), (1, 2), (255, 19), (255, 0),
    (255, 15), (255, 14), (255, 9), (255, 7), (1, 2), (255, 2), (255, 4), (1, 4), (1, 2), (255, 1),
    (255, 5), (1, 8), (1, 6), (1, 4), (1, 2), (255, 12), (255, 13), (255, 10), (255, 8), (255, 6),
];
/// Table 9-59's `dAmp`, a secondary channel's amplitude below the main one's: (A, B) for each row, row 0 unused.
#[rustfmt::skip]
pub(super) const AMPLITUDE_DIFF: [(u8, u8); 14] = [
    (1, 0), (1, 12), (1, 2), (255, 2), (1, 2), (255, 3), (1, 2), (255, 4), (1, 2), (255, 5),
    (1, 2), (255, 6), (255, 0), (255, 1),
];

/// The first frequency difference of each code of `prsDist` (`fstAmp` of table 9-17), to which
/// the code's `index >> 2` further bits add. Entry 3 is 3 where the table prints 4: a code of 3
/// moves a tone 3 lines on, as ffmpeg's decoder reads it.
#[rustfmt::skip]
pub(super) const FIRST_STEP: [u32; 44] = [
    0, 1, 2, 3, 4, 6, 8, 10, 12, 16, 20, 24, 28, 36, 44, 52, 60, 76, 92, 108, 124, 156, 188,
    220, 252, 316, 380, 444, 508, 636, 764, 892, 1020, 1276, 1532, 1788, 2044, 2556, 3068, 3580,
    4092, 5116, 6140, 7164,
];

/// The tonal scale factor of each band of frequencies (`FreqToSf`, table 9-17).
#[rustfmt::skip]
pub(super) const SCALE_BAND: [u8; 32] = [
    0, 1, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4,
    5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5,
];

/// The highest quantized amplitude that gives a tone; ffmpeg's decoder leaves out tones above it.
pub(super) const MAX_LEVEL: i32 = 55;

/// The linear amplitude of quantized level `q`, at the decoder's output scale (full scale at 1):
/// 19/32 at level 2, 3 dB more at each level up, and 0.3744617 at level 1, as measured (table
/// 9-41 prints rounded values that differ by up to 2 %); none below 1 or above [`MAX_LEVEL`].
pub(super) fn amplitude(q: i32) -> Option<f32> {
    if !(1..=MAX_LEVEL).contains(&q) {
        return None;
    }
    let scale = 1.0 / f64::from(1u32 << 25);
    let linear = if q == 1 {
        0.374_461_7
    } else {
        let half = (q - 2) / 2;
        let base = 0.593_75 * f64::from(1u32 << half);
        if q % 2 == 1 {
            base * std::f64::consts::SQRT_2
        } else {
            base
        }
    };
    Some((linear * scale) as f32)
}

/// Reads a secondary channel's phase difference: the code measured from ffmpeg's decoder, which
/// differs from the `dPH` column table 9-59 prints. Bit strings in reading order: `01` 0, `00` 1,
/// `11` 7, `1000` 2, `1001` 6, `1011` 3, `10100` 5, `101010` 4, and `101011` an escape.
pub(super) fn phase_difference(r: &mut Lsb<'_>) -> Result<u32, Error> {
    if r.bit()? == 0 {
        return Ok(if r.bit()? == 1 { 0 } else { 1 });
    }
    if r.bit()? == 1 {
        return Ok(7);
    }
    Ok(match (r.bit()?, r.bit()?) {
        (0, 0) => 2,
        (0, _) => 6,
        (_, 1) => 3,
        _ if r.bit()? == 0 => 5,
        _ if r.bit()? == 0 => 4,
        _ => r.escape()?,
    })
}
