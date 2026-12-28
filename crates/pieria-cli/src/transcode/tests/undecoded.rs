//! Streams that no GPU here decodes though one may encode: `auto` has the processor decode them
//! (docs/decisions/transcode.md).

use super::*;
use crate::gpu_decode::process::Wanted;

/// What the probe says of the first video stream of the test file `name`.
fn probed(name: &str) -> (Codec, pieria_probe::Video) {
    let file = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let source = std::fs::File::open(file).unwrap();
    let report = pieria_probe::probe(&source, &Limits::default()).unwrap();
    let (stream, codec) = video_stream(&report, 0).unwrap();
    let Details::Video(details) = &stream.details else {
        panic!("no video")
    };
    (codec, details.clone())
}

fn options(more: &str) -> Options {
    let args = format!("in out --video 0 --starts 0 --codec h264 {more}");
    let args: Vec<OsString> = args.split_whitespace().map(OsString::from).collect();
    options::options(&args).unwrap()
}

#[test]
fn only_what_no_gpu_decodes_falls_to_the_processor() {
    let falls = |codec, device, vulkan, vaapi| {
        setup::no_gpu_decodes(codec, device, &|_| vulkan, &|_| vaapi)
    };
    for codec in [Codec::H264, Codec::H265, Codec::Av1] {
        assert!(falls(codec, None, false, false), "{codec:?}");
        assert!(!falls(codec, None, true, false), "{codec:?} on Vulkan");
        assert!(!falls(codec, Some(0), false, false), "{codec:?}, one named");
    }
    // A driver's decoder counts where Pieria has one for it.
    assert!(!falls(Codec::H264, None, false, true) && !falls(Codec::H265, None, false, true));
    assert!(falls(Codec::Av1, None, false, true));
    // Those keep the choices of their own.
    for codec in [Codec::Vc1, Codec::Vp9, Codec::Mpeg2] {
        assert!(!falls(codec, None, false, false), "{codec:?}");
    }
}

#[test]
fn pictures_go_elsewhere_to_be_processed_only_where_auto_fell_back() {
    let av1 = probed("av1-grain10-176x144.webm");
    let mpeg2 = probed("mpeg2-open-gop-176x144.mkv");
    let is = |(codec, details): &(Codec, pieria_probe::Video), flags, api| {
        setup::undecoded(&options(flags), (*codec, details), api)
    };
    assert!(is(&av1, "--api auto", Api::Cpu));
    assert!(!is(&av1, "--api auto", Api::Vulkan));
    assert!(!is(&av1, "--api cpu", Api::Cpu));
    assert!(!is(&mpeg2, "--api auto", Api::Cpu));
}

/// With an encoder named that is a GPU's, and no driver here to process pictures, the processor
/// makes those of 8 bits, but for tone mapping, and a Vulkan device or nothing the others.
#[test]
fn the_processor_processes_what_it_decodes_where_no_driver_does() {
    if !pieria_vaapi::render_nodes().is_empty() {
        return;
    }
    let (codec, details) = probed("av1-grain10-176x144.webm");
    let place = |flags: &str, wanted: &Wanted| {
        let settled = ((Api::Cpu, None), Some(10));
        setup::place(&options(flags), wanted, (codec, &details), settled)
    };
    let small = |depth| Wanted {
        scale: Some([88, 72]),
        depth: Some(depth),
        ..Wanted::default()
    };
    let auto = "--api auto --encoder vaapi";
    assert_eq!(place(auto, &small(8)), Ok(Some(cpu::Place::Here)));
    assert_ne!(place(auto, &small(10)), Ok(Some(cpu::Place::Here)));
    assert_eq!(place(auto, &Wanted::default()), Ok(None));
    let tiny = Wanted {
        scale: Some([20, 16]),
        ..small(8)
    };
    assert_eq!(place(auto, &tiny).unwrap_err().code, 4);
}
