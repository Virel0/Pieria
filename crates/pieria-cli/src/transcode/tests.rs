use super::encoders::{MOST_PICTURES, VideoCodec};
use super::*;

#[test]
fn widths_follow_ffmpegs_scale_to_a_height() {
    // As ffmpeg's `scale=-2:H` gave them (ffmpeg 8, observed).
    for (w, h, to, want) in [
        (1920, 1080, 720, 1280),
        (1920, 1080, 480, 854),
        (1920, 800, 720, 1728),
        (1440, 1080, 480, 640),
        (1918, 1080, 720, 1278),
        (1918, 1080, 480, 852),
        (1000, 562, 720, 1282),
        (1280, 534, 720, 1726),
        (1280, 534, 480, 1150),
        (720, 576, 720, 900),
    ] {
        assert_eq!(even_width(w, h, to), want, "{w}x{h} to {to}");
    }
}

#[test]
fn a_call_takes_the_longest_segment_with_two_to_spare() {
    let s = 1_000_000_000;
    assert_eq!(gop(&[0, 6 * s, 12 * s], 0, [24_000, 1001]), 145);
    assert_eq!(gop(&[0, 6 * s, 20 * s], 1, [25, 1]), 352);
    // One segment: six seconds' worth.
    assert_eq!(gop(&[0], 0, [30, 1]), 182);
    assert_eq!(gop(&[0, 100_000 * s], 0, [60, 1]), MOST_PICTURES);
}

#[test]
fn the_encoders_frame_rate_falls_back_to_24() {
    assert_eq!(frame_rate(Some((24_000, 1001))), [24_000, 1001]);
    assert_eq!(frame_rate(None), [24, 1]);
    assert_eq!(frame_rate(Some((0, 1))), [24, 1]);
    assert_eq!(frame_rate(Some((1 << 40, 1))), [24, 1]);
}

#[test]
fn the_depth_follows_the_codec_and_tone_mapping() {
    let mut o = options::options(
        &[
            "in.mkv", "out", "--video", "0", "--starts", "0", "--codec", "h265",
        ]
        .map(OsString::from),
    )
    .unwrap();
    assert_eq!(target_depth(&o, 10), 10);
    assert_eq!(target_depth(&o, 8), 8);
    o.processing.tonemap = Some(203);
    assert_eq!(target_depth(&o, 10), 8);
    o.depth = Some(10);
    assert_eq!(target_depth(&o, 8), 10);
    o.encoder.codec = VideoCodec::H264;
    o.depth = None;
    assert_eq!(target_depth(&o, 10), 8);
}

#[test]
fn a_pictures_depth_follows_its_bytes() {
    let nv12 = vec![0u8; 6 * 4 * 3 / 2];
    let p010 = vec![0u8; 6 * 4 * 3];
    let frame = |data: &[u8]| {
        depth_of(&pieria_gpu::decode::Frame {
            size: [6, 4],
            data,
            order: 0,
            tag: None,
        })
    };
    assert_eq!(frame(&nv12), 8);
    assert_eq!(frame(&p010), 10);
}

#[test]
fn the_containers_colour_follows_the_processing() {
    let pq = pieria_probe::Colour {
        primaries: 9,
        transfer: 16,
        matrix: 9,
        full_range: Some(false),
    };
    let mut wanted = crate::gpu_decode::process::Wanted::default();
    assert_eq!(colour(Some(&pq), &wanted), Some(([9, 16, 9], false)));
    wanted.tonemap = Some(203);
    assert_eq!(colour(Some(&pq), &wanted), Some(([1, 1, 1], false)));
    assert_eq!(colour(None, &wanted), Some(([1, 1, 1], false)));
    wanted.tonemap = None;
    wanted.matrix = Some(pieria_gpu::picture::Matrix::Bt709);
    assert_eq!(colour(Some(&pq), &wanted), Some(([9, 16, 1], false)));
    let unsaid = pieria_probe::Colour {
        primaries: 2,
        transfer: 2,
        matrix: 2,
        full_range: None,
    };
    assert_eq!(
        colour(
            Some(&unsaid),
            &crate::gpu_decode::process::Wanted::default()
        ),
        None
    );
}
