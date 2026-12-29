//! Files whose pictures are to be shown turned or mirrored: encoded upright, as ffmpeg shows them.

use pieria_mp4::turning;
use pieria_scale::Turn;

use super::*;
use crate::gpu_decode::container::tests::crc32;
use crate::testing::{Saved, saved};

const TURNS: [(i32, bool); 7] = [
    (90, false),
    (180, false),
    (-90, false),
    (180, true),
    (90, true),
    (0, true),
    (-90, true),
];

/// The MP4 file `input` with a matrix in its video's track header that turns it by `degrees`.
fn turned(input: &str, degrees: i32, mirrored: bool) -> Saved {
    let bytes =
        |values: [i32; 9]| -> Vec<u8> { values.iter().flat_map(|v| v.to_be_bytes()).collect() };
    let mut data = std::fs::read(file(input)).unwrap();
    let header = data.windows(4).position(|w| w == b"tkhd").unwrap();
    let plain = bytes(turning(0.0, false));
    let at = data[header..].windows(36).position(|w| w == plain).unwrap() + header;
    data[at..at + 36].copy_from_slice(&bytes(turning(f64::from(degrees), mirrored)));
    saved("turned.mp4", &data)
}

/// An NV12 or P010 picture of 176 by 144, samples of `N` bytes and pairs of `PAIR`, as `turn`
/// turns it.
fn upright<const N: usize, const PAIR: usize>(turn: Turn, picture: &[u8]) -> Vec<u8> {
    let luma = 176 * 144 * N;
    let mut to = vec![0; picture.len()];
    turn.plane::<N>((&picture[..luma], 176), [176, 144], &mut to[..luma]);
    turn.plane::<PAIR>((&picture[luma..], 88), [88, 72], &mut to[luma..]);
    to
}

#[test]
fn a_files_matrix_turns_its_pictures_as_ffmpeg_does() {
    let source = pictures(Path::new(&file("h264-pyramid-176x144.mp4")));
    let answers = std::fs::read_to_string(file("turned-176x144.crcs")).unwrap();
    for line in answers.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let turn = Turn::new(fields[0].parse().unwrap(), fields[1] == "mirrored").unwrap();
        let sums: Vec<u32> = fields[2..]
            .iter()
            .map(|sum| u32::from_str_radix(sum, 16).unwrap())
            .collect();
        let own: Vec<u32> = source[..2]
            .iter()
            .map(|(_, p)| crc32(&upright::<1, 2>(turn, p)))
            .collect();
        assert_eq!(own, sums, "{line}");
    }
    assert_eq!(answers.lines().count(), TURNS.len());
}

#[test]
fn turned_pictures_are_encoded_upright() {
    let source = pictures(Path::new(&file("h264-pyramid-176x144.mp4")));
    for (degrees, mirrored) in TURNS {
        let input = turned("h264-pyramid-176x144.mp4", degrees, mirrored);
        let turn = Turn::new(degrees, mirrored).unwrap();
        let name = format!("turned{degrees}{mirrored}.mp4");
        let (out, done) = run(&name, input.to_str().unwrap(), "--format mp4 --qp 4");
        let summary = done.unwrap();
        assert_eq!([summary.width, summary.height], turn.sides([176, 144]));
        let coded = pictures(&out);
        assert_eq!(coded.len(), source.len());
        for ((_, coded), (_, source)) in coded.iter().zip(&source) {
            let error = error(coded, &upright::<1, 2>(turn, source));
            assert!(error < 1.0, "{degrees} {mirrored}: {error}");
        }
        // The file made is shown as it's stored.
        let report = pieria_probe::probe(&open(&out.clone().into()).unwrap(), &Limits::default());
        let Details::Video(v) = &report.unwrap().streams[0].details else {
            panic!("the first stream is the video");
        };
        assert_eq!((v.rotation, v.mirrored), (None, false));
        let _ = std::fs::remove_file(out);
    }
}

#[test]
fn ten_bit_pictures_are_turned_too() {
    let source = pictures(Path::new(&file("hevc-main10-176x144.mp4")));
    let input = turned("hevc-main10-176x144.mp4", 90, false);
    let extra = "--format mp4 --codec h265 --qp 4";
    let (out, done) = run("turned10.mp4", input.to_str().unwrap(), extra);
    let summary = done.unwrap();
    let shape = (summary.width, summary.height, summary.bit_depth);
    assert_eq!(shape, (144, 176, 10));
    let turn = Turn::new(90, false).unwrap();
    let samples = |p: &[u8]| -> Vec<f64> {
        let pairs = p.as_chunks::<2>().0.iter();
        pairs
            .map(|&s| f64::from(u16::from_le_bytes(s) >> 6))
            .collect()
    };
    for ((_, coded), (_, source)) in pictures(&out).iter().zip(&source) {
        let (coded, want) = (samples(coded), samples(&upright::<2, 4>(turn, source)));
        assert_eq!(coded.len(), want.len());
        let squares: f64 = coded.iter().zip(&want).map(|(a, b)| (a - b).powi(2)).sum();
        // In steps of 10 bits.
        assert!(squares / (want.len() as f64) < 16.0);
    }
    let _ = std::fs::remove_file(out);
}

#[test]
fn sizes_asked_for_are_the_upright_pictures() {
    let input = turned("h264-pyramid-176x144.mp4", 90, false);
    // Upright they're 144 by 176; scaled as they're coded, then turned.
    let turn = Turn::new(90, false).unwrap();
    for (extra, size) in [("--height 88", [72, 88]), ("--scale 100x120", [100, 120])] {
        let name = format!("turned{}.mp4", size[0]);
        let extra = format!("--format mp4 --qp 4 {extra}");
        let (out, done) = run(&name, input.to_str().unwrap(), &extra);
        let summary = done.unwrap();
        assert_eq!([summary.width, summary.height], size);
        let settings = scaling([176, 144], turn.sides(size));
        let mut scaler = pieria_scale::Scaler::new(&settings, &Limits::default()).unwrap();
        let source = pictures(Path::new(&file("h264-pyramid-176x144.mp4")));
        for ((_, coded), (_, source)) in pictures(&out).iter().zip(&source) {
            let mut scaled = Vec::new();
            scaler.picture(source, &mut scaled).unwrap();
            let [w, h] = turn.sides(size).map(|side| side as usize);
            let mut want = vec![0; scaled.len()];
            let (luma, chroma) = scaled.split_at(w * h);
            turn.plane::<1>((luma, w), [w, h], &mut want[..w * h]);
            turn.plane::<2>((chroma, w / 2), [w / 2, h / 2], &mut want[w * h..]);
            let error = error(coded, &want);
            assert!(error < 1.0, "{extra}: {error}");
        }
        let _ = std::fs::remove_file(out);
    }
}

#[test]
fn subtitles_are_upright_and_at_the_bottom_of_the_picture_shown() {
    let script = saved("turned.srt", b"1\n00:00:00,000 --> 00:00:09,000\nMMMM\n");
    for (degrees, mirrored) in [(90, false), (180, false), (-90, true)] {
        let input = turned("h264-pyramid-176x144.mp4", degrees, mirrored);
        let input = input.to_str().unwrap();
        let extra = format!(
            "--format mp4 --qp 4 --subtitles {}",
            script.to_str().unwrap()
        );
        let (with, done) = run("turned-with.mp4", input, &extra);
        let [w, h] = done.map(|s| [s.width as usize, s.height as usize]).unwrap();
        let (without, done) = run("turned-without.mp4", input, "--format mp4 --qp 4");
        done.unwrap();
        let ([with, without], first) = ([pictures(&with), pictures(&without)], w * h);
        // The rows of the first picture the text changes, and the columns.
        let changed: Vec<usize> = (0..first)
            .filter(|&n| with[0].1[n].abs_diff(without[0].1[n]) > 60)
            .collect();
        let span = |of: &dyn Fn(usize) -> usize| {
            let at = || changed.iter().map(|&n| of(n));
            (at().min().unwrap(), at().max().unwrap())
        };
        let (rows, columns) = (span(&|n| n / w), span(&|n| n % w));
        assert!(
            rows.0 > h * 3 / 4,
            "{degrees} {mirrored}: rows {rows:?} of {h}"
        );
        // One line of text, centred: wider than it's high.
        assert!(
            columns.1 - columns.0 > 2 * (rows.1 - rows.0),
            "{columns:?} {rows:?}"
        );
        assert!(
            (columns.0 + columns.1).abs_diff(w) < 12,
            "{columns:?} of {w}"
        );
    }
}

#[test]
fn an_angle_between_quarter_turns_is_refused_before_anything_is_written() {
    let input = turned("h264-pyramid-176x144.mp4", 45, false);
    let (out, done) = run("turned45.mp4", input.to_str().unwrap(), "--format mp4");
    assert_eq!(done.unwrap_err().code, 4);
    assert!(!out.exists());
}
