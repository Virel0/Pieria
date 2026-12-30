//! VP8 decoded on the processor for `transcode`.

use super::*;
use crate::gpu_decode::container::tests::crcs;

fn files() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files")
}

#[test]
fn decodes_vp8_as_libvpx_does_at_the_files_times() {
    for (name, pictures) in [("vp8-vorbis-96x64", 40), ("vp8-alpha-96x64", 6)] {
        let path = files().join(format!("{name}.webm"));
        let (got, told, ended) = decoded_on_the_processor(&path);
        assert_eq!(ended, Ok(pictures), "{name}");
        let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        assert_eq!(frames, crcs(&path.with_extension("crc")), "{name}");
        // Frames never shown take no time.
        let want: Vec<i64> = (0..pictures as i64).map(|n| n * 40_000_000).collect();
        assert_eq!(times, want, "{name}");
        assert_eq!((told[0].api, told[0].name.as_str()), ("cpu", "processor"));
    }
}

#[test]
fn a_later_run_starts_at_a_keyframe() {
    let path = files().join("vp8-vorbis-96x64.webm");
    let (full, ..) = decoded_on_the_processor(&path);
    // ffprobe: pictures 0, 11 and 20 are key frames.
    for (n, key) in [(0, 0), (10, 0), (11, 11), (19, 11), (20, 20), (39, 20)] {
        let (later, _, ended) = decoded_from(&path, Some(full[n].0));
        assert!(ended.is_ok(), "from picture {n}: {ended:?}");
        assert_eq!(later, full[key..], "from picture {n}");
    }
}

#[test]
fn the_pictures_shape_comes_from_the_stream() {
    let seen = std::cell::RefCell::new(Vec::new());
    let note = |s: Option<shapes::Shape>| seen.borrow_mut().push(s);
    let path = files().join("vp8-vorbis-96x64.webm");
    let (.., ended) = decoded_seeing(&path, None, Some(&note));
    assert_eq!(ended, Ok(40));
    assert_eq!(seen.into_inner(), vec![Some(([96, 64], [1, 1])); 40]);
}

#[test]
fn pictures_are_scaled_on_the_processor() {
    let dir = std::env::temp_dir().join(format!("pieria-vp8-scaled-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let extra = "--video 0 --starts 0 --codec h264 --qp 20 --encoder cpu --api cpu --height 32";
    let args: Vec<OsString> = [
        files().join("vp8-vorbis-96x64.webm").into(),
        dir.clone().into(),
    ]
    .into_iter()
    .chain(extra.split(' ').map(OsString::from))
    .collect();
    let done = transcode(&options::options(&args).unwrap()).unwrap();
    assert_eq!((done.width, done.height, done.pictures), (48, 32, 40));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn no_gpu_interface_takes_vp8() {
    let dir = std::env::temp_dir().join(format!("pieria-vp8-refused-{}", std::process::id()));
    for api in ["vulkan", "vaapi", "nvdec"] {
        let extra = format!("--video 0 --starts 0 --codec h264 --encoder vaapi --api {api}");
        let args: Vec<OsString> = [
            files().join("vp8-vorbis-96x64.webm").into(),
            dir.clone().into(),
        ]
        .into_iter()
        .chain(extra.split(' ').map(OsString::from))
        .collect();
        let refused = transcode(&options::options(&args).unwrap()).unwrap_err();
        assert_eq!(refused.code, 4, "{api}");
        assert!(refused.message.contains("VP8"), "{}", refused.message);
        assert!(!dir.exists(), "{api}");
    }
}
