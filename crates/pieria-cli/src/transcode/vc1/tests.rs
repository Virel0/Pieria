use super::*;

const ADVANCED: Option<u32> = Some(3);

#[test]
fn auto_takes_the_advanced_profile_through_nvdec_where_it_is() {
    assert_eq!(auto(None, ADVANCED, &|| true).ok(), Some(Api::Nvdec));
}

#[test]
fn auto_takes_the_processor_for_the_other_profiles_where_nvdec_is() {
    // Simple, Main, and a stream whose profile the probe couldn't tell.
    for profile in [Some(0), Some(1), None] {
        let api = auto(None, profile, &|| true).ok();
        assert_eq!(api, Some(Api::Cpu), "{profile:?}");
    }
}

#[test]
fn auto_takes_the_processor_without_nvdec_or_with_a_device_named() {
    let never = || -> bool { panic!("not to be asked") };
    for profile in [ADVANCED, Some(1)] {
        assert_eq!(auto(None, profile, &|| false).ok(), Some(Api::Cpu));
        // `--device` numbers Vulkan's devices under `auto`: NVDEC isn't even asked for.
        assert_eq!(auto(Some(0), profile, &never).ok(), Some(Api::Cpu));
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
    // NVDEC where NVIDIA's libraries load, else the processor: Vulkan Video, which the other
    // codecs' processing goes to, has no VC-1.
    let expected = if pieria_nvenc::nvdec::present() {
        Api::Nvdec
    } else {
        Api::Cpu
    };
    assert_eq!(api, expected);
    // With the processor, the encoder is settled before decoding starts.
    assert_eq!(settled.is_some(), api == Api::Cpu);
    // The other codecs' processing still goes to Vulkan Video.
    let (api, _) =
        setup::decoding(&o, &processing, (Codec::H265, details), (8, [25, 1], 152)).unwrap();
    assert_eq!(api, Api::Vulkan);
}

mod stream;
mod timestamps;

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
    // Its frames hold no picture that reads, so they say nothing of the timestamps.
    assert_eq!(delayed(&input, &limits).ok(), Some(None));
}

#[test]
fn an_asf_files_frames_come_with_the_times_they_are_shown_at() {
    let path = crate::testing::crates().join("pieria-asf/tests/files/vc1-advanced.wmv");
    let limits = pieria_core::Limits::default();
    let source = crate::open(&path.into_os_string()).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let asf = pieria_asf::read(&source, &limits).unwrap();
    let input = crate::transcode::video::Input {
        source: &source,
        file: &pieria_remux::File::Asf(&asf),
        stream: &report.streams[0],
        codec: pieria_gpu::decode::Codec::Vc1,
        tracks: pieria_remux::Tracks {
            video: report.streams[0].id,
            audio: None,
            reorder_frames: 0,
            frame_rate: (25, 1),
            audio_samples: None,
        },
        start: None,
    };
    assert_eq!(delayed(&input, &limits).ok(), Some(Some(false)));
}
