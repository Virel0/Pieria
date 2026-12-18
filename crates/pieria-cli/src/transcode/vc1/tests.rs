use super::*;

const ADVANCED: Option<u32> = Some(3);

#[test]
fn auto_takes_the_advanced_profile_through_nvdec_where_it_is() {
    assert_eq!(auto(None, ADVANCED, &|| true).ok(), Some(Api::Nvdec));
}

#[test]
fn auto_refuses_the_other_profiles_where_nvdec_is() {
    // Simple, Main, and a stream whose profile the probe couldn't tell.
    for profile in [Some(0), Some(1), None] {
        let refused = auto(None, profile, &|| true).unwrap_err();
        assert_eq!(refused.code, 4, "{profile:?}");
        assert_eq!(refused.message, ADVANCED_ONLY);
        // The refusal starts as the one where nothing takes VC-1 does.
        assert!(
            refused
                .message
                .starts_with("VC-1 is decoded only with --api vaapi or --api nvdec")
        );
    }
}

#[test]
fn auto_stays_auto_without_nvdec_or_with_a_device_named() {
    let never = || -> bool { panic!("not to be asked") };
    for profile in [ADVANCED, Some(1)] {
        assert_eq!(auto(None, profile, &|| false).ok(), Some(Api::Auto));
        // `--device` numbers Vulkan's devices under `auto`: NVDEC isn't even asked for.
        assert_eq!(auto(Some(0), profile, &never).ok(), Some(Api::Auto));
    }
}

#[test]
fn processing_never_sends_vc1_to_vulkan_video() {
    use std::ffi::OsString;

    use pieria_core::Limits;
    use pieria_gpu::decode::Codec;
    use pieria_probe::Details;

    use crate::gpu_decode::process::Wanted;
    use crate::transcode::{options, setup};

    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-probe/tests/files/vc1-advanced.mkv");
    let source = crate::open(&path.clone().into_os_string()).unwrap();
    let report = pieria_probe::probe(&source, &Limits::default()).unwrap();
    let Details::Video(details) = &report.streams[0].details else {
        panic!("not video");
    };
    assert_eq!(details.profile, ADVANCED);
    let line = "out --video 0 --starts 0 --codec h264 --height 72";
    let args: Vec<OsString> = std::iter::once(path.into_os_string())
        .chain(line.split(' ').map(OsString::from))
        .collect();
    let o = options::options(&args).unwrap();
    let processing = Wanted {
        scale: Some([88, 72]),
        ..Wanted::default()
    };
    let (api, settled) =
        setup::decoding(&o, &processing, (Codec::Vc1, details), (8, [25, 1], 152)).unwrap();
    // NVDEC where NVIDIA's libraries load, else `auto`, which nothing takes VC-1 for: Vulkan
    // Video, which the other codecs' processing goes to, has no VC-1.
    let expected = if pieria_nvenc::nvdec::present() {
        Api::Nvdec
    } else {
        Api::Auto
    };
    assert_eq!(api, expected);
    assert!(settled.is_none());
    // The other codecs' processing still goes to Vulkan Video.
    let (api, _) =
        setup::decoding(&o, &processing, (Codec::H265, details), (8, [25, 1], 152)).unwrap();
    assert_eq!(api, Api::Vulkan);
}

#[test]
fn timestamps_that_never_go_back_with_b_pictures_are_decoding_times() {
    // Decoded I P B B P B B, stored with decoding times.
    let mut scan = Scan::default();
    for (n, b) in [false, false, true, true, false, true, true]
        .into_iter()
        .enumerate()
    {
        assert!(scan.take(n as i64 * 40, b).is_continue());
    }
    assert!(scan.delayed());
    // The same stored with presentation times: the first B picture's goes back, which ends
    // the reading.
    let mut scan = Scan::default();
    assert!(scan.take(40, false).is_continue());
    assert!(scan.take(160, false).is_continue());
    assert!(scan.take(80, true).is_break());
    assert!(!scan.delayed());
    // Without B pictures, pictures are shown as decoded whatever the timestamps are.
    let mut scan = Scan::default();
    for n in 0..5 {
        assert!(scan.take(n * 40, false).is_continue());
    }
    assert!(!scan.delayed());
    assert!(!Scan::default().delayed());
}

#[test]
fn the_reading_stops_after_its_share_of_frames() {
    let mut scan = Scan::default();
    let read = (0..1000)
        .take_while(|&n| scan.take(n, false).is_continue())
        .count();
    assert_eq!(read + 1, 120);
}

#[test]
fn a_tracks_frames_are_read_for_its_timestamps_without_a_gpu() {
    use pieria_core::Limits;
    use pieria_gpu::decode::Codec;
    use pieria_remux::{File, Tracks};

    use crate::transcode::video::Input;

    // The Advanced profile test file: I and P pictures of filler, their times in order.
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-probe/tests/files/vc1-advanced.mkv");
    let limits = Limits::default();
    let source = crate::open(&path.into_os_string()).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let stream = &report.streams[0];
    let input = Input {
        source: &source,
        file: &File::Matroska(&mkv),
        stream,
        codec: Codec::Vc1,
        tracks: Tracks {
            video: stream.id,
            audio: None,
            reorder_frames: 0,
            frame_rate: (25, 1),
            audio_samples: None,
        },
        start: None,
    };
    assert_eq!(delayed(&input, &limits).ok(), Some(false));
}
