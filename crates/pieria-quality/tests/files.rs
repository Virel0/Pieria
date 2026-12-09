//! Scores the frames `tests/files/make.sh` makes and checks the 8×8 block window against the
//! scores ffmpeg's `ssim` filter gave in `reference.txt`, to within 2e-6: ffmpeg prints 6
//! decimals, half of 1e-6 either way, and its own arithmetic differs from Pieria's exact sums by
//! up to about 1e-6 more (`docs/observations/ssim.md`).

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::path::PathBuf;

use pieria_core::{Limits, Threads};
use pieria_quality::{Format, Layout, Summary, Window, compare};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

fn score(format: &str, size: &str, reference: &str, copy: &str, window: Window) -> Summary {
    let (w, h) = size.split_once('x').unwrap();
    let format = Format::from_name(format).unwrap();
    let limits = Limits::default();
    let layout = Layout::new(format, w.parse().unwrap(), h.parse().unwrap(), &limits).unwrap();
    let a = std::fs::read(folder().join(reference)).unwrap();
    let b = std::fs::read(folder().join(copy)).unwrap();
    compare(&a, &b, &layout, window, &limits, Threads::new(2)).unwrap()
}

#[test]
fn blocks_give_what_ffmpeg_gives() {
    let reference = std::fs::read_to_string(folder().join("reference.txt")).unwrap();
    let (mut summary, mut checked, mut worst) = (None, 0, 0.0f64);
    for line in reference.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if !line.starts_with(' ') {
            summary = Some(score(
                words[0],
                words[1],
                words[2],
                words[3],
                Window::Blocks,
            ));
            continue;
        }
        let frame = &summary.as_ref().unwrap().frames[words[0].parse::<usize>().unwrap() - 1];
        let ours = [frame.y, frame.u, frame.v, frame.all];
        for (ours, theirs) in ours.iter().zip(&words[1..]) {
            let theirs: f64 = theirs.parse().unwrap();
            worst = worst.max((ours - theirs).abs());
            assert!((ours - theirs).abs() < 2e-6, "{line}: {ours}");
            checked += 1;
        }
    }
    assert_eq!(checked, 4 * 24, "the reference's scores weren't all read");
    assert!(worst > 0.0, "{worst}");
}

#[test]
fn nv12_and_p010_score_as_their_planar_twins() {
    for window in [Window::Gaussian, Window::Blocks] {
        for (format, twin, size, pair) in [
            ("nv12", "yuv420p", "64x36", ["source8", "encoded8"]),
            ("p010", "yuv420p10le", "64x36", ["source10", "encoded10"]),
        ] {
            let ext = if format == "nv12" { "nv12" } else { "p010" };
            let [a, b] = pair.map(|p| format!("{p}.{ext}"));
            let [c, d] = pair.map(|p| format!("{p}.yuv"));
            let got = score(format, size, &a, &b, window);
            assert_eq!(
                got,
                score(twin, size, &c, &d, window),
                "{format} {window:?}"
            );
            assert!(got.mean.y < 0.95, "{format}: {:?}", got.mean);
        }
    }
}

#[test]
fn the_gaussian_window_scores_worse_copies_lower() {
    let means: Vec<f64> = ["source8", "encoded8", "blur8", "noise8"]
        .iter()
        .map(|copy| {
            let s = score(
                "yuv420p",
                "64x36",
                "source8.yuv",
                &format!("{copy}.yuv"),
                Window::Gaussian,
            );
            s.mean.all
        })
        .collect();
    assert_eq!(means[0], 1.0);
    assert!(means.windows(2).all(|w| w[0] > w[1]), "{means:?}");
}
