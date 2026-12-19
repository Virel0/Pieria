//! The crafted stream that probes which frames' LPC synthesis matches ffmpeg's decoder, and its
//! check against ffmpeg's decode.

use super::low::plain;
use super::lpc::{PROFILE, whole};
use super::noise::grid;
use super::samples::Digits;
use super::writer::chunk;
use super::{FIVE_ONE, frame};
use crate::lbr::{AUDIBLE, LbrDecoder};

/// Which chunks a frame of the probe stream has: subband 2's LPC and samples, with a high
/// resolution grid chunk of the profile and codes 8 alone; that chunk with the codes for every
/// set of subbands 0 and 1 and their samples; both; or neither.
#[derive(Clone, Copy)]
enum Part {
    Subband2,
    Low,
    Both,
    Neither,
}

/// The probe stream's runs of frames: how many, grid 1's level, which chunks and their codes.
/// Codes 8; a set just past the drift limit on its own in subband 2, then in subbands 0 and 1,
/// and codes 6, as ffmpeg's decoder takes them with other arithmetic; codes 13, then codes 14
/// at a level low enough for its samples to stay within the bound, whose error codes 7 carry
/// on; codes 15, which diverge, then codes 8, which ffmpeg's decoder doesn't recover from, then
/// a frame without the chunks, which does; then a set within the limit. Then, in subbands 0 and
/// 1 and in subband 2, a set past the limit whose error a set within it carries on, missed by
/// coefficients rounded at each step of their recursion rather than in fused multiply-adds; and
/// after a silent frame without the chunks, [`DECAYING`] and [`GROWING`], whose samples are
/// silent after their first frame.
const RUNS: [(usize, u32, Part, [u32; 8]); 21] = [
    (2, 30, Part::Both, [8; 8]),
    (6, 30, Part::Subband2, [8, 5, 9, 8, 7, 3, 8, 2]),
    (6, 30, Part::Low, [8, 5, 9, 8, 7, 3, 8, 2]),
    (6, 30, Part::Subband2, [6; 8]),
    (4, 30, Part::Low, [13; 8]),
    (6, 30, Part::Low, [7; 8]),
    (4, 20, Part::Subband2, [14; 8]),
    (6, 20, Part::Subband2, [7; 8]),
    (6, 30, Part::Both, [15; 8]),
    (4, 30, Part::Both, [8; 8]),
    (1, 30, Part::Neither, [8; 8]),
    (5, 30, Part::Both, [7, 8, 9, 9, 8, 8, 6, 8]),
    (3, 30, Part::Low, [10, 13, 2, 3, 12, 8, 11, 6]),
    (7, 30, Part::Low, [10, 8, 7, 8, 9, 5, 10, 3]),
    (3, 30, Part::Subband2, [3, 10, 3, 2, 11, 9, 9, 14]),
    (7, 30, Part::Subband2, [7, 11, 10, 6, 6, 6, 6, 11]),
    (1, 60, Part::Neither, [8; 8]),
    (1, 1, Part::Subband2, DECAYING),
    (7, 60, Part::Subband2, DECAYING),
    (1, 1, Part::Subband2, GROWING),
    (5, 60, Part::Subband2, GROWING),
];

/// Two sets past the drift limit whose filters decay and grow in single precision with the
/// coefficients' recursion done in fused multiply-adds, and the other way round without them.
const DECAYING: [u32; 8] = [15, 12, 14, 14, 0, 0, 0, 2];
const GROWING: [u32; 8] = [15, 14, 1, 0, 1, 0, 0, 2];

/// The probe stream: grid 1 flat in every frame, and the chunks of [`RUNS`], every sample read
/// at 16 levels.
pub(crate) fn crafted_drift() -> Vec<u8> {
    const FLAT: &[(u32, i32)] = &[(7, 0)];
    let mut d = Digits(12);
    let mut out = Vec::new();
    for (count, level, part, codes) in RUNS {
        for _ in 0..count {
            let mut kids = vec![chunk(0x30, &grid(&[(level, FLAT); 9], &[]), false)];
            match part {
                Part::Subband2 => {
                    let high = [[PROFILE].as_slice(), &[0x88; 32]].concat();
                    kids.push(chunk(0x40, &high, false));
                }
                Part::Low | Part::Both => {
                    let mut high = plain(PROFILE);
                    high.lpc = [codes; 8];
                    kids.push(chunk(0x40, &high.bytes(&mut d), true));
                }
                Part::Neither => {}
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
fn crafted_lbr_drift_file_is_current() {
    let name = "lbr-drift.dtshd";
    let data = crafted_drift();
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
const TIGHT: [usize; 7] = [0, 1, 29, 52, 53, 54, 55];

/// Every frame of the probe stream taken as within the audibility bound of ffmpeg's decoder is
/// within it, one step of 16-bit PCM, of ffmpeg's decode sampled in
/// `tests/files/lbr-drift-reference.txt` (each 256-sample block's RMS and eight of its
/// samples), and the [`TIGHT`] frames within the LPC test's tolerance, 3e-6 of each sample plus
/// its block's RMS: frames that carry a loud error on, those after a divergence and those of
/// sets that count as diverging aren't taken.
#[test]
fn frames_taken_as_matching_match_ffmpeg() {
    let data = crafted_drift();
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
    let text = std::fs::read_to_string(folder.join("lbr-drift-reference.txt")).unwrap();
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
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(
            (ours - f64::from(rms)).abs() < AUDIBLE,
            "{line}: RMS {ours}"
        );
        assert!(!tight || close(ours as f32, rms, rms), "{line}: RMS {ours}");
        checked += 1;
    }
    // Every frame up to codes 13, whose error codes 7 carry on for 4 frames, as they do codes
    // 14's; then from 2 frames after the frame without chunks that clears codes 15's
    // divergence up to the sets that decay and grow, which count as diverging.
    let taken: Vec<usize> = (0..matching.len()).filter(|&i| matching[i]).collect();
    let runs = [0..=19, 28..=29, 38..=39, 52..=76];
    assert_eq!(taken, runs.into_iter().flatten().collect::<Vec<_>>());
    assert!(TIGHT.iter().all(|frame| taken.contains(frame)));
    assert_eq!(checked, 2 * 16 * taken.len());
}

/// Past the drift limit no frame matches ffmpeg's decoder, but whether its filter decays or grows
/// is decided by its coefficients alone: the left channel's RMS in each frame of the runs of
/// [`DECAYING`] and [`GROWING`] is within a factor of 4 of ffmpeg's (2.4 at most), where with the
/// coefficients' recursion rounded at each step it is 11 times ffmpeg's within 4 frames of the
/// first and 26 times below it in the fifth of the second.
#[test]
fn filters_past_the_drift_limit_decay_and_grow_as_ffmpeg_s() {
    let data = crafted_drift();
    let mut decoder = LbrDecoder::new();
    let mut left = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        left.extend_from_slice(frame.audio.channel(0).unwrap());
        at += len;
    }
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(folder.join("lbr-drift-reference.txt")).unwrap();
    let mut energy = vec![0.0f64; left.len() / 4096];
    for line in text.lines().filter(|l| l.starts_with("0 ")) {
        let fields: Vec<&str> = line.split(' ').collect();
        let block = fields[1].parse::<usize>().unwrap();
        energy[block / 16] += fields[2].parse::<f64>().unwrap().powi(2) / 16.0;
    }
    let mut first = 0;
    let mut frames = Vec::new();
    for (count, _, _, codes) in RUNS {
        if codes == DECAYING || codes == GROWING {
            frames.extend(first..first + count);
        }
        first += count;
    }
    assert_eq!(frames.len(), 14);
    for f in frames {
        let ours = left[f * 4096..][..4096]
            .iter()
            .map(|&s| f64::from(s).powi(2))
            .sum::<f64>();
        let ratio = (ours / 4096.0 / energy[f]).sqrt();
        assert!(
            (0.25..=4.0).contains(&ratio),
            "frame {f}: {ratio} of ffmpeg's RMS"
        );
    }
}
