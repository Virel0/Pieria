//! The crafted stream for the second time samples chunk.

use super::FIVE_ONE;
use super::noise::grid;
use super::samples::{Digits, TELLING, first_chunk, put_code, samples};
use super::writer::{Lsb, chunk, frame_chunk, header_at, substream};
use crate::lbr::residual::samples::{CODES_GRID_2, CODES_GRID_3, quantizer_of};

/// A second time samples chunk under `profile`: grid 2's second and third bands
/// (`(band, group, values)` for the groups set), then an entry for each of `indices` in turn:
/// the index, grid 3 values the first time its subband comes (before the sixth entry, from
/// `grid_3` in turn) or, before the seventh, those of every subband from 4 to `end`, the
/// stream's `G3AvgOnlyStartSB`, not read yet (`read` lists those the first chunk read), a stereo byte, the coding method (packed where
/// `packed`) and the samples, the chunk ending after `stop`'s entry's first samples where given.
struct Second<'a> {
    profile: u8,
    grid_2: &'a [(usize, usize, [u32; 8])],
    indices: &'a [u32],
    grid_3: &'a [[u32; 8]],
    read: &'a [usize],
    end: usize,
    packed: bool,
    stop: Option<(usize, usize)>,
}

impl Second<'_> {
    fn bytes(&self, d: &mut Digits) -> Vec<u8> {
        let mut w = Lsb::default();
        for band in 1..3 {
            for g in 0..8 {
                match self.grid_2.iter().find(|x| x.0 == band && x.1 == g) {
                    Some((_, _, values)) => {
                        w.put(1, 1);
                        for &v in values {
                            put_code(&mut w, &CODES_GRID_2, v);
                        }
                    }
                    None => w.put(0, 1),
                }
            }
        }
        let mut read: Vec<usize> = self.read.to_vec();
        let mut g3 = self.grid_3.iter().cycle();
        for (position, &index) in (6..).zip(self.indices) {
            w.put(index, 5);
            let subband = (index as usize).max(6);
            let fresh: Vec<usize> = match position {
                12 => (4..self.end).filter(|s| !read.contains(s)).collect(),
                6..12 if !read.contains(&subband) => vec![subband],
                _ => vec![],
            };
            for s in fresh {
                read.push(s);
                for &v in g3.next().unwrap() {
                    put_code(&mut w, &CODES_GRID_3, v);
                }
            }
            w.put(0xa5, 8);
            let q = quantizer_of(self.profile, position);
            match self.stop {
                Some((at, n)) if at == position => {
                    samples(&mut w, q, self.packed, n, d, None);
                    break;
                }
                _ => samples(&mut w, q, self.packed, 128, d, None),
            }
        }
        w.bytes()
    }
}

/// Grid 3 values through every code and the escape.
const GRID_3: [[u32; 8]; 3] = [
    [16, 15, 17, 14, 18, 13, 19, 12],
    [20, 11, 21, 10, 25, 3, 16, 16],
    [16, 16, 17, 17, 15, 15, 16, 16],
];
/// Indices that cover subbands 6 to 31 once each and in another order.
const ONCE: [u32; 12] = [7, 8, 9, 10, 11, 12, 26, 27, 28, 29, 30, 31];
const SHUFFLED: [u32; 12] = [31, 13, 20, 6, 25, 9, 18, 14, 30, 7, 22, 17];

/// The crafted streams for the second time samples chunk, with grid 1, a high resolution grid
/// chunk for the quantizer profile and a first time samples chunk in each frame unless said, at
/// `bit_rate`, which sets `G3AvgOnlyStartSB` (`end`). At 128 kbit/s: all 12 entries with grid
/// 2's second and third bands through their escapes and grid 3 through its, after a first chunk
/// whole and one of LPC codes alone (so that the grid 3 values before the seventh entry include
/// subbands 4 and 5); indices below 6, repeated and in another order; each `maxSB` under
/// quantizers that tell positions 6 and 7 apart; 3, 5 and 2 levels packed and coded; chunks cut
/// within an entry's samples (in subband 10, whose noise then loses its shape), within the grid
/// 3 values before the seventh entry, within a subband's grid 3 values and after the first
/// chunk was cut too; a second chunk
/// without a first and one in a frame without grid 1, both left out; and frames after, the
/// noise running on. At other rates, the frames whose grid 3 values before the seventh entry
/// depend on `end`.
pub(crate) fn crafted_second(bit_rate: u32, end: usize) -> Vec<u8> {
    const FLAT: &[(u32, i32)] = &[(7, 0)];
    let g1 = |level: u32| grid(&[(level, FLAT); 9], &[(2, 17), (12, 14)]);
    let all = bit_rate == 128_000;
    let mut d = Digits(5);
    let mut out = Vec::new();
    let mut put = |profile: u8, first: Option<Vec<u8>>, second: Vec<u8>, level: Option<u32>| {
        let mut kids: Vec<Vec<u8>> = level
            .map(|l| chunk(0x30, &g1(l), false))
            .into_iter()
            .collect();
        kids.push(chunk(
            0x40,
            &[[profile].as_slice(), &[0x88; 32]].concat(),
            false,
        ));
        if let Some(first) = first {
            kids.push(chunk(0x50, &first, true));
        }
        kids.push(chunk(0x60, &second, true));
        let asset = [
            header_at(Some(FIVE_ONE), bit_rate),
            frame_chunk(&kids, true),
        ]
        .concat();
        out.extend(substream(&asset));
    };
    let codes = vec![0x88; 8];
    let g2 = [
        (1, 0, [0, 1, 2, 3, 4, 5, 6, 7]),
        (1, 5, [8, 9, 10, 11, 12, 13, 14, 15]),
        (2, 2, [16, 17, 18, 22, 1, 0, 2, 1]),
        (2, 7, [3, 3, 4, 4, 5, 5, 6, 6]),
    ];
    let mut s = Second {
        profile: 0x38,
        grid_2: &g2,
        indices: &ONCE,
        grid_3: &GRID_3,
        read: &[4, 5],
        end,
        packed: true,
        stop: None,
    };
    // Every entry, after a whole first chunk and after LPC codes alone.
    let first = first_chunk(0x38, None, &mut d);
    put(0x38, Some(first), s.bytes(&mut d), Some(30));
    s.read = &[];
    s.indices = &SHUFFLED;
    put(0x38, Some(codes.clone()), s.bytes(&mut d), Some(32));
    // Indices below 6 and repeated.
    s.grid_2 = &[];
    s.indices = &[3, 6, 9, 9, 0, 13, 20, 20, 31, 30, 29, 6];
    put(0x38, Some(codes.clone()), s.bytes(&mut d), Some(29));
    if all {
        // Each `maxSB` under the levels and steepnesses that give positions 0 to 7 other
        // quantizers, three entries each.
        s.indices = &ONCE;
        for (st, ol) in TELLING {
            for max in 0..8 {
                s.profile = (st << 6) | (ol << 3) | max;
                s.stop = Some((8, 128));
                put(s.profile, Some(codes.clone()), s.bytes(&mut d), Some(30));
            }
        }
        // 3 levels coded, 5 and 2 levels.
        s.stop = None;
        for (profile, packed) in [(0x40, false), (0x20, true), (0xc0, true)] {
            s.profile = profile;
            s.packed = packed;
            put(profile, Some(codes.clone()), s.bytes(&mut d), Some(31));
        }
        // Cut within subband 10's samples.
        s.profile = 0x38;
        s.packed = true;
        s.stop = Some((9, 40));
        put(0x38, Some(codes.clone()), s.bytes(&mut d), Some(30));
    }
    // Cut within the grid 3 values before the seventh entry.
    s.indices = &ONCE;
    s.profile = 0x38;
    s.stop = None;
    let mut cut = s.bytes(&mut d);
    cut.truncate(250);
    put(0x38, Some(codes.clone()), cut, Some(30));
    if all {
        // After a first chunk cut within subband 3.
        s.stop = Some((7, 90));
        let first = first_chunk(0x38, Some((3, 50)), &mut d);
        put(0x38, Some(first), s.bytes(&mut d), Some(30));
        put(0x38, Some(codes.clone()), grid_3_cut(), Some(30));
        // Without a first chunk, and without grid 1.
        s.stop = None;
        put(0x38, None, s.bytes(&mut d), Some(30));
        put(0x38, Some(codes.clone()), s.bytes(&mut d), None);
    }
    // Grid 1 alone, the noise running on.
    for _ in 0..2 {
        let kids = vec![chunk(0x30, &g1(30), false)];
        let asset = [
            header_at(Some(FIVE_ONE), bit_rate),
            frame_chunk(&kids, true),
        ]
        .concat();
        out.extend(substream(&asset));
    }
    out
}

/// A chunk ending within subband 7's grid 3 values: those from 18 bits left on aren't read.
fn grid_3_cut() -> Vec<u8> {
    let mut w = Lsb::default();
    w.put(0, 16);
    w.put(7, 5);
    for _ in 0..8 {
        put_code(&mut w, &CODES_GRID_3, 18);
    }
    assert_eq!(w.len(), 61);
    w.bytes()
}

/// The crafted streams' names, bit rates and the `G3AvgOnlyStartSB` each gives with 5 full-band
/// channels, as measured: 21 below 175,000 bit/s, 24 below 308,000 and 32 from there on.
pub(crate) const SECOND: [(&str, u32, usize); 3] = [
    ("lbr-second.dtshd", 128_000, 21),
    ("lbr-second-24.dtshd", 175_000, 24),
    ("lbr-second-32.dtshd", 308_000, 32),
];

/// Writes the crafted streams into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// checks that the ones committed are what the writer makes.
#[test]
fn crafted_lbr_second_files_are_current() {
    for (name, bit_rate, end) in SECOND {
        let data = crafted_second(bit_rate, end);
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
}
