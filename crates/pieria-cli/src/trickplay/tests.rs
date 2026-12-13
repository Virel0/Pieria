use std::path::PathBuf;

use super::*;
use crate::stills::reading::tests::file;

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

#[test]
fn reads_its_options() {
    let o = options(&args("in.mkv out --width 320")).unwrap();
    assert_eq!(
        (o.width, o.height, o.interval_ns),
        (320, None, 10_000_000_000)
    );
    assert_eq!((o.columns, o.rows, o.api), (10, 10, Api::Auto));
    let o = options(&args(
        "in out --width 48 --height 32 --interval 2.5 --columns 4 --rows 2 --stream 1 --api vaapi --threads 2",
    ))
    .unwrap();
    assert_eq!(
        (o.height, o.interval_ns, o.columns, o.rows),
        (Some(32), 2_500_000_000, 4, 2)
    );
    assert_eq!((o.stream, o.api), (Some(1), Api::Vaapi));
    for wrong in [
        "in out",
        "in --width 320",
        "in out --width 321",
        "in out --width 320 --interval 0",
        "in out --width 320 --rows",
        "in out --width 320 --colour red",
    ] {
        assert_eq!(options(&args(wrong)), None, "{wrong}");
    }
}

#[test]
fn keeps_the_videos_shape_as_melete_does() {
    assert_eq!(picture_height(320, (1920, 1080)), 180);
    assert_eq!(picture_height(320, (720, 576)), 256);
    assert_eq!(picture_height(320, (1920, 800)), 134);
    assert_eq!(picture_height(160, (1920, 804)), 68);
    assert_eq!(picture_height(160, (1916, 1076)), 90);
    assert_eq!(picture_height(320, (100, 10_000)), 1280);
}

/// The times ffmpeg's `showinfo` logged for a file, as `make.sh` kept them.
fn ffmpeg_times(name: &str) -> Vec<f64> {
    let path = PathBuf::from(file(&format!("{name}.times")));
    let text = std::fs::read_to_string(path).unwrap();
    text.lines().map(|l| l.parse().unwrap()).collect()
}

#[test]
fn takes_the_keyframes_ffmpeg_takes_and_tiles_them() {
    for name in ["mpeg2-keys-96x64.ts", "mpeg2-keys-96x64.mkv"] {
        let dir =
            std::env::temp_dir().join(format!("pieria-trickplay-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut o = options(&args(
            "x x --width 48 --height 32 --interval 2 --columns 4 --rows 2",
        ))
        .unwrap();
        o.input = file(name);
        o.dir = dir.clone();
        let index = make(&o).unwrap();
        let want = ffmpeg_times(name);
        assert_eq!(index.times.len(), want.len(), "{name}");
        for (got, want) in index.times.iter().zip(&want) {
            assert!((got - want).abs() < 1e-6, "{name}: {got} against {want}");
        }
        assert_eq!(
            (index.sheets, index.decoder),
            (want.len().div_ceil(8), "cpu")
        );
        for n in 0..index.sheets {
            let jpeg = std::fs::read(dir.join(format!("{n}.jpg"))).unwrap();
            let back = pieria_jpeg::check::decode(&jpeg).unwrap();
            assert_eq!((back.width, back.height), (192, 64));
            if n + 1 == index.sheets {
                // The tiles left over are black: the last row's right half here.
                let last = &back.planes[0][32 * 192 + 150..32 * 192 + 190];
                assert!(last.iter().all(|&y| y < 4), "{name}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn says_why_when_no_gpu_can_decode() {
    // Without a GPU (CI), H.264 stops with status 4; with one, the previews are made.
    let dir = std::env::temp_dir().join(format!("pieria-trickplay-gpu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files/h264-pyramid-176x144.mkv");
    let mut command = vec![input.into_os_string(), dir.clone().into_os_string()];
    command.extend(args("--width 32 --interval 0.25"));
    let result = run(&command);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(matches!(result.map_err(|f| f.code), Ok(()) | Err(4)));
}
