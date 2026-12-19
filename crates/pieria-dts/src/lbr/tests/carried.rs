//! The crafted stream that probes how long error carried on from a code set past the drift limit
//! keeps a frame from matching ffmpeg's decoder, and its check against ffmpeg's decode.

use super::low::plain;
use super::lpc::{PROFILE, whole};
use super::noise::grid;
use super::samples::Digits;
use super::writer::chunk;
use super::{FIVE_ONE, frame};
use crate::lbr::{AUDIBLE, LbrDecoder};

/// Where a run's codes go: subband 2's LPC and samples (with a high resolution grid chunk of the
/// profile and codes 8 alone), or every set of subbands 0 and 1 and their samples.
#[derive(Clone, Copy)]
enum Part {
    Subband2,
    Low,
}

/// The probe stream's runs of frames: how many, which chunks and their codes. Each pair is 3
/// frames of a set past the drift limit, then 9 of one within it whose filter carries the first
/// set's error on for frames after the drift limit and the reach no longer keep them from
/// matching; a frame of codes 8 starts each pair afresh.
const RUNS: [(usize, Part, [u32; 8]); 12] = [
    (2, Part::Subband2, [8; 8]),
    (3, Part::Subband2, [1, 2, 2, 1, 2, 2, 2, 3]),
    (9, Part::Subband2, [7, 7, 7, 6, 6, 6, 6, 6]),
    (1, Part::Subband2, [8; 8]),
    (3, Part::Subband2, [11, 14, 13, 12, 14, 10, 13, 10]),
    (9, Part::Subband2, [7, 6, 6, 6, 7, 6, 6, 7]),
    (1, Part::Low, [8; 8]),
    (3, Part::Low, [12, 8, 14, 13, 15, 11, 12, 8]),
    (9, Part::Low, [6, 8, 6, 3, 6, 7, 8, 7]),
    (1, Part::Low, [8; 8]),
    (3, Part::Low, [4, 4, 8, 2, 12, 12, 2, 3]),
    (9, Part::Low, [6, 7, 6, 7, 6, 5, 6, 7]),
];

/// The probe stream: grid 1 flat at level 30 in every frame, and the chunks of [`RUNS`], every
/// sample read at 16 levels.
pub(crate) fn crafted_carried() -> Vec<u8> {
    const FLAT: &[(u32, i32)] = &[(7, 0)];
    let mut d = Digits(21);
    let mut out = Vec::new();
    for (count, part, codes) in RUNS {
        for _ in 0..count {
            let mut kids = vec![chunk(0x30, &grid(&[(30, FLAT); 9], &[]), false)];
            match part {
                Part::Subband2 => {
                    let high = [[PROFILE].as_slice(), &[0x88; 32]].concat();
                    kids.push(chunk(0x40, &high, false));
                    kids.push(chunk(0x50, &whole(&codes).bytes(&mut d), true));
                }
                Part::Low => {
                    let mut high = plain(PROFILE);
                    high.lpc = [codes; 8];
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
fn crafted_lbr_carried_file_is_current() {
    let name = "lbr-carried.dtshd";
    let data = crafted_carried();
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

/// The frames that the drift and carried error limits took as matching ffmpeg's decoder, which
/// stay held to the LPC test's tolerance.
const TIGHT: [usize; 3] = [0, 1, 27];

/// Every frame of the probe stream taken as within the audibility bound of ffmpeg's decoder is
/// within it, one step of 16-bit PCM, of ffmpeg's decode sampled in
/// `tests/files/lbr-carried-reference.txt`, and the [`TIGHT`] frames within the LPC test's
/// tolerance, 3e-6 of each sample plus its block's RMS: the frames of each pair's first set,
/// and those that carry its error on while it is loud, aren't taken.
#[test]
fn frames_after_a_set_past_the_limit_match_ffmpeg_where_taken_as_matching() {
    let data = crafted_carried();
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
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(folder.join("lbr-carried-reference.txt")).unwrap();
    let close = |got: f32, want: f32, rms: f32| (got - want).abs() <= 3e-6 * (want.abs() + rms);
    let mut checked = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [channel, block, rms, picks @ ..] = fields.as_slice() else {
            panic!("a short line");
        };
        let block = block.parse::<usize>().unwrap();
        if !matching[block / 16] {
            continue;
        }
        let rms: f32 = rms.parse().unwrap();
        let samples = &channels[channel.parse::<usize>().unwrap()][block * 256..][..256];
        let tight = TIGHT.contains(&(block / 16));
        for (k, want) in picks.iter().enumerate() {
            let (got, want) = (samples[k * 32], want.parse::<f32>().unwrap());
            let apart = f64::from((got - want).abs());
            assert!(apart < AUDIBLE, "{line}: sample {k} is {got}");
            assert!(
                !tight || close(got, want, rms),
                "{line}: sample {k} is {got}"
            );
        }
        checked += 1;
    }
    // Codes 8 at the start; of the first three pairs, the second set from its fourth frame on,
    // once the first set's error has died away and its frames no longer reach; and the whole
    // fourth pair, whose first set strays little at this level.
    let taken: Vec<usize> = (0..matching.len()).filter(|&i| matching[i]).collect();
    let runs = [0..=1, 8..=14, 21..=27, 34..=52];
    assert_eq!(taken, runs.into_iter().flatten().collect::<Vec<_>>());
    assert!(TIGHT.iter().all(|frame| taken.contains(frame)));
    assert_eq!(checked, 2 * 16 * taken.len());
}
