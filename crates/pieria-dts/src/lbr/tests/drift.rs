//! The crafted stream that probes which frames' LPC synthesis matches ffmpeg's decoder, and its
//! check against ffmpeg's decode.

use super::low::plain;
use super::lpc::{PROFILE, whole};
use super::noise::grid;
use super::samples::Digits;
use super::writer::chunk;
use super::{FIVE_ONE, frame};
use crate::lbr::LbrDecoder;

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
/// a frame without the chunks, which does; then a set within the limit.
const RUNS: [(usize, u32, Part, [u32; 8]); 12] = [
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
];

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

/// Every frame of the probe stream whose LPC synthesis is taken as matching ffmpeg's decoder
/// is within the LPC test's tolerance, 3e-6 of each sample plus its block's RMS, of ffmpeg's
/// decode sampled in `tests/files/lbr-drift-reference.txt` (each 256-sample block's RMS and
/// eight of its samples): frames past the drift limit, those that carry its error on, and
/// those after a divergence aren't.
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
        for (k, want) in picks.iter().enumerate() {
            let got = samples[k * 32];
            assert!(
                close(got, want.parse().unwrap(), rms),
                "{line}: sample {k} is {got}"
            );
        }
        let ours = (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / 256.0).sqrt();
        assert!(close(ours as f32, rms, rms), "{line}: RMS {ours}");
        checked += 1;
    }
    // Codes 8 at the start, codes 7 once codes 13's error has died away, and the set within the
    // limit once the divergence is cleared.
    let taken: Vec<usize> = (0..matching.len()).filter(|&i| matching[i]).collect();
    assert_eq!(taken, [0, 1, 28, 29, 52, 53, 54, 55]);
    assert_eq!(checked, 2 * 16 * taken.len());
}
