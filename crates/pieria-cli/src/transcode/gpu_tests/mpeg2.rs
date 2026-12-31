//! MPEG-2 decoded, scaled and encoded by one GPU: through a VA-API driver, or NVDEC and NVENC.

use super::*;

/// Where the VA-API driver that encodes decodes MPEG-2 too, it does both, and scales: every frame
/// once, at its time, and the same bytes each run.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes MPEG-2, encodes H.264 and processes video"]
fn transcodes_mpeg2_through_vaapi_alone() {
    let (list, starts) = ("0,300000000,600000000", [0, 300 * MS, 600 * MS]);
    for name in ["mpeg2-open-gop-176x144.mkv", "mpeg2-interlaced-176x144.mkv"] {
        for (extra, size) in [(&[][..], (176, 144)), (&["--height", "72"], (88, 72))] {
            let vaapi = ["--codec", "h264", "--qp", "30", "--encoder", "vaapi"];
            let args = [&vaapi[..], extra].concat();
            let segment = || {
                let (dir, summary) = run("mpeg2-va", name, list, &args);
                assert_eq!((summary.width, summary.height), size, "{name}");
                assert_eq!((summary.decode_api, summary.pictures), ("vaapi", 24));
                check_ts(&dir, name, &starts, 0, false);
                let bytes = std::fs::read(dir.join("seg1.ts")).unwrap();
                let _ = std::fs::remove_dir_all(dir);
                bytes
            };
            assert_eq!(segment(), segment(), "{name}");
            let from = [&args[..], &["--from", "1"]].concat();
            let (later, _) = run("mpeg2-va-later", name, list, &from);
            check_ts(&later, name, &starts, 1, false);
            let _ = std::fs::remove_dir_all(later);
        }
    }
}

/// Frames coded as two fields, both in one packet or each in its own, come out once each, at their
/// first field's time.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes MPEG-2 and encodes H.264"]
fn transcodes_field_pictures_through_vaapi_alone() {
    let args = ["--codec", "h264", "--qp", "30", "--encoder", "vaapi"];
    for (name, first) in [
        ("mpeg2-fields-96x64.mkv", 40),
        ("mpeg2-fields-96x64.ts", 1440),
        ("mpeg2-field-packets-96x64.ts", 1440),
        ("mpeg2-untimed-fields-96x64.ts", 1440),
    ] {
        let (dir, summary) = run("mpeg2-va-fields", name, "0", &args);
        assert_eq!((summary.decode_api, summary.pictures), ("vaapi", 10));
        let times = ts_pictures(&dir.join("seg0.ts"), false);
        let want: Vec<_> = (0..10).map(|n| (90 * (first + 40 * n), n == 0)).collect();
        assert_eq!(times, want, "{name}");
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Eight bits are widened into H.265's ten by the driver that decodes, scaled there too or not.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes MPEG-2 and H.264, encodes H.265 Main 10 and \
            processes video, and no Vulkan driver that decodes H.264"]
fn widens_eight_bits_through_vaapi_alone() {
    for name in [
        "mpeg2-open-gop-176x144.mkv",
        "mpeg2-interlaced-176x144.mkv",
        "h264-pyramid-176x144.mkv",
    ] {
        // An H.265 encoder may take nothing much smaller.
        for (extra, size) in [(&[][..], (176, 144)), (&["--height", "216"], (264, 216))] {
            let ten = ["--codec", "h265", "--qp", "30", "--depth", "10"];
            let (dir, summary) = run("va-ten", name, "0", &[&ten[..], extra].concat());
            assert_eq!((summary.width, summary.height), size, "{name}");
            assert_eq!((summary.decode_api, summary.bit_depth), ("vaapi", 10));
            assert_eq!(summary.pictures, 24, "{name}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Beside NVENC, NVDEC decodes MPEG-2 and scales it, named or not: every frame once, at its time, the
/// B-pictures before a later start left out.
#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn transcodes_mpeg2_through_nvdec_beside_nvenc() {
    let (list, starts) = ("0,300000000,600000000", [0, 300 * MS, 600 * MS]);
    for name in ["mpeg2-open-gop-176x144.mkv", "mpeg2-interlaced-176x144.mkv"] {
        for extra in [&[][..], &["--api", "nvdec"], &["--height", "136"]] {
            let nvenc = ["--codec", "h264", "--qp", "30", "--encoder", "nvenc"];
            let args = [&nvenc[..], extra].concat();
            let (dir, summary) = run("mpeg2-nv", name, list, &args);
            assert_eq!((summary.decode_api, summary.pictures), ("nvdec", 24));
            check_ts(&dir, name, &starts, 0, false);
            let _ = std::fs::remove_dir_all(dir);
            let from = [&args[..], &["--from", "1"]].concat();
            let (later, summary) = run("mpeg2-nv-later", name, list, &from);
            assert_eq!(summary.decode_api, "nvdec", "{name}");
            check_ts(&later, name, &starts, 1, false);
            let _ = std::fs::remove_dir_all(later);
        }
    }
}

/// What NVDEC isn't given under `auto`, the processor decodes for NVENC.
#[test]
#[ignore = "needs an NVIDIA GPU and driver"]
fn mpeg1_stays_on_the_processor_beside_nvenc() {
    // Its 64x48 pictures are smaller than NVENC takes.
    let args = [
        "--codec",
        "h264",
        "--qp",
        "30",
        "--encoder",
        "nvenc",
        "--height",
        "144",
    ];
    let (dir, summary) = run(
        "mpeg1-nv",
        "../../../pieria-ts/tests/files/mpeg1-video.mpg",
        "0",
        &args,
    );
    assert_eq!(summary.decode_api, "cpu");
    let _ = std::fs::remove_dir_all(dir);
}
