//! `pieria transcode` of VP9 on Intel's VA-API driver, which decodes, resizes and encodes it.

use super::*;
use crate::gpu_decode::nvdec::Api;
use crate::transcode::tests::decoded_through;

/// VP9 is scaled and brought to 8 bits by the driver that decodes it: every picture once, at its
/// time, close to what `pieria-scale` makes of it, and alike each run.
#[test]
#[ignore = "needs a GPU whose VA-API driver is Intel's iHD, decodes VP9, encodes H.264 and \
            processes video, and no NVIDIA one"]
fn scales_and_changes_depth_of_vp9_through_vaapi() {
    let ten = "vp9-ten-bit-256x144.webm";
    for (input, depth, height, size) in [
        ("vp9-altref-256x144.webm", 8, Some("72"), [128, 72]),
        ("vp9-altref-256x144.mp4", 8, Some("216"), [384, 216]),
        (ten, 10, Some("72"), [128, 72]),
        (ten, 10, None, [256, 144]),
    ] {
        let mut extra = vec!["--codec", "h264", "--qp", "10"];
        extra.extend(height.iter().flat_map(|h| ["--height", *h]));
        let segment = || {
            let (dir, summary) = run("va-vp9", input, "0", &extra);
            assert_eq!([summary.width, summary.height], size, "{input}");
            let apis = (summary.decode_api, summary.encode_api, summary.bit_depth);
            assert_eq!(apis, ("vaapi", "vaapi", 8), "{input}");
            check_ts(&dir, input, &[0], 0, false);
            let pictures = undecoded::decoded_h264(&dir.join("seg0.ts"));
            let _ = std::fs::remove_dir_all(dir);
            pictures
        };
        let got = segment();
        assert_eq!(got, segment(), "{input}");
        let settings = pieria_scale::Settings {
            input: [256, 144],
            output: size,
            depth,
            full_range: false,
            siting: [[0.0, 0.5]; 2],
            filter: pieria_scale::Filter::Bicubic,
            colour: pieria_scale::Colour::Keep,
        };
        let mut scaler = pieria_scale::Scaler::new(&settings, &Limits::default()).unwrap();
        let mut errors = Vec::new();
        let mut out = |f: &pieria_gpu::decode::Frame<'_>, _| {
            let mut scaled = Vec::new();
            scaler.picture(f.data, &mut scaled).unwrap();
            let pairs = got[errors.len()].iter().zip(&scaled);
            let squares = pairs.map(|(a, b)| f64::from(a.abs_diff(*b)).powi(2));
            errors.push(squares.sum::<f64>() / scaled.len() as f64);
        };
        let path = file(input);
        let from = (std::path::Path::new(&path), None);
        let (_, ended) = decoded_through(Api::Auto, from, None, &mut out);
        assert_eq!(ended, Ok(got.len() as u64), "{input}");
        // The driver scales with fewer taps: its own pictures are 34 to 38 off here for the first
        // file, and the ones before or after them would be several times that.
        assert!(errors.iter().all(|&e| e < 60.0), "{input}: {errors:?}");
    }
}
