//! The crafted stream for subbands 0 and 1 of the high resolution grid chunk.

use super::noise::{Band, band, grid};
use super::samples::{Digits, TELLING, samples};
use super::writer::{Lsb, chunk};
use super::{FIVE_ONE, frame};
use crate::lbr::residual::samples::quantizer_of;

const FLAT: &[(u32, i32)] = &[(7, 0)];

/// A high resolution grid chunk: `profile`, the 8 LPC code sets (8 codes each: subband 0's first
/// channel's two halves, its second channel's, then subband 1's), then for each subband its
/// stereo byte and both channels' samples, packed where `packed` says, the chunk ending after
/// `stop`'s `(subband, channel, samples)` where given, else the four channels' scale factors and
/// 24 bits of 0.
pub(super) struct High<'a> {
    profile: u8,
    pub(super) lpc: [[u32; 8]; 8],
    stereo: [u32; 2],
    packed: [bool; 4],
    pub(super) scale: [Band<'a>; 4],
    stop: Option<(usize, usize, usize)>,
}

impl High<'_> {
    pub(super) fn bytes(&self, d: &mut Digits) -> Vec<u8> {
        let mut w = Lsb::default();
        w.put(u32::from(self.profile), 8);
        for set in &self.lpc {
            for &c in set {
                w.put(c, 4);
            }
        }
        for subband in 0..2 {
            w.put(self.stereo[subband], 8);
            let q = quantizer_of(self.profile, subband);
            for channel in 0..2 {
                let packed = self.packed[2 * subband + channel];
                match self.stop {
                    Some((s, c, n)) if (s, c) == (subband, channel) => {
                        samples(&mut w, q, packed, n, d, None);
                        return w.bytes();
                    }
                    _ => samples(&mut w, q, packed, 128, d, None),
                }
            }
        }
        for b in self.scale {
            band(&mut w, b);
        }
        w.put(0, 24);
        w.bytes()
    }
}

/// A chunk of `profile` with codes 8, no stereo, every channel packed and at level 30.
pub(super) fn plain(profile: u8) -> High<'static> {
    High {
        profile,
        lpc: [[8; 8]; 8],
        stereo: [0; 2],
        packed: [true; 4],
        scale: [(30, FLAT); 4],
        stop: None,
    }
}

/// The crafted stream, grid 1 flat at level 30 in every frame but one: under each [`TELLING`]
/// level and steepness, each `maxSB` with subbands 0 and 1 whole; LPC codes in every set, at
/// several places, then codes 8, whose first 16 samples take the frame before's second halves;
/// stereo bytes over LPC and levels that differ by channel and change within the frame; a chunk
/// cut within subband 1's first channel, then one of the profile and 3 code sets alone; a
/// frame without grid 1; scale factors cut short and past a band's eighth value; 3 levels
/// coded; and a chunk that ends 20 bits after subband 1's stereo byte starts.
pub(crate) fn crafted_low() -> Vec<u8> {
    let mut d = Digits(3);
    let mut out = Vec::new();
    let mut put = |high: Vec<u8>, grid_1: bool| {
        let mut kids = Vec::new();
        if grid_1 {
            kids.push(chunk(0x30, &grid(&[(30, FLAT); 9], &[]), false));
        }
        kids.push(chunk(0x40, &high, true));
        out.extend(frame(Some(FIVE_ONE), &kids, true));
    };
    for (st, ol) in TELLING {
        for max in 0..8 {
            let h = plain((st << 6) | (ol << 3) | max);
            put(h.bytes(&mut d), true);
        }
    }
    let mut h = plain(0x38);
    h.lpc = [
        [4, 8, 8, 8, 8, 8, 8, 8],
        [8, 12, 8, 8, 8, 8, 8, 8],
        [8, 8, 5, 8, 8, 8, 8, 8],
        [10, 8, 8, 6, 8, 8, 8, 8],
        [9, 7, 8, 8, 11, 8, 8, 8],
        [8, 8, 8, 8, 8, 3, 8, 8],
        [8, 8, 8, 8, 8, 8, 13, 8],
        [6, 8, 8, 8, 8, 8, 8, 2],
    ];
    put(h.bytes(&mut d), true);
    put(plain(0x38).bytes(&mut d), true);
    let mut h = plain(0x38);
    h.stereo = [0x35, 0xa6];
    h.lpc[0] = [5, 8, 8, 8, 8, 8, 8, 8];
    h.lpc[2] = [11, 9, 8, 8, 8, 8, 8, 8];
    h.lpc[7] = [8, 8, 4, 8, 8, 8, 8, 8];
    h.scale = [
        (30, FLAT),
        (26, &[(3, 4), (4, -2)]),
        (33, FLAT),
        (24, &[(1, 3), (6, 0)]),
    ];
    put(h.bytes(&mut d), true);
    let mut h = plain(0x38);
    h.lpc[1] = [3, 8, 8, 8, 8, 8, 8, 8];
    h.stop = Some((1, 0, 50));
    put(h.bytes(&mut d), true);
    let mut h = plain(0x38).bytes(&mut d);
    h.truncate(1 + 3 * 4);
    put(h, true);
    put(plain(0x38).bytes(&mut d), true);
    put(plain(0x38).bytes(&mut d), false);
    // The last band cut short: its first value read, the others 0.
    let mut h = plain(0x38).bytes(&mut d);
    h.truncate(h.len() - 3);
    put(h, true);
    // A distance past the eighth value in subband 0's second channel.
    let mut h = plain(0x38);
    h.scale[1] = (31, &[(4, 1), (6, 2)]);
    put(h.bytes(&mut d), true);
    let mut h = plain(0x00);
    h.packed = [false, true, false, false];
    put(h.bytes(&mut d), true);
    put(plain(0x38).bytes(&mut d), true);
    // Profile 0 gives both subbands 5 levels, 302 bits a channel, so that subband 1's stereo
    // byte starts at bit 876 and a chunk of 112 bytes leaves it 20 bits: the byte is read, and
    // nothing after it.
    let mut h = plain(0x00).bytes(&mut d);
    h.truncate(112);
    put(h, true);
    put(plain(0x38).bytes(&mut d), true);
    out
}

/// 40 frames of a high resolution grid chunk alone, at profile 0x3f, every LPC code 15: filters
/// stable in exact arithmetic that diverge in single precision, in ffmpeg's decoder too (its
/// output passes 1e8 in the first frame and is NaN from the fourth).
pub(crate) fn diverging() -> Vec<u8> {
    let mut d = Digits(9);
    let mut h = plain(0x3f);
    h.lpc = [[15; 8]; 8];
    let mut out = Vec::new();
    for _ in 0..40 {
        let kids = [chunk(0x40, &h.bytes(&mut d), true)];
        out.extend(frame(Some(FIVE_ONE), &kids, true));
    }
    out
}

/// Filters that diverge leave every sample finite and bounded: each frame's filtered samples
/// stay within the filter's bound, 16, or fall back to the samples as read.
#[test]
fn diverging_filters_stay_finite_and_bounded() {
    let data = diverging();
    let mut decoder = crate::lbr::LbrDecoder::new();
    let (mut at, mut frames, mut peak) = (0, 0, 0.0f32);
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        for c in 0..2 {
            for &s in frame.audio.channel(c).unwrap() {
                assert!(s.is_finite(), "frame {frames}");
                peak = peak.max(s.abs());
            }
        }
        at += len;
        frames += 1;
    }
    assert_eq!(frames, 40);
    // The samples as read, at level 30, peak at about 1e-3.
    assert!(peak <= 1.0, "peak {peak}");
}

/// Writes the crafted stream into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// checks that the one committed is what the writer makes.
#[test]
fn crafted_lbr_low_file_is_current() {
    let name = "lbr-low.dtshd";
    let data = crafted_low();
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
