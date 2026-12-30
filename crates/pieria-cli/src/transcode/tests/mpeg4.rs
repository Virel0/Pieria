//! MPEG-4 Part 2 decoded on the processor for `transcode`.

use super::*;
use crate::gpu_decode::container::tests::crcs;

fn files() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

#[test]
fn decodes_mpeg4_as_ffmpeg_does_at_the_files_times() {
    // ffprobe: where frames were dropped, no picture is shown for the time of three.
    let dropped = |n: i64| if n < 7 { n } else { n + 3 };
    for (name, crc, slot) in [
        ("mpeg4-96x64.avi", "mpeg4-96x64", None),
        ("mpeg4-96x64.mkv", "mpeg4-96x64", None),
        ("mpeg4-vfw-96x64.mkv", "mpeg4-96x64", None),
        ("mpeg4-96x64.mp4", "mpeg4-96x64", None),
        ("mpeg4-packed-96x64.avi", "mpeg4-96x64", None),
        ("mpeg4-packed-empty-96x64.avi", "mpeg4-96x64", None),
        (
            "mpeg4-dropped-96x64.avi",
            "mpeg4-dropped-96x64",
            Some(dropped),
        ),
    ] {
        let (got, told, ended) = decoded_on_the_processor(&files().join(name));
        assert_eq!(ended, Ok(24), "{name}");
        let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        assert_eq!(frames, crcs(&files().join(format!("{crc}.crc"))), "{name}");
        let slot = |n| slot.map_or(n, |s| s(n));
        let want: Vec<i64> = (0..24).map(|n| slot(n) * 40_000_000).collect();
        assert_eq!(times, want, "{name}");
        assert_eq!((told[0].api, told[0].name.as_str()), ("cpu", "processor"));
    }
}

#[test]
fn a_later_run_starts_at_a_keyframe() {
    for name in [
        "mpeg4-96x64.avi",
        "mpeg4-packed-96x64.avi",
        "mpeg4-packed-empty-96x64.avi",
        "mpeg4-96x64.mkv",
        "mpeg4-96x64.mp4",
    ] {
        let path = files().join(name);
        let (full, ..) = decoded_on_the_processor(&path);
        // ffprobe: the second I-picture is picture 12, and two B-pictures stored after it are shown
        // before it, which only the frames before it let decode.
        for (n, key) in [(0, 0), (11, 0), (12, 12), (22, 12)] {
            let (later, _, ended) = decoded_from(&path, Some(full[n].0));
            assert!(ended.is_ok(), "{name}, from picture {n}: {ended:?}");
            assert_eq!(later, full[key..], "{name}, from picture {n}");
        }
    }
}

#[test]
fn the_pixels_shape_comes_from_the_stream() {
    for (name, shape) in [
        ("mpeg4-96x64.avi", [16, 11]),
        ("mpeg4-packed-96x64.avi", [16, 11]),
        ("mpeg4-dropped-96x64.avi", [1, 1]),
    ] {
        let seen = std::cell::RefCell::new(Vec::new());
        let note = |s: Option<shapes::Shape>| seen.borrow_mut().push(s);
        let (.., ended) = decoded_seeing(&files().join(name), None, Some(&note));
        assert_eq!(ended, Ok(24), "{name}");
        assert_eq!(
            seen.into_inner(),
            vec![Some(([96, 64], shape)); 24],
            "{name}"
        );
    }
}

#[test]
fn no_gpu_interface_takes_mpeg4() {
    let dir = std::env::temp_dir().join(format!("pieria-mpeg4-refused-{}", std::process::id()));
    for api in ["vulkan", "vaapi", "nvdec"] {
        let extra = format!("--video 0 --starts 0 --codec h264 --encoder vaapi --api {api}");
        let args: Vec<OsString> = [files().join("mpeg4-96x64.avi").into(), dir.clone().into()]
            .into_iter()
            .chain(extra.split(' ').map(OsString::from))
            .collect();
        let refused = transcode(&options::options(&args).unwrap()).unwrap_err();
        assert_eq!(refused.code, 4, "{api}");
        assert!(refused.message.contains("MPEG-4"), "{}", refused.message);
        assert!(!dir.exists(), "{api}");
    }
}
