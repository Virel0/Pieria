//! `transcode`'s decoding of AV1 on the processor.

use super::*;
use crate::gpu_decode::container::tests::crcs;
use crate::testing::av1::refused_part_way_matroska;
use crate::testing::saved;

#[test]
fn decodes_av1_on_the_processor_as_ffmpeg_does_at_the_files_times() {
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let access = "../../../pieria-gpu/tests/files/av1-access-256x144.crc";
    for (name, crc) in [
        ("av1-access-256x144", access),
        ("av1-grain10-176x144", "av1-grain10-176x144.crc"),
    ] {
        let want = crcs(&files.join(crc));
        for kind in ["webm", "mp4"] {
            let name = format!("{name}.{kind}");
            let (got, told, ended) = decoded_on_the_processor(&files.join(&name));
            assert_eq!(ended, Ok(got.len() as u64), "{name}");
            let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
            assert_eq!(frames, want, "{name}");
            for (n, pair) in times.windows(2).enumerate() {
                // `av1-access-256x144` has 25 frames a second, the other 24.
                let rate = if name.contains("access") { 25 } else { 24 };
                let step = pair[1] - pair[0] - 1_000_000_000 / rate;
                assert!(step.abs() <= 1_000_000, "{name}: {n}: {step}");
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
fn runs_av1_with_the_encoder_settled_first_or_stops_before_decoding() {
    // Encoded where a GPU encodes, else refused with status 4 for want of one, said so, before
    // decoding starts or anything is written: at 8 bits, and at 10 kept at 10.
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for name in ["av1-access-256x144.webm", "av1-grain10-176x144.webm"] {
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
fn stops_with_status_4_after_the_frames_before_a_refused_av1_frame() {
    let mkv = saved("part-way-av1.mkv", &refused_part_way_matroska());
    let (got, _, ended) = decoded_on_the_processor(std::path::Path::new(&*mkv));
    let (code, message) = ended.unwrap_err();
    assert_eq!(code, 4);
    assert!(message.contains("profile other than Main"), "{message}");
    // The ninth frame shown is a key frame of the High profile.
    assert_eq!(got.len(), 8);
}
