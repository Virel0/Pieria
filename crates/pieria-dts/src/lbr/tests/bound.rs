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
/// profile and codes 8 alone), every set of subbands 0 and 1 and their samples, or both.
#[derive(Clone, Copy)]
enum Part {
    Subband2,
    Low,
    Both,
}

/// The probe stream's runs of frames: how many, the level of subband 2's band of grid 1 and of
/// subbands 0 and 1, the level of grid 1's other bands, which chunks and their codes. The first
/// two runs repeat the randomized run (`runs.rs`) with the largest difference for its spread,
/// its noise one level lower; the last four are a frame near full scale, the loudest frames
/// this writer makes, with and without LPC, and quiet frames.
const RUNS: [(usize, u32, u32, Part, [u32; 8]); 17] = [
    (3, 41, 40, Part::Subband2, [6, 4, 3, 14, 8, 5, 2, 12]),
    (4, 41, 40, Part::Subband2, [12, 11, 10, 12, 12, 11, 8, 8]),
    (1, 30, 20, Part::Subband2, [8; 8]),
    (1, 4, 20, Part::Subband2, [13; 8]),
    (2, 30, 20, Part::Subband2, [13; 8]),
    (4, 30, 20, Part::Subband2, [7; 8]),
    (1, 36, 20, Part::Low, [4, 12, 7, 11, 10, 9, 11, 9]),
    (2, 30, 20, Part::Low, [6, 12, 2, 13, 0, 9, 12, 12]),
    (2, 40, 20, Part::Low, [6, 12, 2, 13, 0, 9, 12, 12]),
    (3, 40, 20, Part::Low, [8; 8]),
    (1, 20, 20, Part::Subband2, [2; 8]),
    (2, 34, 20, Part::Subband2, [2; 8]),
    (3, 30, 20, Part::Subband2, [8; 8]),
    (1, 47, 47, Part::Both, [8; 8]),
    (2, 55, 55, Part::Both, [8; 8]),
    (2, 55, 55, Part::Both, [7; 8]),
    (3, 30, 20, Part::Subband2, [8; 8]),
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
                }
                Part::Low | Part::Both => {
                    let mut high = plain(PROFILE);
                    high.lpc = [codes; 8];
                    high.scale = [(level, FLAT); 4];
                    kids.push(chunk(0x40, &high.bytes(&mut d), true));
                }
            }
            if matches!(part, Part::Subband2 | Part::Both) {
                kids.push(chunk(0x50, &whole(&codes).bytes(&mut d), true));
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

/// The probe stream through the decoder: its samples, left and right in turn, and whether each
/// frame is taken as within the bound.
fn decoded() -> (Vec<f32>, Vec<bool>) {
    let data = crafted_bound();
    let mut decoder = LbrDecoder::new();
    let (mut samples, mut matching) = (Vec::new(), Vec::new());
    let mut at = 0;
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        let (left, right) = (
            frame.audio.channel(0).unwrap(),
            frame.audio.channel(1).unwrap(),
        );
        samples.extend(left.iter().zip(right).flat_map(|(l, r)| [*l, *r]));
        at += len;
        matching.push(decoder.matching);
    }
    (samples, matching)
}

/// How far each frame of `samples` is from a build's whole decode in `tests/files`, in steps of
/// 16-bit PCM: the largest difference of any of its samples on either channel.
fn steps_from(reference: &str, samples: &[f32]) -> Vec<f64> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let bytes = std::fs::read(folder.join(reference)).unwrap();
    let theirs = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b));
    let theirs: Vec<f32> = theirs.collect();
    assert_eq!(theirs.len(), samples.len(), "{reference}");
    let frames = samples.chunks(8192).zip(theirs.chunks(8192));
    frames
        .map(|(p, w)| {
            let apart = p
                .iter()
                .zip(w)
                .map(|(p, w)| (f64::from(*p) - f64::from(*w)).abs());
            apart.fold(0.0, f64::max) / AUDIBLE
        })
        .collect()
}

/// Every frame of the probe stream taken as within the bound is within it, one step of 16-bit
/// PCM (2^-15), in every sample, of two builds of ffmpeg's decoder: the reference build's decode
/// (`tests/files/lbr-bound-reference.f32`) and that of an x86-64 build without fused
/// multiply-adds (`lbr-bound-x86-reference.f32`); the worst is 0.13 of a step off. The frames a
/// step or more off aren't taken: the run that carries a set's error furthest for what its LPC
/// syntheses show (frame 3, 2.85 steps from the reference build, taken with a `CARRY` of 4);
/// codes 13 where loud, and not where quiet; a set in subbands 0 and 1 whose frames are within
/// half a step of the reference build and 2.2 to 69 steps off the other (frames 17 to 20),
/// which only the filter run with the other recursion's coefficients shows; and codes 2 where
/// loud, off the other build alone. The loudest frames the writer makes, at 10 times full
/// scale, are taken with codes 8, and not with codes 7 (frames 32 to 34), where the transforms'
/// share for that peak leaves the LPC syntheses too little room.
#[test]
fn frames_taken_as_within_the_bound_are_within_it() {
    let (samples, matching) = decoded();
    let taken: Vec<usize> = (0..matching.len()).filter(|&i| matching[i]).collect();
    assert_eq!(taken, [6, 7, 8, 14, 15, 23, 29, 30, 31, 35, 36]);
    let arm64 = steps_from("lbr-bound-reference.f32", &samples);
    let x86 = steps_from("lbr-bound-x86-reference.f32", &samples);
    for (name, steps) in [("arm64", &arm64), ("x86-64", &x86)] {
        for &frame in &taken {
            let apart = steps[frame];
            assert!(apart < 0.2, "frame {frame} is {apart} from {name}");
        }
        let loud = steps[30].max(steps[31]);
        assert!(loud > 0.075, "the loudest frames are {loud} from {name}");
    }
    let past = |steps: &[f64]| {
        (0..steps.len())
            .filter(|&i| steps[i] >= 1.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(past(&arm64), [3, 9, 10, 11]);
    assert_eq!(past(&x86), [3, 9, 10, 11, 17, 18, 19, 20, 24, 25, 26]);
    assert!((2.8..2.9).contains(&arm64[3]), "frame 3 is {}", arm64[3]);
    assert!(
        arm64[17..=20].iter().all(|&s| s < 0.5),
        "{:?}",
        &arm64[17..=20]
    );
    assert!(x86[17..=20].iter().all(|&s| s > 2.0), "{:?}", &x86[17..=20]);
}
