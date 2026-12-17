//! The crafted stream for the residual part's noise, and what grid 1 reading must do.

use super::writer::{Lsb, chunk, group, scale_factors};
use super::{FIVE_ONE, frame, tone};
use crate::lbr::residual::tables::{AVERAGE, CHANGE, DISTANCE, FIRST};

/// A band of grid 1: its first value, then (distance, change) pairs.
type Band<'a> = (u32, &'a [(u32, i32)]);

/// A grid 1 chunk for 48 kHz: nine bands, the ones not given flat at 0, then 29 grid 3
/// averages, 16 (no change) where not given.
fn grid(bands: &[Band<'_>], averages: &[(usize, u32)]) -> Vec<u8> {
    let mut w = Lsb::default();
    for b in 0..9 {
        let (first, steps): Band<'_> = bands.get(b).copied().unwrap_or((0, &[(7, 0)]));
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
    for i in 0..29 {
        let value = averages.iter().find(|a| a.0 == i).map_or(16, |a| a.1);
        w.coded(&AVERAGE, value);
    }
    w.bytes()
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
