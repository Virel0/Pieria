//! The crafted stream for the first time samples chunk, and what reading it must do.

use super::noise::grid;
use super::writer::{Lsb, chunk, group, scale_factors};
use super::{FIVE_ONE, frame, tone};
use crate::lbr::residual::samples::{CODES_8, CODES_GRID_2, CODES_GRID_3, Quantizer, quantizer_of};

/// Each subband's quantizer levels as indices from a fixed sequence, so that the stream is the
/// same on every run.
struct Digits(u32);

impl Digits {
    fn next(&mut self, levels: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (self.0 >> 16) % levels
    }
}

/// The code of `value` in a prefix code table of [`TimeSamples`]'s kind, its escape followed by
/// 3 bits n and n + 1 bits where the table has no code for it.
///
/// [`TimeSamples`]: crate::lbr::residual::samples::TimeSamples
fn put_code(w: &mut Lsb, table: &[(&str, u8)], value: u32) {
    match table.iter().find(|c| u32::from(c.1) == value) {
        Some(c) => w.code(c.0),
        None => {
            let escape = table.iter().find(|c| c.1 == 0xff).unwrap();
            w.code(escape.0);
            w.escape(value);
        }
    }
}

/// A subband's coding method bit and `n` samples of `q` from `digits`, packed where `packed`;
/// `bad` replaces the third pack's value.
fn samples(w: &mut Lsb, q: Quantizer, packed: bool, n: usize, d: &mut Digits, bad: Option<u32>) {
    w.put(u32::from(!packed), 1);
    let mut i = 0;
    while i < n {
        let pack =
            |d: &mut Digits, k: u32, count: u32| (0..count).fold(0, |v, _| v * k + d.next(k));
        match q {
            Quantizer::Two => w.put(pack(d, 2, 8).reverse_bits() >> 24, 8),
            Quantizer::Three if packed => {
                w.put(bad.filter(|_| i == 10).unwrap_or_else(|| pack(d, 3, 5)), 8)
            }
            Quantizer::Three => w.code(["10", "0", "11"][d.next(3) as usize]),
            Quantizer::Five => w.put(bad.filter(|_| i == 6).unwrap_or_else(|| pack(d, 5, 3)), 7),
            Quantizer::Eight => put_code(w, &CODES_8, d.next(8)),
            Quantizer::Sixteen => w.put(d.next(16), 4),
        }
        i += match (q, packed) {
            (Quantizer::Two, _) => 8,
            (Quantizer::Three, true) => 5,
            (Quantizer::Five, _) => 3,
            _ => 1,
        };
    }
}

/// A first time samples chunk under `profile`: LPC codes 8 for subband 2, then subbands 2 to 5
/// with a stereo byte each, grid 2's first band (`(group, values)` for the groups set) before
/// subband 4 and grid 3 values (`grid_3`, 16 being no change) before subbands 4 and 5, each
/// subband's samples packed where `packed` says, the chunk ending after `stop`'s subband's first
/// samples where given.
struct Chunk<'a> {
    profile: u8,
    packed: [bool; 4],
    grid_2: &'a [(usize, [u32; 8])],
    grid_3: [[u32; 8]; 2],
    bad: Option<u32>,
    stop: Option<(usize, usize)>,
}

impl Chunk<'_> {
    fn bytes(&self, d: &mut Digits) -> Vec<u8> {
        let mut w = Lsb::default();
        for _ in 0..16 {
            w.put(8, 4);
        }
        for (i, subband) in (2..=5).enumerate() {
            if subband == 4 {
                for g in 0..8 {
                    match self.grid_2.iter().find(|x| x.0 == g) {
                        Some((_, values)) => {
                            w.put(1, 1);
                            for &v in values {
                                put_code(&mut w, &CODES_GRID_2, v);
                            }
                        }
                        None => w.put(0, 1),
                    }
                }
            }
            if subband >= 4 {
                for &v in &self.grid_3[subband - 4] {
                    put_code(&mut w, &CODES_GRID_3, v);
                }
            }
            w.put(0x5a, 8);
            let q = quantizer_of(self.profile, subband);
            match self.stop {
                Some((at, n)) if at == subband => {
                    samples(&mut w, q, self.packed[i], n, d, self.bad);
                    break;
                }
                _ => samples(&mut w, q, self.packed[i], 128, d, self.bad),
            }
        }
        w.bytes()
    }
}

/// A chunk of every subband whole, no grid 2, grid 3 at no change.
fn whole(profile: u8, packed: [bool; 4]) -> Chunk<'static> {
    Chunk {
        profile,
        packed,
        grid_2: &[],
        grid_3: [[16; 8]; 2],
        bad: None,
        stop: None,
    }
}

/// The crafted time samples stream: grid 1 with each frame, and a high resolution grid chunk for
/// its quantizer profile: 16 levels with grids 2 and 3 through their escapes; each quantizer,
/// packed and coded, with packs past the last value; the quantizers each `maxSB` moves; chunks
/// cut within a subband's samples and at a subband's start; a chunk without a profile, which is
/// left out; a frame without grid 1, whose time samples still take the noise's place; and a
/// tone over time samples.
pub(crate) fn crafted_samples() -> Vec<u8> {
    let mut d = Digits(7);
    const FLAT: &[(u32, i32)] = &[(7, 0)];
    let g1 = |level: u32| grid(&[(level, FLAT); 9], &[(0, 18), (3, 10)]);
    let mut out = Vec::new();
    let mut put =
        |profile: Option<u8>, ts: Option<Vec<u8>>, g: Option<Vec<u8>>, more: Vec<Vec<u8>>| {
            let mut kids: Vec<Vec<u8>> = g.map(|g| chunk(0x30, &g, false)).into_iter().collect();
            kids.extend(more);
            if let Some(p) = profile {
                kids.push(chunk(0x40, &[[p].as_slice(), &[0x88; 32]].concat(), false));
            }
            if let Some(ts) = ts {
                kids.push(chunk(0x50, &ts, true));
            }
            out.extend(frame(Some(FIVE_ONE), &kids, true));
        };
    // Frame 0: 16 levels; grid 2 in groups 0, 3 and 7, escapes and rare values included; grid 3
    // changing, through its escape.
    let g2 = [
        (0, [0, 1, 2, 3, 4, 5, 6, 7]),
        (3, [8, 9, 10, 11, 12, 13, 14, 15]),
        (7, [16, 17, 18, 22, 1, 0, 2, 1]),
    ];
    let mut c = whole(0x38, [true; 4]);
    c.grid_2 = &g2;
    c.grid_3 = [
        [15, 16, 17, 14, 18, 13, 19, 12],
        [20, 11, 21, 10, 25, 3, 16, 16],
    ];
    put(Some(0x38), Some(c.bytes(&mut d)), Some(g1(30)), vec![]);
    // Frame 1: 3 levels packed, a pack past the last value, and coded; 2 levels.
    let mut c = whole(0x00, [true, false, true, true]);
    c.bad = Some(250);
    put(Some(0x00), Some(c.bytes(&mut d)), Some(g1(34)), vec![]);
    // Frame 2: maxSB 4 at overall level 4: 5 levels with a pack past the last, 8 and 16.
    let mut c = whole(0x24, [true; 4]);
    c.bad = Some(126);
    put(Some(0x24), Some(c.bytes(&mut d)), Some(g1(28)), vec![]);
    // Frame 3: maxSB 6 at steepness 1, cut within subband 4's samples.
    let mut c = whole(0x76, [false; 4]);
    c.stop = Some((4, 40));
    put(Some(0x76), Some(c.bytes(&mut d)), Some(g1(31)), vec![]);
    // Frame 4: no profile: the chunk is left out.
    put(
        None,
        Some(whole(0x38, [true; 4]).bytes(&mut d)),
        Some(g1(30)),
        vec![],
    );
    // Frame 5: cut where subband 3's samples would start, with too few bits left.
    let mut c = whole(0x2a, [true; 4]);
    c.stop = Some((3, 0));
    put(Some(0x2a), Some(c.bytes(&mut d)), Some(g1(29)), vec![]);
    // Frame 6: no grid 1.
    put(
        Some(0x38),
        Some(whole(0x38, [true; 4]).bytes(&mut d)),
        None,
        vec![],
    );
    // Frame 7: maxSB 2 and 3, under a tone.
    let tones = [tone(0, 20, 0, 40, 2)];
    let more = vec![
        chunk(0x0e, &scale_factors([0; 6]), false),
        chunk(0x18, &group(1, &tones, 7), false),
    ];
    put(
        Some(0x1a),
        Some(whole(0x1a, [false; 4]).bytes(&mut d)),
        Some(g1(33)),
        more,
    );
    put(
        Some(0x13),
        Some(whole(0x13, [true; 4]).bytes(&mut d)),
        Some(g1(30)),
        vec![],
    );
    // Frames 9 and 10: grid 1 alone, the noise running on.
    put(None, None, Some(g1(30)), vec![]);
    put(None, None, Some(g1(30)), vec![]);
    out
}

/// Writes the crafted stream into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// checks that the one committed is what the writer makes.
#[test]
fn crafted_lbr_samples_file_is_current() {
    let name = "lbr-samples.dtshd";
    let data = crafted_samples();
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
