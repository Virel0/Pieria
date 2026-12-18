//! The crafted stream that probes which frames stay within the audibility bound of ffmpeg's
//! decoder, and its check against ffmpeg's decode.

use super::low::plain;
use super::lpc::{PROFILE, whole};
use super::noise::grid;
use super::samples::Digits;
use super::writer::chunk;
use super::{FIVE_ONE, frame};
use crate::lbr::{AUDIBLE, LbrDecoder, within};

/// Where a run's codes go: subband 2's LPC and samples (with a high resolution grid chunk of the
/// profile and codes 8 alone), or every set of subbands 0 and 1 and their samples.
#[derive(Clone, Copy)]
enum Part {
    Subband2,
    Low,
}

/// The probe stream's runs of frames: how many, the level of subband 2's band of grid 1 and of
/// subbands 0 and 1, the level of grid 1's other bands, which chunks and their codes.
const RUNS: [(usize, u32, u32, Part, [u32; 8]); 13] = [
    (3, 41, 40, Part::Subband2, [6, 4, 3, 14, 8, 5, 2, 12]),
    (4, 41, 40, Part::Subband2, [12, 11, 10, 12, 12, 11, 8, 8]),
    (2, 30, 20, Part::Subband2, [8; 8]),
    (4, 4, 20, Part::Subband2, [13; 8]),
    (4, 30, 20, Part::Subband2, [13; 8]),
    (6, 30, 20, Part::Subband2, [7; 8]),
    (4, 36, 20, Part::Low, [4, 12, 7, 11, 10, 9, 11, 9]),
    (4, 30, 20, Part::Low, [6, 12, 2, 13, 0, 9, 12, 12]),
    (4, 40, 20, Part::Low, [6, 12, 2, 13, 0, 9, 12, 12]),
    (5, 40, 20, Part::Low, [8; 8]),
    (4, 20, 20, Part::Subband2, [2; 8]),
    (4, 34, 20, Part::Subband2, [2; 8]),
    (5, 30, 20, Part::Subband2, [8; 8]),
];

/// The probe stream: grid 1 flat in every frame, and the chunks of [`RUNS`], every sample read
/// at 16 levels.
pub(crate) fn crafted_bound() -> Vec<u8> {
    const FLAT: &[(u32, i32)] = &[(7, 0)];
    let mut d = Digits(100_103);
    let mut out = Vec::new();
    for (count, level, others, part, codes) in RUNS {
        for _ in 0..count {
            let mut bands = [(others, FLAT); 9];
            bands[0] = (level, FLAT);
            let mut kids = vec![chunk(0x30, &grid(&bands, &[]), false)];
            match part {
                Part::Subband2 => {
                    let high = [[PROFILE].as_slice(), &[0x88; 32]].concat();
                    kids.push(chunk(0x40, &high, false));
                    kids.push(chunk(0x50, &whole(&codes).bytes(&mut d), true));
                }
                Part::Low => {
                    let mut high = plain(PROFILE);
                    high.lpc = [codes; 8];
                    high.scale = [(level, FLAT); 4];
                    kids.push(chunk(0x40, &high.bytes(&mut d), true));
                }
            }
            out.extend(frame(Some(FIVE_ONE), &kids, true));
        }
    }
    out
}

/// Writes the crafted stream into the folder `PIERIA_WRITE_CRAFTED` names, for `make.sh`, and
/// checks that the one committed is what the writer makes.
#[test]
fn crafted_lbr_bound_file_is_current() {
    let name = "lbr-bound.dtshd";
    let data = crafted_bound();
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

/// The bound weighs what the LPC syntheses may add against the frame's peak: a frame without
/// LPC is within it up to a peak of 15, one at a peak of 0.5 up to a spread of 4.6e-7, and
/// none where the spread isn't known.
#[test]
fn the_bound_weighs_the_spread_and_the_peak() {
    assert!(within(0.0, &[0.0; 8]));
    assert!(within(0.0, &[1.0, -15.0]));
    assert!(!within(0.0, &[1.0, -15.5]));
    assert!(within(4.6e-7, &[0.5, 0.0]));
    assert!(!within(4.7e-7, &[0.5, 0.0]));
    assert!(!within(4.6e-7, &[0.5, 4.0]));
    assert!(!within(f64::INFINITY, &[0.0; 8]));
}

/// The probe stream through the decoder: both channels, and whether each frame is taken as
/// within the bound.
fn decoded() -> ([Vec<f32>; 2], Vec<bool>) {
    let data = crafted_bound();
    let mut decoder = LbrDecoder::new();
    let mut channels = [Vec::new(), Vec::new()];
    let mut matching = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        for (c, channel) in channels.iter_mut().enumerate() {
            channel.extend_from_slice(frame.audio.channel(c).unwrap());
        }
        at += len;
        matching.push(decoder.matching);
    }
    (channels, matching)
}

/// Every frame of the probe stream taken as within the bound is within it, one step of 16-bit
/// PCM (2^-15), of two builds of ffmpeg's decoder: the reference build's decode, sampled in
/// `tests/files/lbr-bound-reference.txt` (each 256-sample block's RMS and eight of its
/// samples), and that of an x86-64 build without fused multiply-adds, in
/// `lbr-bound-x86-reference.txt`. The frames whose samples there are outside it aren't taken:
/// the run that carries a set's error furthest for what its LPC syntheses show (frame 3, 2.85
/// steps off, taken with a `CARRY` of 4); codes 13 and codes 2 where loud, and not where quiet;
/// and a set in subbands 0 and 1 whose frames are within 0.7 of a step of the reference build
/// and up to 131 steps off the other (frames 27 to 35), which only the filter run with the
/// other recursion's coefficients shows.
#[test]
fn frames_taken_as_within_the_bound_are_within_it() {
    let (channels, matching) = decoded();
    let taken: Vec<usize> = (0..matching.len()).filter(|&i| matching[i]).collect();
    let runs = [6..=12, 20..=26, 38..=43, 51..=52];
    assert_eq!(taken, runs.into_iter().flatten().collect::<Vec<_>>());
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let outside = |reference: &str| {
        let text = std::fs::read_to_string(folder.join(reference)).unwrap();
        let mut outside = vec![false; matching.len()];
        let mut checked = 0;
        for line in text.lines() {
            let fields: Vec<&str> = line.split(' ').collect();
            let [channel, block, _, picks @ ..] = fields.as_slice() else {
                panic!("a short line");
            };
            let block = block.parse::<usize>().unwrap();
            let samples = &channels[channel.parse::<usize>().unwrap()][block * 256..][..256];
            for (k, want) in picks.iter().enumerate() {
                let apart = (f64::from(samples[k * 32]) - want.parse::<f64>().unwrap()).abs();
                assert!(
                    !matching[block / 16] || apart < AUDIBLE,
                    "{reference} {line}: sample {k} is {apart} off"
                );
                outside[block / 16] |= apart >= AUDIBLE;
            }
            checked += usize::from(matching[block / 16]);
        }
        assert_eq!(checked, 2 * 16 * taken.len());
        (0..outside.len())
            .filter(|&i| outside[i])
            .collect::<Vec<_>>()
    };
    assert_eq!(
        outside("lbr-bound-reference.txt"),
        [3, 13, 14, 15, 16, 17, 47]
    );
    let runs = [3..=3, 13..=17, 28..=35, 44..=48];
    assert_eq!(
        outside("lbr-bound-x86-reference.txt"),
        runs.into_iter().flatten().collect::<Vec<_>>()
    );
}
