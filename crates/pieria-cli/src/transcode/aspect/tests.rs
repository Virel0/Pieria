use super::*;

#[test]
fn the_shape_is_what_ffmpegs_scale_leaves() {
    // As ffmpeg 8 gave them, scaling with `scale=-2:H`.
    for (shape, from, to, want) in [
        ([64, 45], [720, 576], [720, 576], Some([64, 45])),
        ([64, 45], [720, 576], [600, 480], Some([64, 45])),
        ([64, 45], [720, 576], [450, 360], Some([64, 45])),
        ([1, 1], [1918, 1080], [852, 480], Some([1918, 1917])),
        ([1, 1], [1280, 534], [1150, 480], Some([2048, 2047])),
        ([1, 1], [1920, 1080], [854, 480], Some([1280, 1281])),
        ([1, 1], [1920, 1080], [1280, 720], None),
    ] {
        assert_eq!(kept(shape, from, to), want, "{shape:?} {from:?} {to:?}");
    }
}

#[test]
fn a_shape_past_16_bits_is_the_nearest_that_fits() {
    let [w, h] = kept([100_003, 100_000], [2, 2], [2, 2]).unwrap();
    assert!(
        (f64::from(w) / f64::from(h) - 1.000_03).abs() < 1e-9,
        "{w}:{h}"
    );
    assert_eq!(kept([0, 1], [2, 2], [2, 2]), None);
    assert_eq!(kept([1, 0], [2, 2], [2, 2]), None);
    // Nothing near fits.
    assert_eq!(kept([1, 1 << 40], [2, 2], [2, 2]), None);
    assert_eq!(kept([u64::MAX, 1], [u32::MAX, 1], [1, u32::MAX]), None);
}

#[test]
fn a_matroska_files_display_size_counts_before_the_streams_shape() {
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let source = std::fs::File::open(files.join("h264-pyramid-176x144.mkv")).unwrap();
    let limits = pieria_core::Limits::default();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let pieria_probe::Details::Video(mut video) = report.streams[0].details.clone() else {
        panic!("not video")
    };
    let mut mkv = pieria_mkv::read(&source, &limits).unwrap();
    let mut shape = |video: &pieria_probe::Video, shown: Option<(u64, u64)>| {
        let track = mkv.tracks[0].video.as_mut().unwrap();
        (track.display_width, track.display_height) = shown.unzip();
        written((&File::Matroska(&mkv), 1), video, [176, 144])
    };
    video.sample_aspect_ratio = None;
    assert_eq!(shape(&video, None), None);
    video.sample_aspect_ratio = Some((12, 11));
    assert_eq!(shape(&video, None), Some([12, 11]));
    // 256 × 144, 16:9, over 176 stored.
    assert_eq!(shape(&video, Some((256, 144))), Some([16, 11]));
    assert_eq!(shape(&video, Some((176, 144))), None);
}
