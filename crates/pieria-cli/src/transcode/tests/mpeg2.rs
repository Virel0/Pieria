//! MPEG-2 decoded on the processor for `transcode`.

use super::*;
use crate::gpu_decode::container::tests::crcs;
use crate::gpu_decode::process::Wanted;
use crate::transcode::placement::Placement;

fn files() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

/// The options of a run of `file`'s video, given `extra`.
fn options_for(file: &str, extra: &str) -> options::Options {
    let out = std::env::temp_dir().join(format!("pieria-mpeg2-refused-{}", std::process::id()));
    let args: Vec<OsString> = [files().join(file).into(), out.into()]
        .into_iter()
        .chain("--video 0 --starts 0".split(' ').map(OsString::from))
        .chain(extra.split_whitespace().map(OsString::from))
        .collect();
    options::options(&args).unwrap()
}

#[test]
fn decodes_mpeg2_as_ffmpeg_does_at_the_files_times() {
    for (name, crc, first) in [
        ("mpeg2-open-gop-176x144.mkv", "mpeg2-open-gop-176x144", 0),
        // ffprobe: 1.441 s.
        (
            "mpeg2-open-gop-176x144.ts",
            "mpeg2-open-gop-176x144",
            1_441_000_000,
        ),
        (
            "mpeg2-interlaced-176x144.mkv",
            "mpeg2-interlaced-176x144",
            0,
        ),
    ] {
        let (got, told, ended) = decoded_on_the_processor(&files().join(name));
        assert_eq!(ended, Ok(24), "{name}");
        let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        assert_eq!(frames, crcs(&files().join(format!("{crc}.crc"))), "{name}");
        for (n, t) in (0..).zip(&times) {
            let want = first + n * 1_000_000_000 / 24;
            assert!((t - want).abs() <= 1_000_000, "{name}: {n}: {t}");
        }
        assert_eq!((told[0].api, told[0].name.as_str()), ("cpu", "processor"));
    }
}

#[test]
fn frames_coded_as_two_fields_come_once_each_at_their_times() {
    // Both fields in one packet, or each in its own, the second timed or not.
    for (name, first) in [
        ("mpeg2-fields-96x64.mkv", 40),
        ("mpeg2-fields-96x64.ts", 1440),
        ("mpeg2-field-packets-96x64.ts", 1440),
        ("mpeg2-untimed-fields-96x64.ts", 1440),
    ] {
        let (got, _, ended) = decoded_on_the_processor(&files().join(name));
        assert_eq!(ended, Ok(10), "{name}");
        let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        let want: Vec<i64> = (0..10).map(|n| (first + 40 * n) * 1_000_000).collect();
        assert_eq!(
            frames,
            crcs(&files().join("mpeg2-fields-96x64.crc")),
            "{name}"
        );
        assert_eq!(times, want, "{name}");
    }
}

#[test]
fn a_gpu_decodes_mpeg2_only_beside_a_vaapi_encoder() {
    let node = |extra: &str, settled| {
        setup::node_beside(&options_for("mpeg2-open-gop-176x144.mkv", extra), settled)
    };
    let auto = "--codec h264 --qp 30";
    assert_eq!(node(auto, Some(Placement::Vaapi(Some(1)))), Some(Some(1)));
    assert_eq!(node(auto, Some(Placement::Vaapi(None))), Some(None));
    assert_eq!(node(auto, Some(Placement::Vulkan(Some(0)))), None);
    assert_eq!(node(auto, Some(Placement::Nvenc(None))), None);
    let vaapi = "--codec h264 --qp 30 --encoder vaapi";
    assert_eq!(node(vaapi, None), Some(None));
    assert_eq!(node("--codec h264 --qp 30 --encoder nvenc", None), None);
}

#[test]
fn a_render_node_that_is_not_there_leaves_mpeg2_to_the_processor() {
    let (limits, wanted) = (Limits::default(), Wanted::default());
    assert!(!vaapi::takes_mpeg2(Some(63), [176, 144], &wanted, &limits));
}

#[test]
fn a_later_run_starts_at_a_keyframe_and_leaves_its_leading_pictures_out() {
    for name in ["mpeg2-open-gop-176x144.mkv", "mpeg2-open-gop-176x144.ts"] {
        let path = files().join(name);
        let (full, ..) = decoded_on_the_processor(&path);
        // ffprobe: pictures 0, 9, 15 and 21 are I-pictures, each group open: the two before its
        // I-picture are B-pictures stored after it.
        for (n, key) in [
            (3, 0),
            (8, 0),
            (9, 9),
            (14, 9),
            (15, 15),
            (20, 15),
            (23, 21),
        ] {
            let (later, _, ended) = decoded_from(&path, Some(full[n].0));
            assert!(ended.is_ok(), "{name}, from picture {n}: {ended:?}");
            assert_eq!(later, full[key..], "{name}, from picture {n}");
        }
    }
}

#[test]
fn other_than_420_is_refused_before_decoding() {
    let o = options_for("mpeg2-422-176x144.mkv", "--codec h264 --encoder vaapi");
    let refused = transcode(&o).unwrap_err();
    assert_eq!(refused.code, 4);
    assert!(refused.message.contains("4:2:0"), "{}", refused.message);
    assert!(!std::path::Path::new(&o.dir).exists());
    // And by the decoder itself, should a file not say.
    let (got, _, ended) = decoded_on_the_processor(&files().join("mpeg2-422-176x144.mkv"));
    let (code, message) = ended.unwrap_err();
    assert_eq!((got.len(), code), (0, 4));
    assert!(message.contains("4:2:0"), "{message}");
}

#[test]
fn no_gpu_interface_takes_mpeg2() {
    for api in ["vulkan", "vaapi", "nvdec"] {
        let extra = format!("--codec h264 --encoder vaapi --api {api}");
        let o = options_for("mpeg2-open-gop-176x144.mkv", &extra);
        let refused = transcode(&o).unwrap_err();
        assert_eq!(refused.code, 4, "{api}");
        assert!(refused.message.contains("MPEG-2"), "{}", refused.message);
        assert!(!std::path::Path::new(&o.dir).exists(), "{api}");
    }
}

#[test]
fn scaling_goes_beside_the_encoder_and_only_under_the_processor() {
    let o = options_for(
        "mpeg2-open-gop-176x144.mkv",
        "--codec h264 --encoder vulkan --device 900 --height 72",
    );
    let mut scaled = o.processing;
    scaled.scale = Some([88, 72]);
    // A GPU's own decoder processes; nothing is looked for.
    for api in [Api::Auto, Api::Vulkan, Api::Nvdec] {
        assert_eq!(processed_on(&o, &scaled, (api, None)).unwrap(), None);
    }
    // Nor for the processor's pictures as they are.
    let plain = crate::gpu_decode::process::Wanted::default();
    let cpu = (Api::Cpu, None);
    assert_eq!(processed_on(&o, &plain, cpu).unwrap(), None);
    // No machine has 901 GPUs: status 4, before anything is written.
    assert_eq!(processed_on(&o, &scaled, cpu).unwrap_err().code, 4);
    assert_eq!(transcode(&o).unwrap_err().code, 4);
    assert!(!std::path::Path::new(&o.dir).exists());
}
