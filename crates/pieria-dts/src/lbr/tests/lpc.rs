//! The crafted stream for subband 2's LPC synthesis.

use super::noise::grid;
use super::samples::{Digits, samples};
use super::writer::{Lsb, chunk};
use super::{FIVE_ONE, frame};
use crate::lbr::residual::samples::Quantizer;

/// The quantizer profile of every frame: 16 levels in subbands 2 to 5.
pub(super) const PROFILE: u8 = 0x38;

/// One frame's first time samples chunk: `first` and `second`, the LPC codes of the pair's two
/// channels for subband 2, then `n` of subband 2's samples where given, after its stereo byte;
/// the chunk ends there, or after `extra` zero bits where no samples are given.
pub(super) struct Ts<'a> {
    first: &'a [u32],
    second: [u32; 8],
    n: Option<usize>,
    extra: u32,
}

impl Ts<'_> {
    pub(super) fn bytes(&self, d: &mut Digits) -> Vec<u8> {
        let mut w = Lsb::default();
        for &c in self.first {
            w.put(c, 4);
        }
        for c in self.second {
            w.put(c, 4);
        }
        if let Some(n) = self.n {
            w.put(0x5a, 8);
            samples(&mut w, Quantizer::Sixteen, false, n, d, None);
        } else {
            w.put(0, self.extra);
        }
        w.bytes()
    }
}

/// A chunk of subband 2's codes `first` (the second channel's at 8) and all 128 of its samples.
pub(super) fn whole(first: &[u32]) -> Ts<'_> {
    Ts {
        first,
        second: [8; 8],
        n: Some(128),
        extra: 0,
    }
}

/// The codes 8 but `code` at `place`.
fn one(place: usize, code: u32) -> [u32; 8] {
    let mut codes = [8; 8];
    codes[place] = code;
    codes
}

/// The crafted LPC stream, grid 1 flat at level 30 in every frame but one, and subband 2 at 16
/// levels: frames of every code, each at its own place, one after another, so that each frame's
/// first 16 samples take the frame before's coefficients; codes at two places and at all eight
/// (filters whose poles stay within 0.9 of the origin: nearer 1, the two decoders' rounding
/// grows apart);
/// codes read without samples, a chunk of the first channel's codes alone and a frame without a
/// chunk, each before a frame of samples; a chunk cut within subband 2's samples, whose noise is
/// filtered; the second channel's codes, which change nothing; and grid 1 changing under
/// filtered samples.
pub(crate) fn crafted_lpc() -> Vec<u8> {
    const FLAT: &[(u32, i32)] = &[(7, 0)];
    let flat = || grid(&[(30, FLAT); 9], &[]);
    let mut d = Digits(6);
    let mut out = Vec::new();
    let mut put = |g: Vec<u8>, ts: Option<Vec<u8>>| {
        let mut kids = vec![
            chunk(0x30, &g, false),
            chunk(0x40, &[[PROFILE].as_slice(), &[0x88; 32]].concat(), false),
        ];
        kids.extend(ts.map(|ts| chunk(0x50, &ts, true)));
        out.extend(frame(Some(FIVE_ONE), &kids, true));
    };
    put(flat(), Some(whole(&[8; 8]).bytes(&mut d)));
    for code in 0..16 {
        let codes = one(code as usize % 8, code);
        put(flat(), Some(whole(&codes).bytes(&mut d)));
    }
    let sets: [[u32; 8]; 6] = [
        [3, 12, 8, 8, 8, 8, 8, 8],
        [8, 8, 12, 8, 8, 1, 8, 8],
        [4, 8, 9, 9, 8, 7, 9, 8],
        [8, 12, 8, 9, 9, 10, 8, 9],
        [8, 13, 7, 9, 6, 8, 7, 9],
        [9, 12, 9, 9, 10, 9, 9, 9],
    ];
    for codes in &sets {
        put(flat(), Some(whole(codes).bytes(&mut d)));
    }
    // Codes read, then too few bits for subband 2's samples.
    let ts = Ts {
        first: &one(0, 12),
        second: [8; 8],
        n: None,
        extra: 24,
    };
    put(flat(), Some(ts.bytes(&mut d)));
    put(flat(), Some(whole(&[8; 8]).bytes(&mut d)));
    // The first channel's codes alone: 32 bits.
    let ts = Ts {
        first: &one(1, 4),
        second: [8; 8],
        n: None,
        extra: 0,
    };
    let mut w = ts.bytes(&mut d);
    w.truncate(4);
    put(flat(), Some(w));
    put(flat(), Some(whole(&one(0, 2)).bytes(&mut d)));
    // No chunk: the frame after starts with no coefficients.
    put(flat(), None);
    put(flat(), Some(whole(&one(0, 14)).bytes(&mut d)));
    // Cut after 60 samples.
    let mut ts = whole(&[2, 9, 8, 8, 8, 8, 8, 8]);
    ts.n = Some(60);
    put(flat(), Some(ts.bytes(&mut d)));
    // The second channel's codes.
    let mut ts = whole(&[8; 8]);
    ts.second = [0, 15, 3, 12, 8, 8, 4, 1];
    put(flat(), Some(ts.bytes(&mut d)));
    // Grid 1's first band rising within the frame, the others flat.
    let mut bands = [(30, FLAT); 9];
    bands[0] = (20, &[(3, 6), (4, 0)]);
    put(grid(&bands, &[]), Some(whole(&one(0, 4)).bytes(&mut d)));
    put(flat(), None);
    put(flat(), None);
    out
}

/// Writes the crafted stream into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// checks that the one committed is what the writer makes.
#[test]
fn crafted_lbr_lpc_file_is_current() {
    let name = "lbr-lpc.dtshd";
    let data = crafted_lpc();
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
