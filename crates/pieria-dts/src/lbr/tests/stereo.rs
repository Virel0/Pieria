//! The crafted stream for grid 1's stereo part.

use super::noise::band;
use super::samples::{Digits, first_chunk, put_code, samples};
use super::writer::{Lsb, chunk};
use super::{FIVE_ONE, frame};
use crate::lbr::residual::samples::{CODES_GRID_3, quantizer_of};
use crate::lbr::residual::tables::{AVERAGE, ST_GRID};

/// Grid 1 at level 30 throughout, then grid 3's 28 averages: `averages`' values first, then 16s.
fn grid_1(averages: &[u32]) -> Lsb {
    let mut w = Lsb::default();
    for _ in 0..9 {
        band(&mut w, (30, &[(7, 0)]));
    }
    for i in 0..28 {
        w.coded(&AVERAGE, averages.get(i).copied().unwrap_or(16));
    }
    w
}

/// Appends a stereo part: each channel's `nMin`, then the code `cell(channel, group, point)`
/// for each group, channel and point, in that order.
fn stereo(w: &mut Lsb, n_min: [u32; 2], cell: impl Fn(usize, usize, usize) -> u32) {
    w.put(n_min[0], 4);
    w.put(n_min[1], 4);
    for group in 0..8 {
        for channel in 0..2 {
            for point in 0..4 {
                w.coded(&ST_GRID, cell(channel, group, point));
            }
        }
    }
}

/// Grid 1 with a stereo part of codes 5, but `zeros` cells of 0 first and the last cell 3
/// (`0000`), its bits set apart from a byte's end by `over`: 0 ends the part at the chunk's end,
/// 1 a bit past it, which the zeros after the chunk complete.
fn fitted(n_min: [u32; 2], over: usize) -> Lsb {
    for zeros in 0..8 {
        let mut w = grid_1(&[]);
        stereo(&mut w, n_min, |c, g, p| match 8 * g + 4 * c + p {
            63 => 3,
            cell if cell < zeros => 0,
            _ => 5,
        });
        if w.len() % 8 == over % 8 {
            w.drop_last(over);
            return w;
        }
    }
    unreachable!()
}

/// Grid 1 whose averages end `left` bits before a byte's end, followed by `left` bits of 1:
/// averages of 17 and 8 set the length.
fn left_after_averages(left: usize) -> Lsb {
    for (n17, n8) in (0..4).flat_map(|a| (0..2).map(move |b| (a, b))) {
        let averages: Vec<u32> = [17].repeat(n17).into_iter().chain([8].repeat(n8)).collect();
        let mut w = grid_1(&averages);
        if (w.len() + left).is_multiple_of(8) {
            w.put(u32::MAX, left as u32);
            return w;
        }
    }
    unreachable!()
}

/// A second time samples chunk of 3 entries (subbands 7, 12 and 20) with their grid 3 values at
/// no change and a stereo byte of 0xa5, under profile 0x38.
fn second(d: &mut Digits) -> Vec<u8> {
    let mut w = Lsb::default();
    w.put(0, 16);
    for (position, index) in [(6, 7), (7, 12), (8, 20)] {
        w.put(index, 5);
        for _ in 0..8 {
            put_code(&mut w, &CODES_GRID_3, 16);
        }
        w.put(0xa5, 8);
        samples(&mut w, quantizer_of(0x38, position), true, 128, d, None);
    }
    w.bytes()
}

/// The crafted stream for the stereo part, in frames of grid 1 at level 30: every index from 0
/// to 33 (codes 0 to 23 under `nMin` 0 on the left and 10 on the right), then other gains, the
/// next frame's ramps starting from the last, and 33 throughout the right channel; no stereo part (fewer than 8 bits after the
/// averages); a part ending exactly at the chunk's end and one a bit past it, which doesn't apply
/// but leaves its values to the next frame; 7 and 8 bits after the averages; time samples whose
/// stereo bytes flip the right channel's sign, with and without a stereo part; no grid 1 chunk;
/// a grid 1 chunk cut short within its bands; each followed by a frame of gains.
pub(crate) fn crafted_stereo() -> Vec<u8> {
    let mut out = Vec::new();
    let mut d = Digits(7);
    let mut put = |kids: Vec<Vec<u8>>| out.extend(frame(Some(FIVE_ONE), &kids, true));
    let g1 = |w: &Lsb| chunk(0x30, &w.bytes(), false);
    let plain = |n_min: [u32; 2]| {
        let mut w = grid_1(&[]);
        stereo(&mut w, n_min, |c, g, p| {
            ((4 * g + p + 7 * c) % 7) as u32 + 3 * c as u32
        });
        w
    };
    let mut w = grid_1(&[]);
    stereo(&mut w, [0, 10], |c, g, p| ((4 * g + p + 5 * c) % 24) as u32);
    put(vec![g1(&w)]);
    let mut w = grid_1(&[]);
    stereo(&mut w, [15, 3], |c, g, p| ((g + p + 2 * g * c) % 19) as u32);
    put(vec![g1(&w)]);
    // The highest index, 33, on the whole right channel.
    let mut w = grid_1(&[]);
    stereo(&mut w, [0, 10], |c, _, _| if c == 0 { 0 } else { 23 });
    put(vec![g1(&w)]);
    put(vec![g1(&grid_1(&[]))]);
    put(vec![g1(&plain([3, 0]))]);
    put(vec![g1(&fitted([6, 9], 0))]);
    put(vec![g1(&fitted([2, 7], 1))]);
    put(vec![g1(&plain([3, 0]))]);
    for left in [7, 8] {
        put(vec![g1(&left_after_averages(left))]);
        put(vec![g1(&plain([1, 4]))]);
    }
    let profile = chunk(0x40, &[[0x38].as_slice(), &[0x88; 32]].concat(), false);
    for part in [plain([3, 0]), grid_1(&[])] {
        let first = chunk(0x50, &first_chunk(0x38, None, &mut d), true);
        let second = chunk(0x60, &second(&mut d), true);
        put(vec![g1(&part), profile.clone(), first, second]);
    }
    put(vec![g1(&plain([5, 2]))]);
    put(vec![]);
    put(vec![g1(&plain([5, 2]))]);
    let mut cut = grid_1(&[]);
    cut.drop_last(cut.len() - 40);
    put(vec![g1(&cut)]);
    put(vec![g1(&plain([5, 2]))]);
    put(vec![g1(&plain([0, 0]))]);
    out
}

/// The crafted stream's name.
pub(crate) const STEREO: &str = "lbr-stereo.dtshd";

/// Writes the crafted stream into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// checks that the one committed is what the writer makes.
#[test]
fn crafted_lbr_stereo_file_is_current() {
    let data = crafted_stereo();
    if let Some(out) = std::env::var_os("PIERIA_WRITE_CRAFTED") {
        std::fs::write(std::path::Path::new(&out).join(STEREO), &data).unwrap();
    } else {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
        assert!(std::fs::read(folder.join(STEREO)).unwrap() == data);
    }
}
