use std::path::PathBuf;

use super::*;
use crate::stills::reading::tests::{as_program_stream, file};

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
        // Sheets past JPEG's 65535 pixels a side, or past the limits' bytes.
        "in out --width 8192 --height 8192 --columns 64 --rows 64",
        "in out --width 6554 --columns 10",
        "in out --width 320 --height 8192 --rows 9",
        "in out --width 6400 --height 6400",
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
fn takes_an_avi_files_keyframes_where_they_are_shown() {
    let dir = std::env::temp_dir().join(format!("pieria-trickplay-avi-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 2 --columns 4 --rows 2",
    ))
    .unwrap();
    o.dir = dir.clone();
    // ffprobe: every sixth frame of 0.2 s is a keyframe, and the last. The AVI file's chunks are packed as DivX packs them.
    for name in ["mpeg4-share-96x64.mkv", "mpeg4-share-96x64.avi"] {
        o.input = file(name);
        let index = make(&o).unwrap();
        assert_eq!(index.times, [0.0, 2.4, 4.8, 7.2, 9.6, 11.8], "{name}");
        assert_eq!((index.sheets, index.decoder), (1, "cpu"), "{name}");
        // Frame n's top 7n mod 100 percent is black, and the rest white.
        let sheet = std::fs::read(dir.join("0.jpg")).unwrap();
        let back = pieria_jpeg::check::decode(&sheet).unwrap();
        for (n, frame) in [0, 12, 24, 36, 48, 59].into_iter().enumerate() {
            let column = n % 4 * 48 + 24;
            let black = (0..32)
                .filter(|y| back.planes[0][(n / 4 * 32 + y) * 192 + column] < 128)
                .count();
            let want = 7 * frame % 100 * 32 / 100;
            assert!(black.abs_diff(want) <= 1, "{name}: {n}: {black} rows");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn takes_an_asf_files_keyframes_where_they_are_shown() {
    let dir = std::env::temp_dir().join(format!("pieria-trickplay-asf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 2 --columns 4 --rows 2 --api cpu",
    ))
    .unwrap();
    o.dir = dir.clone();
    // ffprobe, its decoder showing every frame: these keyframes are 2 s apart or more, and the
    // last is the file's last frame.
    let mpeg4 = [0.2, 2.6, 5.0, 7.4, 9.8, 12.0];
    let mpeg2 = [0.0, 2.0, 4.4, 6.8, 9.2, 11.6];
    let h264 = [0.4, 2.8, 5.0, 7.0, 9.0, 11.4];
    for (name, times) in [("mpeg4", mpeg4), ("mpeg2", mpeg2), ("h264", h264)] {
        let sheet = |extension: &str| {
            o.input = file(&format!("{name}-share-96x64.{extension}"));
            let index = make(&o).unwrap();
            (index.times, std::fs::read(dir.join("0.jpg")).unwrap())
        };
        let mut sheet = sheet;
        let (got, asf) = sheet("wmv");
        assert_eq!(got, times, "{name}");
        let (_, mkv) = sheet("mkv");
        // MPEG-2's first keyframe is shown when it's decoded and the next one a frame late, so
        // others are taken.
        assert_eq!(asf == mkv, name != "mpeg2", "{name}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn takes_vp8s_keyframes() {
    let dir = std::env::temp_dir().join(format!("pieria-trickplay-vp8-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 2 --columns 4 --rows 2",
    ))
    .unwrap();
    o.input = file("vp8-share-96x64.webm");
    o.dir = dir.clone();
    let index = make(&o).unwrap();
    assert_eq!(index.times, ffmpeg_times("vp8-share-96x64.webm"));
    assert_eq!((index.sheets, index.decoder), (1, "cpu"));
    // Frame n's top 7n mod 100 percent is black, and the rest white; a key frame is every fifth,
    // and every other one is taken.
    let sheet = std::fs::read(dir.join("0.jpg")).unwrap();
    let back = pieria_jpeg::check::decode(&sheet).unwrap();
    for n in 0..6 {
        let column = n % 4 * 48 + 24;
        let black = (0..32)
            .filter(|y| back.planes[0][(n / 4 * 32 + y) * 192 + column] < 128)
            .count();
        let want = 7 * (10 * n) % 100 * 32 / 100;
        assert!(black.abs_diff(want) <= 1, "{n}: {black} rows");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn makes_a_program_streams_previews_as_the_transport_streams() {
    let name = "mpeg2-keys-96x64.ts";
    let path = as_program_stream(name, "trickplay");
    let sheets = |input: OsString, own: &str| {
        let dir = std::env::temp_dir().join(format!("pieria-{own}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut o = options(&args("x x --width 48 --height 32 --interval 2")).unwrap();
        (o.input, o.dir) = (input, dir.clone());
        let index = make(&o).unwrap();
        let jpeg = std::fs::read(dir.join("0.jpg")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        (index.times, jpeg)
    };
    let got = sheets(path.clone().into_os_string(), "trickplay-ps");
    std::fs::remove_file(&path).unwrap();
    assert!(!got.0.is_empty());
    assert!(got == sheets(file(name), "trickplay-ts"));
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

#[test]
fn refuses_a_sheet_too_large_before_decoding_anything() {
    // 96x64 video at 8192 wide makes pictures 5462 high: three rows take 201 MB.
    let dir = std::env::temp_dir().join(format!("pieria-trickplay-large-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = options(&args("x x --width 8192 --columns 1 --rows 3")).unwrap();
    o.input = file("mpeg2-keys-96x64.ts");
    o.dir = dir.clone();
    let started = std::time::Instant::now();
    let refused = make(&o).map(|_| ()).map_err(|f| (f.code, f.message));
    let written = std::fs::read_dir(&dir).unwrap().count();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(refused, Err((2, "sheets of more than 128 MiB".to_owned())));
    assert_eq!(written, 0);
    assert!(started.elapsed().as_secs() < 5);
    assert!(options(&args("x x --width 640 --height 360")).is_some());
    // Portrait 4K at Melete's widest previews: 10 by 10 pictures of 640x1138, 109 MB.
    assert!(options(&args("x x --width 640 --height 1138")).is_some());
    assert_eq!(picture_height(640, (2160, 3840)), 1138);
}

#[test]
fn fails_where_no_keyframe_decodes() {
    let dir = std::env::temp_dir().join(format!("pieria-trickplay-none-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = options(&args("x x --width 48")).unwrap();
    o.input = file("mpeg2-no-keys-96x64.ts");
    o.dir = dir.clone();
    let made = make(&o).map(|_| ()).map_err(|f| f.code);
    let written = std::fs::read_dir(&dir).unwrap().count();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!((made, written), (Err(5), 0));
}

#[test]
fn takes_nothing_an_edit_list_leaves_out() {
    let s = 1_000_000_000;
    assert!(!takes(-s, None, 3 * s));
    assert!(takes(0, None, 3 * s));
    assert!(!takes(2 * s, Some(0), 3 * s));
    assert!(takes(3 * s, Some(0), 3 * s));
    // Without a GPU (CI) the cut's H.264 stops with status 4; with one, the pictures are those
    // ffmpeg takes: none of the keyframe at -1.5 s, then 0.5 s and 4.5 s.
    let dir = std::env::temp_dir().join(format!("pieria-trickplay-cut-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 3 --columns 4 --rows 2",
    ))
    .unwrap();
    o.input = file("h264-cut-96x64.mp4");
    o.dir = dir.clone();
    let made = make(&o);
    std::fs::remove_dir_all(&dir).unwrap();
    match made {
        Ok(index) => assert_eq!(index.times, ffmpeg_times("h264-cut-96x64.mp4")),
        Err(f) => assert_eq!(f.code, 4),
    }
}

/// The JPEG sheets of one 48x32 preview each that `pictures`, 176x144 frames as a decoder hands
/// them on, make.
fn sheets_of(pictures: &[&[u8]]) -> Vec<Vec<u8>> {
    use crate::stills::picture::View;
    use crate::stills::scale::{Range, resize};
    let mut sheets = Vec::new();
    for (n, data) in pictures.iter().enumerate() {
        let frame = pieria_gpu::decode::Frame {
            size: [176, 144],
            data,
            order: 0,
            tag: None,
        };
        let p = View::Gpu(&frame).planes();
        let sheet = Sheet {
            luma: resize(&p.luma, p.size, (48, 32), Range::LumaToFull),
            cb: resize(&p.cb, p.chroma_size, (24, 16), Range::ChromaToFull),
            cr: resize(&p.cr, p.chroma_size, (24, 16), Range::ChromaToFull),
            held: 1,
        };
        let dir = own_folder("own");
        write_sheet(&dir, n, &sheet, (48, 32), &Limits::default()).unwrap();
        sheets.push(std::fs::read(dir.join(format!("{n}.jpg"))).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }
    sheets
}

/// A new folder for one test's sheets.
fn own_folder(name: &str) -> PathBuf {
    static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = format!("pieria-trickplay-{}-{n}-{name}", std::process::id());
    let dir = std::env::temp_dir().join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// What `trickplay --api cpu` makes of the CLI's test file `name`, a preview a sheet: the times,
/// the decoder and the sheets.
fn made_on_the_processor(name: &str) -> (Vec<f64>, &'static str, Vec<Vec<u8>>) {
    let dir = own_folder(name);
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 0.25 --columns 1 --rows 1 --api cpu --threads 2",
    ))
    .unwrap();
    o.input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name)
        .into_os_string();
    o.dir = dir.clone();
    let index = make(&o).unwrap();
    let sheets = (0..index.sheets)
        .map(|n| std::fs::read(dir.join(format!("{n}.jpg"))).unwrap())
        .collect();
    std::fs::remove_dir_all(&dir).unwrap();
    (index.times, index.decoder, sheets)
}

#[test]
fn makes_from_h264_on_the_processor_the_sheets_its_own_pictures_make() {
    // An IDR picture every 12 frames at 24 fps: frames 0 and 12, at 0 and 0.5 s, each alone on
    // a sheet, as the processor's decoder puts them out when given the stream alone.
    let files = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let data = std::fs::read(files.join("h264-pyramid-176x144.h264")).unwrap();
    let mut d = pieria_h264::Decoder::new(&Limits::default());
    let mut own = Vec::new();
    let mut sink = |f: &pieria_h264::Frame<'_>| {
        own.push(f.data.to_vec());
        Ok(())
    };
    for nal in pieria_headers::nal::annex_b(&data) {
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    let want = sheets_of(&[&own[0], &own[12]]);
    for name in ["h264-pyramid-176x144.mkv", "h264-pyramid-176x144.mp4"] {
        let (times, decoder, sheets) = made_on_the_processor(name);
        assert_eq!((times, decoder), (vec![0.0, 0.5], "cpu"), "{name}");
        assert!(sheets == want, "{name}");
    }
}

#[test]
fn makes_from_h265_on_the_processor_the_sheets_its_own_pictures_make() {
    // A CRA picture every 8 frames at 24 fps, at 8 bits and at 10: each decoded alone, without
    // its leading pictures, as the processor's decoder puts it out when given the whole stream.
    let files = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    for (name, keys) in [
        ("hevc-open-gop-176x144", &[0, 8, 16][..]),
        ("hevc-main10-176x144", &[0, 8][..]),
    ] {
        let data = std::fs::read(files.join(format!("{name}.h265"))).unwrap();
        let mut d = pieria_hevc::Decoder::new(&Limits::default());
        let mut own = Vec::new();
        let mut sink = |f: &pieria_hevc::Frame<'_>| {
            own.push(f.data.to_vec());
            Ok(())
        };
        for nal in pieria_headers::nal::annex_b(&data) {
            d.push(nal, &mut sink).unwrap();
        }
        d.finish(&mut sink).unwrap();
        let pictures: Vec<&[u8]> = keys.iter().map(|&k| own[k].as_slice()).collect();
        let want = sheets_of(&pictures);
        for kind in ["mkv", "mp4"] {
            let (times, decoder, sheets) = made_on_the_processor(&format!("{name}.{kind}"));
            assert_eq!((times.len(), decoder), (keys.len(), "cpu"), "{name}.{kind}");
            for (t, &k) in times.iter().zip(keys) {
                // Matroska's times are rounded to the millisecond.
                assert!((t - k as f64 / 24.0).abs() < 1e-3, "{name}.{kind}: {t}");
            }
            assert!(sheets == want, "{name}.{kind}");
        }
    }
}

#[test]
fn makes_from_av1_on_the_processor_the_sheets_its_own_pictures_make() {
    // A key frame every 8 frames at 24 fps, at 10 bits, its film grain left out as on a GPU: each
    // decoded alone, as the processor's decoder puts it out when given the whole stream.
    let files = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let data = std::fs::read(files.join("av1-grain10-176x144.obu")).unwrap();
    let limits = Limits::default();
    let mut d = pieria_av1dec::Decoder::new(&limits);
    d.set_film_grain(false);
    let mut own = Vec::new();
    let mut sink = |f: &pieria_av1dec::Frame<'_>| {
        own.push(f.data.to_vec());
        Ok(())
    };
    for unit in pieria_headers::av1::temporal_units(&data, &limits).unwrap() {
        d.push(unit, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    let want = sheets_of(&[&own[0], &own[8]]);
    for name in ["av1-grain10-176x144.webm", "av1-grain10-176x144.mp4"] {
        let (times, decoder, sheets) = made_on_the_processor(name);
        assert_eq!((times.len(), decoder), (2, "cpu"), "{name}");
        // Matroska's times are rounded to the millisecond.
        assert!(times[0] == 0.0 && (times[1] - 1.0 / 3.0).abs() < 1e-3);
        assert!(sheets == want, "{name}");
    }
}

#[test]
fn takes_the_keyframes_ffmpeg_takes_from_av1_on_the_processor() {
    // ffmpeg's times for the cut file: none of the key frame the edit list leaves out.
    let dir = own_folder("cut-av1");
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 3 --columns 4 --rows 2 --api cpu",
    ))
    .unwrap();
    o.input = file("av1-cut-96x64.mp4");
    o.dir = dir.clone();
    let made = make(&o).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(made.times, ffmpeg_times("av1-cut-96x64.mp4"));
    assert_eq!(made.decoder, "cpu");
}

#[test]
fn keeps_the_sheets_written_when_a_refused_av1_frame_stops_the_processor_part_way() {
    use crate::testing::av1::refused_part_way_matroska;
    use crate::testing::saved;
    // Two key frames, the second of the High profile: the first one's sheet stays.
    let mkv = saved("part-way-av1.mkv", &refused_part_way_matroska());
    let dir = own_folder("part-way-av1");
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 0.01 --columns 1 --rows 1 --api cpu",
    ))
    .unwrap();
    o.input = mkv.clone();
    o.dir = dir.clone();
    let made = make(&o).map(|_| ()).map_err(|f| (f.code, f.message));
    let written = std::fs::read_dir(&dir).unwrap().count();
    std::fs::remove_dir_all(&dir).unwrap();
    let (code, message) = made.unwrap_err();
    assert_eq!(code, 4);
    assert!(message.contains("profile other than Main"), "{message}");
    assert_eq!(written, 1);
}

#[test]
fn takes_the_keyframes_ffmpeg_takes_from_h265_on_the_processor() {
    // ffmpeg's times for the cut file: none of the CRA picture the edit list leaves out, whose
    // leading pictures no decoder shows.
    let dir = own_folder("cut-h265");
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 3 --columns 4 --rows 2 --api cpu",
    ))
    .unwrap();
    o.input = file("hevc-cut-96x64.mp4");
    o.dir = dir.clone();
    let made = make(&o).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(made.times, ffmpeg_times("hevc-cut-96x64.mp4"));
    assert_eq!(made.decoder, "cpu");
}

#[test]
fn keeps_the_sheets_written_when_a_refused_h265_picture_stops_the_processor_part_way() {
    use crate::testing::h265::refused_part_way_matroska;
    use crate::testing::saved;
    // Six keyframes, the fourth an IDR picture, which puts out the three before it, and the
    // last 4:2:2: the sheets of those put out stay.
    let mkv = saved("part-way-h265.mkv", &refused_part_way_matroska());
    let dir = own_folder("part-way-h265");
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 0.01 --columns 1 --rows 1 --api cpu",
    ))
    .unwrap();
    o.input = mkv.clone();
    o.dir = dir.clone();
    let made = make(&o).map(|_| ()).map_err(|f| (f.code, f.message));
    let written = std::fs::read_dir(&dir).unwrap().count();
    std::fs::remove_dir_all(&dir).unwrap();
    let (code, message) = made.unwrap_err();
    assert_eq!(code, 4);
    assert!(message.contains("chroma formats"), "{message}");
    assert_eq!(written, 3);
}

#[test]
fn takes_the_keyframes_ffmpeg_takes_from_h264_on_the_processor() {
    // ffmpeg's times for the cut file, which a GPU gives too: none of the keyframe the edit list
    // leaves out.
    let dir = std::env::temp_dir().join(format!("pieria-trickplay-cut-cpu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 3 --columns 4 --rows 2 --api cpu",
    ))
    .unwrap();
    o.input = file("h264-cut-96x64.mp4");
    o.dir = dir.clone();
    let made = make(&o).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(made.times, ffmpeg_times("h264-cut-96x64.mp4"));
    assert_eq!(made.decoder, "cpu");
    // VP9 is decoded there too.
    let mut o = options(&args("x x --width 48 --interval 2 --api cpu")).unwrap();
    o.input = file("vp9-share-256x144.webm");
    o.dir = own_folder("vp9-cpu");
    let made = make(&o).unwrap();
    std::fs::remove_dir_all(&o.dir).unwrap();
    let want = ffmpeg_times("vp9-share-256x144.webm");
    assert_eq!(made.times.len(), want.len());
    let near = |(got, want): (&f64, &f64)| (got - want).abs() < 1e-6;
    assert!(made.times.iter().zip(&want).all(near));
    assert_eq!(made.decoder, "cpu");
}

#[test]
fn takes_the_keyframes_ffmpeg_takes_from_ten_bit_h264_on_any_machine() {
    // High 10, which no GPU decodes: with no `--api`, on the processor whatever the machine has.
    let dir = own_folder("ten-bits");
    let line = "x x --width 48 --height 32 --interval 3 --columns 4 --rows 2";
    let mut o = options(&args(line)).unwrap();
    o.input = file("h264-share-10bit-96x64.mkv");
    o.dir = dir.clone();
    let made = make(&o);
    std::fs::remove_dir_all(&dir).unwrap();
    let made = made.unwrap();
    assert_eq!(made.times, ffmpeg_times("h264-share-10bit-96x64.mkv"));
    assert_eq!(made.decoder, "cpu");
}

#[test]
fn keeps_the_sheets_written_when_a_refused_picture_stops_the_processor_part_way() {
    use crate::testing::h264::{h264_matroska, refused_part_way};
    use crate::testing::saved;
    // Three keyframes, the third of a High 4:4:4 sequence: the first is put out when the second
    // begins and fills a sheet of one, then the third is refused. As on a GPU, the sheet written
    // stays and the status says the previews aren't whole.
    let mkv = saved(
        "part-way.mkv",
        &h264_matroska(&refused_part_way(), [122, 92]),
    );
    let dir =
        std::env::temp_dir().join(format!("pieria-trickplay-part-way-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = options(&args(
        "x x --width 48 --height 32 --interval 0.01 --columns 1 --rows 1 --api cpu",
    ))
    .unwrap();
    o.input = mkv.clone();
    o.dir = dir.clone();
    let made = make(&o).map(|_| ()).map_err(|f| (f.code, f.message));
    let written: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    std::fs::remove_dir_all(&dir).unwrap();
    let (code, message) = made.unwrap_err();
    assert_eq!(code, 4);
    assert!(message.contains("High 4:4:4"), "{message}");
    assert_eq!(written, ["0.jpg"]);
}

#[test]
#[ignore = "needs a GPU whose Vulkan driver decodes VP9"]
fn takes_the_vp9_keyframes_ffmpeg_takes_on_the_gpu() {
    let name = "vp9-share-256x144.webm";
    let dir = std::env::temp_dir().join(format!("pieria-trickplay-vp9-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut o = options(&args(
        "x x --width 48 --interval 2 --columns 4 --rows 2 --api vulkan",
    ))
    .unwrap();
    o.input = file(name);
    o.dir = dir.clone();
    let index = make(&o).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let want = ffmpeg_times(name);
    assert_eq!(index.times.len(), want.len());
    for (got, want) in index.times.iter().zip(&want) {
        assert!((got - want).abs() < 1e-6, "{got} against {want}");
    }
    assert_eq!(index.decoder, "vulkan");
}

#[test]
fn takes_the_vp9_keyframes_ffmpeg_takes_on_the_processor_where_no_gpu_decodes_it() {
    use crate::gpu_decode::vp9_choice;
    if vp9_choice::here(&Limits::default()).is_some() {
        return;
    }
    let name = "vp9-share-256x144.webm";
    let dir = own_folder("vp9");
    let mut sheets = Vec::new();
    for threads in ["", "--threads 1", "--threads 3"] {
        let line = format!("x x --width 48 --interval 2 --columns 4 --rows 2 {threads}");
        let mut o = options(&args(&line)).unwrap();
        o.input = file(name);
        o.dir = dir.clone();
        let index = make(&o).unwrap();
        let want = ffmpeg_times(name);
        assert_eq!(index.times.len(), want.len());
        for (got, want) in index.times.iter().zip(&want) {
            assert!((got - want).abs() < 1e-6, "{got} against {want}");
        }
        assert_eq!(index.decoder, "cpu");
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort();
        let files: Vec<Vec<u8>> = paths.iter().map(|p| std::fs::read(p).unwrap()).collect();
        assert!(!files.is_empty());
        sheets.push(files);
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(sheets.windows(2).all(|w| w[0] == w[1]));
}

#[test]
fn makes_previews_of_the_picture_shown_upright() {
    let dir = own_folder("turned");
    let mut o = options(&args(
        "x x --width 64 --interval 5 --columns 1 --rows 1 --api cpu",
    ))
    .unwrap();
    (o.input, o.dir) = (file("h264-share-turned-96x64.mkv"), dir.clone());
    let index = make(&o).unwrap();
    // 96 by 64 coded, so 64 by 96 as it's shown.
    assert_eq!((index.width, index.height), (64, 96));
    // The first keyframe from 5 s on, of 5 frames a second.
    assert_eq!(index.times[1], 5.4);
    let sheet = std::fs::read(dir.join("1.jpg")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    // Frame 27's top 89 percent is black, and the rest white: its left once turned counterclockwise.
    let back = pieria_jpeg::check::decode(&sheet).unwrap();
    assert_eq!((back.width, back.height), (64, 96));
    for row in back.planes[0].chunks(64) {
        let black = row.iter().take_while(|&&luma| luma < 128).count();
        assert!(black.abs_diff(64 * 89 / 100) <= 1, "{black}");
        assert!(row[black..].iter().all(|&luma| luma >= 128));
    }
}
