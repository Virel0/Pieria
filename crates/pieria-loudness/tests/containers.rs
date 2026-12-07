//! Loudness of a file's audio stream through `measure_file`, against what ffmpeg's `ebur128`
//! filter measured in the same files: one file for each container and codec `pieria-audio`
//! decodes, made by its `tests/files/make.sh`.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::PathBuf;

use pieria_core::Limits;
use pieria_loudness::measure_file;

fn files() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pieria-audio/tests/files")
}

#[test]
fn every_container_and_codec_measures_as_ffmpeg_does() {
    let text = std::fs::read_to_string(files().join("reference.txt")).unwrap();
    let mut checked = 0;
    for line in text.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let name = fields[0];
        let number = |i: usize| fields[i].parse::<f64>().unwrap();
        let (samples, integrated) = (number(1) as u64, number(2));
        let (true_peak, sample_peak) = (20.0 * number(3).log10(), 20.0 * number(4).log10());
        let file = std::fs::File::open(files().join(name)).unwrap();
        let meter = measure_file(&file, None, &Limits::default())
            .unwrap()
            .unwrap();
        let measured = meter.loudness();
        assert_eq!(measured.samples, samples, "{name}");
        for (what, ours, theirs) in [
            ("integrated", measured.integrated.unwrap(), integrated),
            ("true peak", measured.true_peak.unwrap(), true_peak),
            ("sample peak", measured.sample_peak.unwrap(), sample_peak),
        ] {
            assert!(
                (ours - theirs).abs() <= 0.1,
                "{name} {what}: {ours:.3} where ffmpeg has {theirs:.3}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 62);
}

#[test]
fn a_stream_it_cant_decode_is_unsupported() {
    let file = std::fs::File::open(files().join("aac-hev2.m4a")).unwrap();
    let refused = measure_file(&file, None, &Limits::default()).unwrap_err();
    assert!(matches!(refused, pieria_core::Error::Unsupported { .. }));
}

#[test]
fn a_stream_whose_layout_changes_is_unsupported() {
    let mut joined = std::fs::read(files().join("ac3.ac3")).unwrap();
    joined.extend(std::fs::read(files().join("ac3-stereo.ac3")).unwrap());
    let refused = measure_file(joined.as_slice(), None, &Limits::default()).unwrap_err();
    assert!(matches!(refused, pieria_core::Error::Unsupported { .. }));
}
