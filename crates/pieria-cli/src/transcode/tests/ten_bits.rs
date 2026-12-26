//! H.264 no GPU decodes (9 and 10 bits, and 8 in a stream that says High 10) in `transcode`.

use super::*;
use crate::gpu_decode::container::tests::crcs;
use crate::gpu_decode::process::Wanted;
use crate::testing::h264::h264_matroska;
use crate::testing::{Saved, crates, saved};
use pieria_headers::nal::annex_b;

/// `pieria-h264`'s 128 by 96 stream `name` in Matroska, its sequences saying `profile` if given.
fn matroska(name: &str, profile: Option<u8>) -> Saved {
    let data = std::fs::read(crates().join("pieria-h264/tests/files").join(name)).unwrap();
    let mut stream = Vec::new();
    for unit in annex_b(&data) {
        stream.extend([0, 0, 1]);
        let at = stream.len();
        stream.extend_from_slice(unit);
        if let Some(profile) = profile.filter(|_| unit[0] & 0x1F == 7) {
            stream[at + 1] = profile;
        }
    }
    let name = format!("{}-{profile:?}.mkv", name.replace('/', "-"));
    saved(&name, &h264_matroska(&stream, [128, 96]))
}

#[test]
fn auto_decodes_what_no_gpu_takes_on_the_processor() {
    let plain = Wanted::default();
    let to_eight = Wanted {
        depth: Some(8),
        ..plain
    };
    for (name, profile, alone) in [
        ("deep/ten-cavlc.264", None, true),
        ("deep/nine-cavlc.264", None, true),
        ("cavlc-high.h264", Some(110), true),
        ("cavlc-high.h264", None, false),
    ] {
        let path = matroska(name, profile);
        let source = std::fs::File::open(&*path).unwrap();
        let report = pieria_probe::probe(&source, &Limits::default()).unwrap();
        let (stream, codec) = video_stream(&report, 0).unwrap();
        let Details::Video(details) = &stream.details else {
            panic!("no video")
        };
        // With the encoder named, no GPU is looked for; `--device` numbers the encoder's.
        for device in ["", " --device 1"] {
            for (api, wanted) in [("auto", &to_eight), ("vulkan", &to_eight), ("auto", &plain)] {
                let args = format!(
                    "in out --video 0 --starts 0 --codec h264 --encoder vaapi --api {api}{device}"
                );
                let args: Vec<OsString> = args.split(' ').map(OsString::from).collect();
                let o = options::options(&args).unwrap();
                let shape = (8, [25, 1], 150);
                let (got, settled) = setup::decoding(&o, wanted, (codec, details), shape).unwrap();
                assert!(settled.is_none());
                if api == "auto" && alone {
                    assert_eq!(got, Api::Cpu, "{name}{device}");
                } else if api == "vulkan" {
                    assert_eq!(got, Api::Vulkan, "{name}{device}");
                } else if wanted.any() {
                    // Through Vulkan Video or VA-API, as this machine's GPU does it.
                    assert_ne!(got, Api::Cpu, "{name}{device}");
                }
            }
        }
    }
}

#[test]
fn decodes_ten_bit_h264_as_ffmpeg_does_at_the_files_times() {
    let want = crcs(&crates().join("pieria-h264/tests/files/deep/ten-cavlc.crc"));
    let mkv = matroska("deep/ten-cavlc.264", None);
    let (got, told, ended) = decoded_on_the_processor(std::path::Path::new(&*mkv));
    assert_eq!(ended, Ok(want.len() as u64));
    let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
    assert_eq!(frames, want);
    // The file times its frames 40 ms apart in decoding order, and a picture keeps its frame's.
    let mut sorted = times.clone();
    sorted.sort_unstable();
    assert_ne!(times, sorted, "B-frames come out of decoding order");
    let even: Vec<i64> = (0..8).map(|n| n * 40_000_000).collect();
    assert_eq!(sorted, even);
    assert_eq!((told[0].api, told[0].name.as_str()), ("cpu", "processor"));
}

#[test]
fn runs_ten_bit_h264_or_stops_before_decoding() {
    // Encoded where a GPU encodes H.264 and processes pictures, else refused with status 4 before
    // decoding starts or anything is written; never refused for the stream.
    for (name, codec) in [
        ("deep/ten-cavlc.264", "h264"),
        ("deep/nine-cavlc.264", "h264"),
        ("deep/ten-cavlc.264", "h265"),
    ] {
        let path = matroska(name, None);
        let folder = name.replace(['/', '.'], "-");
        let folder = format!(
            "pieria-transcode-ten-{}-{folder}-{codec}",
            std::process::id()
        );
        let out = std::env::temp_dir().join(folder);
        let _ = std::fs::remove_dir_all(&out);
        let mut args: Vec<OsString> = vec![path.to_os_string(), out.clone().into()];
        // Larger than the streams, as an H.265 encoder may take no picture of 128x96.
        let line = format!("--video 0 --starts 0 --codec {codec} --qp 30 --height 192");
        args.extend(line.split(' ').map(OsString::from));
        match transcode(&options::options(&args).unwrap()) {
            Ok(s) => {
                let depth = if codec == "h264" { 8 } else { 10 };
                assert_eq!((s.decode_api, s.bit_depth), ("cpu", depth), "{name}");
            }
            Err(f) => {
                assert_eq!(f.code, 4, "{name}: {}", f.message);
                assert!(!f.message.contains("profile"), "{name}: {}", f.message);
                assert!(!out.exists(), "written before refusing");
            }
        }
        let _ = std::fs::remove_dir_all(&out);
    }
}
