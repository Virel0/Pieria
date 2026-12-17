//! The crafted stream for the residual part's noise, and what grid 1 reading must do.

use super::writer::{Lsb, chunk, group, scale_factors};
use super::{FIVE_ONE, frame, tone};
use crate::lbr::residual::tables::{AVERAGE, CHANGE, DISTANCE, FIRST};

/// A band of grid 1: its first value, then (distance, change) pairs.
pub(super) type Band<'a> = (u32, &'a [(u32, i32)]);

/// A grid 1 chunk for 48 kHz: nine bands, the ones not given flat at 0, then 29 grid 3
/// averages, 16 (no change) where not given.
pub(super) fn grid(bands: &[Band<'_>], averages: &[(usize, u32)]) -> Vec<u8> {
    let mut w = Lsb::default();
    for b in 0..9 {
        band(&mut w, bands.get(b).copied().unwrap_or((0, &[(7, 0)])));
    }
    for i in 0..29 {
        let value = averages.iter().find(|a| a.0 == i).map_or(16, |a| a.1);
        w.coded(&AVERAGE, value);
    }
    w.bytes()
}

/// A band of scale factors (table 9-29).
pub(super) fn band(w: &mut Lsb, (first, steps): Band<'_>) {
    w.coded(&FIRST, first);
    for &(distance, change) in steps {
        w.coded(&DISTANCE, distance - 1);
        let code = if change > 0 {
            2 * change - 1
        } else {
            -2 * change
        };
        w.coded(&CHANGE, code as u32);
    }
}

/// The crafted noise stream: grid 1 in the bands that reach subbands 2 to 9 alone, flat and
/// changing within the frame, through the escape, past the highest level and below 0, with
/// grid 3 averages, under a tone, cut short by a distance past the eighth value, frames
/// without it, after which the frame before's last samples still sound, and two frames at level
/// 0 throughout, the second of which `lbr-noise-floor.f32` holds.
pub(crate) fn crafted() -> Vec<u8> {
    let flat = |v: u32| -> Band<'static> { (v, &[(7, 0)]) };
    let mut out = Vec::new();
    let mut put = |kids: Vec<Vec<u8>>| out.extend(frame(Some(FIVE_ONE), &kids, true));
    // Frame 0: flat bands.
    put(vec![chunk(
        0x30,
        &grid(&[flat(30), flat(25), flat(35), flat(40)], &[]),
        false,
    )]);
    // Frame 1: none.
    put(vec![]);
    // Frame 2: values changing within the frame, up past the highest level, and averages.
    let bands: [Band<'_>; 4] = [
        (20, &[(3, 6), (4, -10)]),
        (10, &[(1, 8), (6, 0)]),
        (30, &[(7, -10)]),
        (49, &[(2, 2), (2, 2), (2, 2), (1, 2)]),
    ];
    let averages = [(0, 10), (1, 20), (2, 26), (3, 0), (4, 12), (5, 0)];
    put(vec![chunk(0x30, &grid(&bands, &averages), true)]);
    // Frame 3: below 0, and a band at the highest level falling.
    let bands: [Band<'_>; 4] = [(3, &[(2, -6), (5, 0)]), flat(1), flat(0), (55, &[(7, -40)])];
    put(vec![chunk(0x30, &grid(&bands, &[(5, 4)]), false)]);
    // Frame 4: under a tone.
    let tones = [tone(0, 120, 0, 40, 2), tone(1, 140, 1, 38, 5)];
    put(vec![
        chunk(0x0e, &scale_factors([0; 6]), false),
        chunk(
            0x30,
            &grid(&[flat(36), flat(33), flat(28), flat(31)], &[]),
            false,
        ),
        chunk(0x18, &group(1, &tones, 7), false),
    ]);
    // Frame 5: a band whose second distance runs past its eighth value, which ends the chunk.
    put(vec![chunk(
        0x30,
        &grid(&[(20, &[(5, 4), (5, 4)]), flat(30)], &[]),
        false,
    )]);
    // Frames 6 and 7: none.
    put(vec![]);
    put(vec![]);
    // Frames 8 and 9: every band at level 0.
    put(vec![chunk(0x30, &grid(&[], &[]), false)]);
    put(vec![chunk(0x30, &grid(&[], &[]), false)]);
    out
}

/// Writes the crafted stream into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// checks that the one committed is what the writer makes.
#[test]
fn crafted_lbr_noise_file_is_current() {
    let name = "lbr-noise.dtshd";
    let data = crafted();
    if let Some(out) = std::env::var_os("PIERIA_WRITE_CRAFTED") {
        std::fs::write(std::path::Path::new(&out).join(name), &data).unwrap();
    } else {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
        assert!(
            std::fs::read(folder.join(name)).unwrap() == data,
            "{name} differs"
        );
    }
}

/// Frame 7's grid 3 averages in [`crafted_high`], which bring every subband from 4 on to level
/// 30 when bands 4 to 8 stand at 0 and 255 in turn.
#[rustfmt::skip]
const WEIGHED: [(usize, u32); 25] = [
    (3, 5), (4, 252), (5, 242), (6, 49), (7, 113), (8, 177), (9, 241), (10, 189), (11, 139),
    (12, 87), (13, 37), (14, 242), (15, 27), (16, 71), (17, 113), (18, 155), (19, 199), (20, 241),
    (21, 205), (22, 167), (23, 131), (24, 95), (25, 59), (26, 21), (27, 242),
];

/// The crafted stream for subbands 10 to 31: grid 1 in every frame, so that ffmpeg adds no noise
/// of its own: all nine bands flat; changing within the frame, with averages that raise, lower
/// and silence subbands; values and levels past 255 and below 0, which wrap as bytes; level 0;
/// tones in the upper lines, where neighbouring subbands' lines are exchanged; and loud bands.
pub(crate) fn crafted_high() -> Vec<u8> {
    let flat = |v: u32| -> Band<'static> { (v, &[(7, 0)]) };
    let levels = |v: [u32; 9]| -> Vec<Band<'static>> { v.map(flat).to_vec() };
    let mut out = Vec::new();
    let mut put = |kids: Vec<Vec<u8>>| out.extend(frame(Some(FIVE_ONE), &kids, true));
    // Frame 0: every band flat.
    let bands = levels([30, 28, 33, 31, 36, 29, 34, 27, 32]);
    put(vec![chunk(0x30, &grid(&bands, &[]), true)]);
    // Frame 1: the upper bands changing within the frame; averages up, down and past silence.
    let bands: [Band<'_>; 9] = [
        flat(20),
        flat(22),
        flat(24),
        (26, &[(2, 5), (5, -9)]),
        (40, &[(1, -3), (3, 6), (3, -12)]),
        (18, &[(7, 21)]),
        (45, &[(4, -20), (3, 4)]),
        (10, &[(2, 2), (2, 2), (3, 30)]),
        (33, &[(1, 1), (1, 1), (5, -14)]),
    ];
    let averages = [
        (5, 4),
        (9, 30),
        (11, 0),
        (14, 76),
        (20, 9),
        (26, 20),
        (27, 12),
    ];
    put(vec![chunk(0x30, &grid(&bands, &averages), false)]);
    // Frame 2: values that wrap: band 8 below 0, band 3 at 250 with its subband's average at
    // −16, band 0 from 250 past 255, band 4 from 255 up to 39.
    let bands: [Band<'_>; 9] = [
        (250, &[(7, 10)]),
        flat(30),
        flat(30),
        flat(250),
        (255, &[(3, 40), (4, 0)]),
        flat(30),
        flat(30),
        flat(33),
        (5, &[(7, -14)]),
    ];
    put(vec![chunk(
        0x30,
        &grid(&bands, &[(2, 0), (12, 200)]),
        false,
    )]);
    // Frame 3: level 0 throughout.
    put(vec![chunk(0x30, &grid(&[], &[]), false)]);
    // Frame 4: under tones that reach the upper lines.
    let tones = [
        tone(0, 130, 0, 36, 1),
        tone(2, 170, 1, 34, 6),
        tone(9, 180, 0, 33, 3),
    ];
    let high = [tone(1, 400, 1, 30, 2), tone(3, 440, 0, 32, 5)];
    put(vec![
        chunk(0x0e, &scale_factors([0; 6]), false),
        chunk(0x30, &grid(&levels([31; 9]), &[]), false),
        chunk(0x17, &group(0, &tones, 7), false),
        chunk(0x18, &group(1, &high, 7), false),
    ]);
    // Frame 5: loud, and past the highest level.
    let bands = levels([50, 52, 49, 55, 54, 53, 51, 55, 48]);
    put(vec![chunk(
        0x30,
        &grid(&bands, &[(10, 12), (19, 14)]),
        false,
    )]);
    // Frame 6: quiet, and back down.
    let bands: [Band<'_>; 9] = [
        flat(8),
        flat(6),
        (12, &[(7, -12)]),
        flat(4),
        flat(9),
        (3, &[(7, 7)]),
        flat(2),
        flat(1),
        flat(5),
    ];
    put(vec![chunk(0x30, &grid(&bands, &[]), false)]);
    // Frame 7: bands 4 to 8 at 0 and 255 in turn, where each weight of one more or less gives
    // another level, and averages that bring every subband from 4 on to level 30.
    let bands = levels([30, 30, 30, 30, 0, 255, 0, 255, 0]);
    put(vec![chunk(0x30, &grid(&bands, &WEIGHED), false)]);
    out
}

/// Writes the crafted stream for subbands 10 to 31 as [`crafted_lbr_noise_file_is_current`] does.
#[test]
fn crafted_lbr_high_file_is_current() {
    let name = "lbr-high.dtshd";
    let data = crafted_high();
    if let Some(out) = std::env::var_os("PIERIA_WRITE_CRAFTED") {
        std::fs::write(std::path::Path::new(&out).join(name), &data).unwrap();
    } else {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
        assert!(
            std::fs::read(folder.join(name)).unwrap() == data,
            "{name} differs"
        );
    }
}

/// The crafted stream for grid 1 chunks cut short, each frame with one so that ffmpeg adds no
/// noise of its own: cut where a value starts with 20 bits left, which is read, and with 19,
/// which ends the reading; cut within a band; cut within the averages, which are read on into
/// the bytes after the chunk, followed by chunks of three kinds; and a chunk too short for
/// anything.
pub(crate) fn crafted_cut() -> Vec<u8> {
    let ones: &[(u32, i32)] = &[(1, 1); 7];
    let flat = |v: u32| -> Band<'static> { (v, &[(7, 0)]) };
    let mut out = Vec::new();
    let mut put = |kids: Vec<Vec<u8>>| out.extend(frame(Some(FIVE_ONE), &kids, true));
    let rest = [flat(30); 8];
    for first in [15, 11] {
        let bands: Vec<Band<'_>> = [(first, ones)].into_iter().chain(rest).collect();
        put(vec![chunk(0x30, &grid(&bands, &[])[..3], false)]);
    }
    let bands: [Band<'_>; 6] = [
        (20, &[(3, 6), (4, -10)]),
        (25, &[(2, 3), (5, 0)]),
        flat(33),
        flat(28),
        flat(35),
        flat(30),
    ];
    put(vec![chunk(0x30, &grid(&bands, &[])[..9], false)]);
    let loud = grid(&[flat(40); 9], &[(10, 21)]);
    let after = [
        chunk(0x7e, &[0xff; 30], false),
        chunk(0x7d, &[0x0f; 5], false),
        chunk(0x7e, &[0x33; 20], true),
    ];
    for (cut, next) in [42, 42, 43].into_iter().zip(after) {
        put(vec![chunk(0x30, &loud[..cut], false), next]);
    }
    put(vec![chunk(0x30, &loud[..2], false)]);
    let averages = [(0, 3), (7, 30), (20, 9), (27, 21), (28, 40)];
    let whole = grid(&[flat(36); 9], &averages);
    put(vec![
        chunk(0x30, &whole, false),
        chunk(0x7e, &[0xa5; 8], false),
    ]);
    out
}

/// Writes the crafted stream for grid 1 chunks cut short as [`crafted_lbr_noise_file_is_current`]
/// does.
#[test]
fn crafted_lbr_cut_file_is_current() {
    let name = "lbr-cut.dtshd";
    let data = crafted_cut();
    if let Some(out) = std::env::var_os("PIERIA_WRITE_CRAFTED") {
        std::fs::write(std::path::Path::new(&out).join(name), &data).unwrap();
    } else {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
        assert!(
            std::fs::read(folder.join(name)).unwrap() == data,
            "{name} differs"
        );
    }
}
