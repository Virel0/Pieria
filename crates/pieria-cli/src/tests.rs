use super::*;
use pieria_core::Threads;

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn refuses_arguments_it_doesnt_know() {
    for list in [
        &[][..],
        &["probe"],
        &["probe", "a", "b"],
        &["describe", "a"],
    ] {
        assert_eq!(run(&args(list)).map_err(|f| f.code), Err(2), "{list:?}");
    }
}

#[test]
fn tells_why_it_stopped_by_its_status() {
    let code = |e| failure(e).code;
    assert_eq!(
        code(Error::Read {
            at: 0,
            kind: io::ErrorKind::PermissionDenied
        }),
        3
    );
    assert_eq!(code(Error::Unsupported { at: 0, what: "x" }), 4);
    assert_eq!(code(Error::Invalid { at: 9, what: "x" }), 5);
    assert_eq!(code(Error::Truncated { at: 9 }), 5);
}

#[test]
fn reads_remux_options_and_refuses_ones_it_cant_use() {
    let o = remux::options(&args(&[
        "in.mkv",
        "out",
        "--video",
        "0",
        "--audio",
        "1",
        "--starts",
        "0,2000000000",
        "--from",
        "1",
        "--format",
        "fmp4",
        "--offset-ms",
        "10000",
        "--dolby-vision",
    ]))
    .unwrap();
    assert_eq!(
        (o.video, o.audio, o.starts.as_slice(), o.from, o.fmp4),
        (0, Some(1), &[0, 2_000_000_000][..], 1, Some(true))
    );
    assert_eq!((o.offset_ms, o.dolby_vision), (10_000, true));
    assert!(!o.dolby_vision_81, "off unless asked");
    let both = |flag: &str| {
        let o =
            remux::options(&args(&["in", "out", "--video", "0", "--starts", "0", flag])).unwrap();
        (o.dolby_vision, o.dolby_vision_81)
    };
    assert_eq!(both("--dolby-vision-81"), (true, true));
    assert_eq!(both("--dolby-vision"), (true, false));
    for bad in [
        // No video stream, starts that don't rise, a first segment past them, an unknown
        // format, a flag without its value.
        &["in", "out", "--starts", "0"][..],
        &["in", "out", "--video", "0", "--starts", "5,5"],
        &["in", "out", "--video", "0", "--starts", "0", "--from", "1"],
        &[
            "in", "out", "--video", "0", "--starts", "0", "--format", "mkv",
        ],
        &["in", "out", "--video", "0", "--starts"],
        &["in"],
    ] {
        assert_eq!(remux::options(&args(bad)), None, "{bad:?}");
    }
}

#[test]
fn a_thread_that_fails_hands_the_job_to_another_tool() {
    assert_eq!(failure(Error::Thread).code, 4);
}

#[test]
fn reads_how_many_threads_a_remux_may_use() {
    let base = ["in", "out", "--video", "0", "--starts", "0"];
    let with = |extra: &[&str]| remux::options(&args(&[&base[..], extra].concat()));
    assert_eq!(with(&[]).unwrap().threads, Threads::default());
    assert_eq!(with(&["--threads", "1"]).unwrap().threads, Threads::ONE);
    assert_eq!(with(&["--threads", "3"]).unwrap().threads.get(), 3);
    assert_eq!(with(&["--threads", "0"]), None);
    assert_eq!(with(&["--threads", "many"]), None);
}

#[test]
fn needs_the_frames_held_back_only_to_copy_from_matroska() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-remux/tests/files/h264-bframes.mp4");
    let source = std::fs::File::open(path).unwrap();
    let mut report = pieria_probe::probe(&source, &Limits::default()).unwrap();
    if let Some(pieria_probe::Details::Video(v)) =
        report.streams.first_mut().map(|s| &mut s.details)
    {
        v.reorder_frames = None;
    }
    let o = remux::options(&args(&["in", "out", "--video", "0", "--starts", "0"])).unwrap();
    // MP4 stores decode times, so an unknown count is no obstacle there.
    let (tracks, _) = remux::choose(&report, &o, false).unwrap();
    assert_eq!(tracks.reorder_frames, 0);
    // Matroska doesn't, so the copy is handed back to ffmpeg.
    assert_eq!(
        remux::choose(&report, &o, true).err().map(|f| f.code),
        Some(4)
    );
}

#[test]
fn measures_loudness_of_files_it_decodes_and_hands_back_the_rest() {
    for bad in [
        &["loudness"][..],
        &["loudness", "a", "b", "c"],
        &["loudness", "a", "first"],
        &["loudness", "--album"],
    ] {
        assert_eq!(run(&args(bad)).map_err(|f| f.code), Err(2), "{bad:?}");
    }
    let files =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-audio/tests/files");
    // HE-AACv2 is measured; PCM in MP4's own sample entry, which Pieria doesn't read, is
    // handed back.
    let he_aac = files.join("aac-hev2.m4a").into_os_string();
    assert!(run(&[OsString::from("loudness"), he_aac]).is_ok());
    let pcm = files.join("pcm.mp4").into_os_string();
    let refused = run(&[OsString::from("loudness"), pcm]).map_err(|f| f.code);
    assert_eq!(refused, Err(4));
    let missing = files.join("missing.flac").into_os_string();
    let refused = run(&[OsString::from("loudness"), missing]).map_err(|f| f.code);
    assert_eq!(refused, Err(3));
}

#[test]
fn loudness_takes_at_most_four_free_threads_by_default() {
    assert_eq!(loudness::by_default(Threads::new(8)), Threads::new(4));
    assert_eq!(loudness::by_default(Threads::new(3)), Threads::new(3));
    assert_eq!(loudness::by_default(Threads::ONE), Threads::ONE);
}

#[test]
fn reads_how_many_threads_loudness_may_use() {
    for bad in [
        &["loudness", "--threads", "0", "a"][..],
        &["loudness", "--threads", "two", "a"],
        &["loudness", "--threads", "2"],
        &["loudness", "--threads", "2", "--album"],
    ] {
        assert_eq!(run(&args(bad)).map_err(|f| f.code), Err(2), "{bad:?}");
    }
    let files =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-audio/tests/files");
    let missing = files.join("missing.flac").into_os_string();
    let refused = run(&[
        OsString::from("loudness"),
        OsString::from("--threads"),
        OsString::from("3"),
        missing,
    ]);
    assert_eq!(refused.map_err(|f| f.code), Err(3));
}

#[test]
fn prints_loudness_with_its_units_and_nulls_for_what_silence_lacks() {
    let measured = loudness::Measured::from(&pieria_loudness::Loudness {
        integrated: Some(-20.0),
        range: Some(5.5),
        true_peak: Some(-1.0),
        sample_peak: Some(-1.5),
        samples: 48_000,
    });
    let json = serde_json::to_value(&measured).unwrap();
    assert_eq!(json["integrated_lufs"], -20.0);
    assert_eq!(json["replaygain_gain_db"], 2.0);
    assert_eq!(json["samples"], 48_000);
    let silent = loudness::Measured::from(&pieria_loudness::Loudness {
        integrated: None,
        range: None,
        true_peak: None,
        sample_peak: None,
        samples: 100,
    });
    let json = serde_json::to_value(&silent).unwrap();
    assert!(json["integrated_lufs"].is_null() && json["replaygain_peak"].is_null());
}

#[test]
fn prints_the_notices_of_the_libraries_linked_in() {
    let mut out = Vec::new();
    licences(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    for notice in [
        "\n- serde_json ",
        "\n- Rust's standard library: Copyright (c) The Rust Project Developers",
        "\n- NVIDIA's nvEncodeAPI.h: Copyright (c) 2010-2023 NVIDIA Corporation",
        "\n- libva's headers: Copyright (c) 2007-2009 Intel Corporation",
        "\n- the Khronos registry's Vulkan headers: Copyright 2015-2026 The Khronos Group Inc.",
        "\n- Monkey's Audio's decoder: Copyright 2000-2027 Matthew T. Ashland.",
        "\n- Musepack's decoder: Copyright (c) 2005-2009, The Musepack Development Team",
        "THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF",
    ] {
        assert!(text.contains(notice), "{notice}");
    }
}

#[test]
fn prints_the_built_in_fonts_notice_and_licence() {
    let mut out = Vec::new();
    licences(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("Copyright 2022 The Noto Project Authors"));
    assert!(text.contains("SIL OPEN FONT LICENSE Version 1.1"));
    assert!(text.contains("Noto Sans Regular 2.015"));
    assert!(run(&args(&["licences"])).is_ok());
}
