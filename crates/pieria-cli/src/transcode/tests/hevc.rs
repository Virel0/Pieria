//! `transcode`'s decoding of H.265 on the processor.

use super::*;
use crate::gpu_decode::container::tests::crcs;

#[test]
fn decodes_h265_on_the_processor_as_ffmpeg_does_at_the_files_times() {
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for name in ["hevc-open-gop-176x144", "hevc-main10-176x144"] {
        let want = crcs(&files.join(format!("{name}.crc")));
        for kind in ["mkv", "mp4"] {
            let name = format!("{name}.{kind}");
            let (got, told, ended) = decoded_on_the_processor(&files.join(&name));
            assert_eq!(ended, Ok(got.len() as u64), "{name}");
            let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
            assert_eq!(frames, want, "{name}");
            for (n, pair) in times.windows(2).enumerate() {
                let step = pair[1] - pair[0];
                assert!(
                    (step - 41_666_667).abs() <= 1_000_000,
                    "{name}: {n}: {step}"
                );
            }
            let processor = placement::DecodedOn {
                api: "cpu",
                name: "processor".to_owned(),
                index: None,
            };
            assert_eq!(told, [processor], "{name}");
        }
    }
}

#[test]
fn times_h265_pictures_by_their_own_frames_where_leading_ones_are_left_out() {
    // A file cut at a CRA picture, whose three leading pictures can't be decoded: the pictures
    // after it keep their own frames' times, a sixth of a second apart from the CRA picture's on,
    // but for one the cut left out near its end. As many come out as ffmpeg's decoder gives with
    // the edit list ignored, with the same gap.
    let cut = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/stills/hevc-cut-96x64.mp4");
    let (got, _, ended) = decoded_on_the_processor(&cut);
    assert_eq!(ended, Ok(got.len() as u64));
    for (n, (t, _)) in (0..).zip(&got) {
        let sixths = if n < 57 { n } else { n + 1 };
        let at = -1_500_000_000 + sixths * 1_000_000_000 / 6;
        assert!((t - at).abs() <= 1_000_000, "picture {n} at {t}");
    }
    assert_eq!(got.len(), 59);
}

#[test]
fn runs_with_the_encoder_settled_first_or_stops_before_decoding() {
    // Encoded where a GPU encodes, else refused with status 4 for want of one, said so, before
    // decoding starts or anything is written: at 8 bits, and at 10 kept at 10.
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for name in ["hevc-open-gop-176x144.mkv", "hevc-main10-176x144.mkv"] {
        let folder = format!("pieria-transcode-cpu-{}-{name}", std::process::id());
        let out = std::env::temp_dir().join(folder);
        let _ = std::fs::remove_dir_all(&out);
        let flags = [
            "--video", "0", "--starts", "0", "--codec", "h265", "--qp", "30", "--api", "cpu",
        ];
        let args: Vec<OsString> = [files.join(name), out.clone()]
            .into_iter()
            .map(OsString::from)
            .chain(flags.into_iter().map(OsString::from))
            .collect();
        match transcode(&options::options(&args).unwrap()) {
            Ok(summary) => assert_eq!(summary.decode_api, "cpu"),
            Err(f) => {
                let refused = (f.code, f.message.as_str());
                assert_eq!(refused, (4, placement::NO_GPU_ENCODER), "{name}");
                assert!(!out.exists(), "written before refusing");
            }
        }
        let _ = std::fs::remove_dir_all(out);
    }
}

#[test]
fn stops_with_status_4_after_the_pictures_before_a_refused_picture() {
    use crate::testing::h265::refused_part_way_matroska;
    use crate::testing::saved;
    let mkv = saved("part-way-h265.mkv", &refused_part_way_matroska());
    let (got, _, ended) = decoded_on_the_processor(std::path::Path::new(&*mkv));
    let (code, message) = ended.unwrap_err();
    assert_eq!(code, 4);
    assert!(message.contains("chroma formats"), "{message}");
    // The 41st picture decoded is refused, after an IDR picture, the 25th, put out all before
    // it.
    assert!((24..41).contains(&got.len()), "{} pictures", got.len());
}
