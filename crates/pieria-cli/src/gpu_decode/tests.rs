use std::io::Cursor;
use std::path::PathBuf;

use pieria_headers::nal::annex_b;

use super::*;

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

#[test]
fn reads_every_option() {
    let o = options(&args("in.h264 -o out.yuv --device 1")).unwrap();
    assert_eq!(
        (o.input.to_str(), o.output.to_str(), o.device),
        (Some("in.h264"), Some("out.yuv"), Some(1))
    );
    let o = options(&args("in.h264 -o out.yuv")).unwrap();
    assert_eq!((o.device, o.api), (None, Api::Auto));
    for (name, api) in [
        ("auto", Api::Auto),
        ("vulkan", Api::Vulkan),
        ("vaapi", Api::Vaapi),
        ("nvdec", Api::Nvdec),
    ] {
        let o = options(&args(&format!("in.ivf -o out.yuv --api {name}"))).unwrap();
        assert_eq!(o.api, api);
    }
}

#[test]
fn only_nvdec_named_goes_through_nvdec_first() {
    assert_eq!(nvdec::chosen(Api::Nvdec, Codec::Av1).ok(), Some(true));
    for api in [Api::Auto, Api::Vulkan, Api::Vaapi] {
        assert_eq!(nvdec::chosen(api, Codec::Av1).ok(), Some(false));
    }
    for codec in [Codec::H264, Codec::H265] {
        assert_eq!(nvdec::chosen(Api::Auto, codec).ok(), Some(false));
        assert_eq!(nvdec::chosen(Api::Nvdec, codec).ok(), Some(true));
    }
    assert!(nvdec::chosen(Api::Nvdec, Codec::Mpeg2).is_err());
    assert_eq!(nvdec::chosen(Api::Nvdec, Codec::Vc1).ok(), Some(true));
    assert_eq!(nvdec::chosen(Api::Auto, Codec::Vc1).ok(), Some(false));
}

#[test]
fn refuses_what_it_does_not_understand() {
    for bad in [
        "in.h264",
        "in.h264 out.yuv",
        "in.h264 -o",
        "in.h264 -o out.yuv --device",
        "in.h264 -o out.yuv --device one",
        "in.h264 -o out.yuv --format y4m",
        "in.h264 -o out.yuv --api cuda",
    ] {
        assert_eq!(options(&args(bad)), None, "{bad}");
    }
}

/// Every unit of `data`, read a few bytes at a time.
fn units(data: &[u8], limits: &Limits) -> io::Result<Vec<Vec<u8>>> {
    /// A reader that gives at most three bytes a call, to split start codes across reads.
    struct Trickle<'a>(&'a [u8]);
    impl Read for Trickle<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = out.len().min(self.0.len()).min(3);
            out[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }
    let mut reader = Units::new(Trickle(data), limits);
    let mut all = Vec::new();
    while let Some(unit) = reader.next_unit()? {
        all.push(unit);
    }
    assert_eq!(reader.bytes, data.len() as u64);
    Ok(all)
}

#[test]
fn splits_a_stream_as_the_headers_crate_does() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/h264/pyramid.h264");
    let data = std::fs::read(path).unwrap();
    let ours = units(&data, &Limits::default()).unwrap();
    let theirs: Vec<Vec<u8>> = annex_b(&data).into_iter().map(<[u8]>::to_vec).collect();
    assert!(theirs.len() > 18);
    assert_eq!(ours, theirs);
    // Bytes before the first start code are skipped; four-byte start codes and trailing zeros
    // are taken off.
    let odd = [
        7, 0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 0, 0, 1, 0x65, 3, 0, 0,
    ];
    let ours = units(&odd, &Limits::default()).unwrap();
    assert_eq!(ours, vec![vec![0x67, 1], vec![0x68, 2], vec![0x65, 3]]);
    assert!(
        units(&[1, 2, 3, 0, 0], &Limits::default())
            .unwrap()
            .is_empty()
    );
    let mut reader = Units::new(Cursor::new(Vec::new()), &Limits::default());
    assert_eq!(reader.next_unit().unwrap(), None);
}

#[test]
fn refuses_a_unit_past_the_limits() {
    let mut data = vec![0, 0, 1];
    data.extend(std::iter::repeat_n(5u8, 3 << 20));
    let limits = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let mut reader = Units::new(Cursor::new(data), &limits);
    let e = reader.next_unit().unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn maps_each_error_to_its_status() {
    let code = |e| failure(e).code;
    assert_eq!(code(DecodeError::Unsupported("no".to_owned())), 4);
    assert_eq!(code(DecodeError::Write(io::ErrorKind::StorageFull)), 1);
    assert_eq!(code(DecodeError::Vulkan("vkCreateDevice", -3)), 5);
    assert_eq!(code(DecodeError::Failed(-1)), 5);
    assert_eq!(code(DecodeError::Timeout), 5);
    assert_eq!(code(DecodeError::Internal("bad")), 5);
}

#[test]
fn says_why_when_no_gpu_can_decode() {
    // On a machine without Vulkan (CI) the command stops with status 4; with a GPU that decodes
    // H.264, a 10-bit 4:4:4 stream is still refused with 4.
    let dir = std::env::temp_dir().join(format!("pieria-gpu-decode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-headers/tests/files/h264/high444.h264");
    let command = vec![
        input.into_os_string(),
        OsString::from("-o"),
        dir.join("out.yuv").into_os_string(),
    ];
    let result = run(&command);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(result.map_err(|f| f.code), Err(4));
}

#[test]
fn tells_the_codec_by_name_then_by_its_first_unit() {
    let first = |path: &str| {
        let data = std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
        annex_b(&data)[0].to_vec()
    };
    let hevc = first("../pieria-headers/tests/files/hevc/open-gop.h265");
    let avc = first("../pieria-headers/tests/files/h264/pyramid.h264");
    let codec = |name: &str, unit: &[u8]| codec_of(OsStr::new(name), Some(unit));
    assert_eq!(codec("in.h265", &avc), Codec::H265);
    assert_eq!(codec("in.HEVC", &avc), Codec::H265);
    assert_eq!(codec("in.264", &hevc), Codec::H264);
    assert_eq!(codec("in.bin", &hevc), Codec::H265);
    assert_eq!(codec("in.bin", &avc), Codec::H264);
    assert_eq!(
        codec("in", &[0x46, 0x01, 0x50]),
        Codec::H265,
        "an access unit delimiter"
    );
    assert_eq!(codec("in", &[0x09, 0xF0]), Codec::H264, "H.264's delimiter");
    assert_eq!(codec_of(OsStr::new("in"), None), Codec::H264);
    let vc1 = first("../pieria-probe/tests/files/vc1-advanced.vc1");
    assert_eq!(codec("in.VC1", &avc), Codec::Vc1);
    assert_eq!(
        codec("in.bin", &vc1),
        Codec::Vc1,
        "a sequence header that reads"
    );
    assert_eq!(
        codec("in.bin", &[0x0F, 0x00]),
        Codec::H264,
        "one that doesn't"
    );
}

#[test]
fn writes_planes_after_a_yuv4mpeg2_header() {
    // A 4x2 NV12 picture: luma 0 to 7, then Cb and Cr in turn.
    let mut nv12: Vec<u8> = (0..8).collect();
    nv12.extend([100, 200, 101, 201]);
    let frame = Frame {
        size: [4, 2],
        data: &nv12,
        order: 0,
        tag: None,
    };
    let mut writer = y4m::Writer::new();
    let mut out = Vec::new();
    writer.write(&mut out, &frame).unwrap();
    writer.write(&mut out, &frame).unwrap();
    let header = b"YUV4MPEG2 W4 H2 Ip A0:0 C420mpeg2 XYSCSS=420MPEG2\n";
    let mut want = header.to_vec();
    for _ in 0..2 {
        want.extend(b"FRAME\n");
        want.extend(0..8u8);
        want.extend([100, 101, 200, 201]);
    }
    assert_eq!(out, want);
    // P010: each sample in the top ten bits; written as ten-bit values, two bytes each.
    let p010: Vec<u8> = (0..12u16)
        .flat_map(|v| ((v * 70) << 6).to_le_bytes())
        .collect();
    let frame = Frame {
        size: [4, 2],
        data: &p010,
        order: 0,
        tag: None,
    };
    let mut writer = y4m::Writer::new();
    let mut out = Vec::new();
    writer.write(&mut out, &frame).unwrap();
    let header = b"YUV4MPEG2 W4 H2 Ip A0:0 C420p10 XYSCSS=420P10\nFRAME\n";
    assert_eq!(&out[..header.len()], header);
    let samples: Vec<u16> = out[header.len()..]
        .chunks(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    assert_eq!(
        samples,
        [0, 70, 140, 210, 280, 350, 420, 490, 560, 700, 630, 770]
    );
    // A stream's pictures keep one size.
    let small = Frame {
        size: [2, 2],
        data: &p010[..12],
        order: 1,
        tag: None,
    };
    assert!(writer.write(&mut out, &small).is_err());
}

#[test]
fn writes_pictures_of_odd_sizes() {
    // A 3x3 NV12 picture, as an AV1 frame may be: luma 0 to 8, then two rows of two Cb and Cr
    // pairs, the chroma rounded up; and the same at 10 bits, two bytes a sample.
    let mut nv12: Vec<u8> = (0..9).collect();
    nv12.extend([100, 200, 101, 201, 102, 202, 103, 203]);
    let frame = Frame {
        size: [3, 3],
        data: &nv12,
        order: 0,
        tag: None,
    };
    let mut out = Vec::new();
    y4m::Writer::new().write(&mut out, &frame).unwrap();
    let mut want = b"YUV4MPEG2 W3 H3 Ip A0:0 C420mpeg2 XYSCSS=420MPEG2\nFRAME\n".to_vec();
    want.extend(0..9u8);
    want.extend([100, 101, 102, 103, 200, 201, 202, 203]);
    assert_eq!(out, want);
    let p010: Vec<u8> = nv12
        .iter()
        .flat_map(|&v| (u16::from(v) << 6).to_le_bytes())
        .collect();
    let frame = Frame {
        size: [3, 3],
        data: &p010,
        order: 0,
        tag: None,
    };
    let mut out = Vec::new();
    y4m::Writer::new().write(&mut out, &frame).unwrap();
    assert!(out.starts_with(b"YUV4MPEG2 W3 H3 Ip A0:0 C420p10"));
}

#[test]
fn reads_the_interface_asked_for() {
    let o = options(&args("in.h265 -o out.yuv --api vaapi")).unwrap();
    assert_eq!((o.api, o.device), (Api::Vaapi, None));
    let o = options(&args("in.h265 -o out.yuv --device 0 --api vulkan")).unwrap();
    assert_eq!((o.api, o.device), (Api::Vulkan, Some(0)));
    assert_eq!(options(&args("in.h265 -o out.yuv --api cuda")), None);
    assert_eq!(options(&args("in.h265 -o out.yuv --api")), None);
}

#[test]
fn maps_each_vaapi_error_to_its_status() {
    use pieria_vaapi::DecodeError as E;
    let code = |e| vaapi::failure(e).code;
    assert_eq!(code(E::NoLibrary), 4);
    assert_eq!(code(E::Unsupported("no".to_owned())), 4);
    assert_eq!(code(E::Write(io::ErrorKind::StorageFull)), 1);
    assert_eq!(code(E::Va("vaEndPicture", 0x17)), 5);
    assert_eq!(code(E::Driver("a null mapping")), 5);
}

/// `auto` sends H.264 and H.265 through VA-API only where no Vulkan device offers the codec's
/// decoding and a VA-API driver does, and only with no `--device`; AV1 never goes through it, and
/// the machine is asked only what the answer depends on.
#[test]
fn chooses_vaapi_up_front_only_where_vulkan_does_not_decode() {
    let never = |_: Codec| -> bool { panic!("asked what the choice doesn't depend on") };
    let (yes, no) = (|_: Codec| true, |_: Codec| false);
    let chosen =
        |api, codec, device, vulkan: &dyn Fn(Codec) -> bool, va: &dyn Fn(Codec) -> bool| {
            vaapi::chosen(api, codec, device, vulkan, va).map_err(|f| f.code)
        };
    for codec in [Codec::H264, Codec::H265] {
        assert_eq!(chosen(Api::Auto, codec, None, &no, &yes), Ok(true));
        assert_eq!(chosen(Api::Auto, codec, None, &yes, &never), Ok(false));
        assert_eq!(chosen(Api::Auto, codec, None, &no, &no), Ok(false));
        assert_eq!(chosen(Api::Auto, codec, Some(0), &never, &never), Ok(false));
        assert_eq!(chosen(Api::Vaapi, codec, None, &never, &never), Ok(true));
        assert_eq!(chosen(Api::Vaapi, codec, Some(1), &never, &never), Ok(true));
        for api in [Api::Vulkan, Api::Nvdec] {
            assert_eq!(chosen(api, codec, None, &never, &never), Ok(false));
        }
    }
    for api in [Api::Auto, Api::Vulkan, Api::Nvdec] {
        assert_eq!(chosen(api, Codec::Av1, None, &never, &never), Ok(false));
    }
    assert_eq!(chosen(Api::Vaapi, Codec::Av1, None, &never, &never), Err(4));
    // VC-1 goes through VA-API only when asked for.
    assert_eq!(
        chosen(Api::Vaapi, Codec::Vc1, None, &never, &never),
        Ok(true)
    );
    for api in [Api::Auto, Api::Vulkan, Api::Nvdec] {
        assert_eq!(chosen(api, Codec::Vc1, None, &never, &never), Ok(false));
    }
}

/// A change of size or bit depth alone goes to the VA-API driver that decodes, where `auto`
/// would decode through it anyway; colours, burning in and a filter by name stay the shader's.
#[test]
fn processes_through_vaapi_only_sizes_and_depths() {
    let (yes, no) = (|_: Codec| true, |_: Codec| false);
    let wanted = |flags: &str| {
        let o = options(&args(&format!("in.h264 -o out.yuv {flags}")));
        o.unwrap().wanted
    };
    let processes = |flags: &str| vaapi::processes(Codec::H264, None, &wanted(flags), &no, &yes);
    for flags in [
        "--scale 1280x720",
        "--depth 8",
        "--scale 1280x720 --depth 8",
    ] {
        assert!(processes(flags), "{flags}");
    }
    for more in ["--tonemap sdr", "--matrix bt709", "--filter bilinear"] {
        assert!(!processes(&format!("--scale 1280x720 {more}")), "{more}");
    }
    assert!(!processes("--scale 1279x720"));
    let burn = process::Wanted {
        burn: true,
        ..wanted("--scale 1280x720")
    };
    assert!(!vaapi::processes(Codec::H264, None, &burn, &no, &yes));
    let size = wanted("--scale 1280x720");
    let at = |codec, device, vulkan: &dyn Fn(Codec) -> bool, va: &dyn Fn(Codec) -> bool| {
        vaapi::processes(codec, device, &size, vulkan, va)
    };
    assert!(at(Codec::H265, None, &no, &yes));
    assert!(!at(Codec::H265, None, &yes, &yes), "Vulkan decodes it");
    assert!(!at(Codec::H265, None, &no, &no), "no driver does both");
    assert!(!at(Codec::H265, Some(0), &no, &yes));
    assert!(!at(Codec::Vc1, None, &no, &yes));
}

/// MPEG-2 goes only to a VA-API driver it was tried on: the node's that encodes, or where none is
/// named, whichever opens, so each that decodes it.
#[test]
fn takes_mpeg2_only_to_drivers_it_was_tried_on() {
    let node = |vendor: Option<&str>, profile: &str| pieria_vaapi::Device {
        node: "renderD128".to_owned(),
        pci_bus: None,
        status: pieria_vaapi::DeviceStatus::Available,
        detail: None,
        api_version: None,
        vendor: vendor.map(str::to_owned),
        profiles: vec![pieria_vaapi::Profile {
            profile: profile.to_owned(),
            entrypoints: vec!["decode".to_owned()],
            decode: Some(pieria_vaapi::Decode {
                formats: vec!["4:2:0".to_owned()],
                max_width: None,
                max_height: None,
            }),
        }],
        problems: Vec::new(),
    };
    let ihd = || {
        node(
            Some("Intel iHD driver for Intel(R) Gen Graphics"),
            "mpeg2-main",
        )
    };
    let mesa = |profile| node(Some("Mesa Gallium driver for AMD Radeon Graphics"), profile);
    let tried = vaapi::tried_on_mpeg2;
    assert!(tried(Some(0), &[ihd()]) && tried(None, &[ihd()]));
    for vendor in [Some("Intel i965 driver for Intel(R)"), None] {
        let other = [node(vendor, "mpeg2-main")];
        assert!(
            !tried(Some(0), &other) && !tried(None, &other),
            "{vendor:?}"
        );
    }
    let both = [mesa("mpeg2-main"), ihd()];
    assert!(!tried(Some(0), &both) && tried(Some(1), &both));
    assert!(!tried(None, &both), "either may open");
    assert!(tried(None, &[mesa("h264-high"), ihd()]));
    assert!(!tried(Some(2), &both));
}

/// VA-API's decoders take a change of size or depth with colours as they are, and nothing more.
#[test]
fn gives_vaapi_only_what_it_changes() {
    use pieria_gpu::picture::{Colour, Matrix, Process, Siting};
    let plain = Process {
        size: Some([1280, 720]),
        bit_depth: Some(8),
        input_siting: Siting::TopLeft,
        output_siting: Siting::TopLeft,
        input_full_range: true,
        output_full_range: true,
        ..Process::default()
    };
    let given = vaapi::process(&plain).unwrap();
    assert_eq!((given.size, given.bit_depth), (Some([1280, 720]), Some(8)));
    assert_eq!((given.chroma_location, given.full_range), (2, true));
    let recoloured = Process {
        colour: Colour::Matrix {
            from: Matrix::Bt601,
            to: Matrix::Bt709,
        },
        ..plain
    };
    assert_eq!(vaapi::process(&recoloured), None);
    let ranged = Process {
        output_full_range: false,
        ..plain
    };
    assert_eq!(vaapi::process(&ranged), None);
}

#[test]
fn reads_the_processing_options() {
    let o = options(&args(
        "in.h265 -o out.y4m --scale 1920x1080 --filter bilinear --depth 8 --tonemap sdr",
    ))
    .unwrap();
    assert_eq!(o.wanted.scale, Some([1920, 1080]));
    assert_eq!(o.wanted.depth, Some(8));
    assert_eq!(o.wanted.tonemap, Some(203));
    assert!(o.wanted.any());
    let o = options(&args("in.h264 -o out.y4m --matrix bt709 --tonemap 203")).unwrap();
    assert_eq!(o.wanted.tonemap, Some(203));
    assert!(!options(&args("in.h264 -o out.yuv")).unwrap().wanted.any());
    for bad in [
        "in.h264 -o out.yuv --scale 1920",
        "in.h264 -o out.yuv --scale 0x1080",
        "in.h264 -o out.yuv --depth 12",
        "in.h264 -o out.yuv --filter lanczos",
        "in.h264 -o out.yuv --tonemap hdr",
        "in.h264 -o out.yuv --matrix bt2020",
    ] {
        assert_eq!(options(&args(bad)), None, "{bad}");
    }
}

#[test]
fn processes_as_the_stream_says_once_its_sequence_has_come() {
    use pieria_gpu::picture::{Colour, Matrix, Siting, Transfer};
    let mut wanted = process::Wanted::default();
    assert_eq!(wanted.take("--tonemap", "sdr"), Some(true));
    let mut stream = process::Stream::default();
    assert_eq!(stream.process(&wanted).unwrap(), None, "no sequence yet");
    stream.sequence = true;
    stream.siting = 2;
    stream.colour = Some(pieria_headers::Colour {
        primaries: 9,
        transfer: 16,
        matrix: 9,
        full_range: false,
    });
    stream.light.max_cll = Some(800.0);
    let p = stream.process(&wanted).unwrap().unwrap();
    assert_eq!(p.input_siting, Siting::TopLeft);
    assert_eq!(p.output_siting, Siting::Left);
    let Colour::ToneMap {
        transfer, light, ..
    } = p.colour
    else {
        panic!("{p:?}");
    };
    assert_eq!((transfer, light.max_cll), (Transfer::Pq, Some(800.0)));
    // An SDR stream can't be tone-mapped.
    stream.colour = stream
        .colour
        .map(|c| pieria_headers::Colour { transfer: 1, ..c });
    assert_eq!(stream.process(&wanted).unwrap_err().code, 4);
    // A change of matrix from an unspecified one: BT.601 up to 576 rows.
    let mut wanted = process::Wanted::default();
    wanted.take("--matrix", "bt709");
    stream.colour = None;
    stream.height = 480;
    let p = stream.process(&wanted).unwrap().unwrap();
    assert_eq!(
        p.colour,
        Colour::Matrix {
            from: Matrix::Bt601,
            to: Matrix::Bt709
        }
    );
}

#[test]
fn reads_light_from_sei_messages() {
    let mut stream = process::Stream::default();
    // An H.265 prefix SEI unit with a content light level of 1000 and 400.
    stream.see(
        Codec::H265,
        &[0x4E, 0x01, 144, 4, 0x03, 0xE8, 0x01, 0x90, 0x80],
        &Limits::default(),
    );
    assert_eq!(stream.light.max_cll, Some(1000.0));
    assert!(!stream.sequence);
}

#[test]
fn processes_only_through_vulkan_video() {
    for api in ["vaapi", "nvdec"] {
        let a = format!("in.h265 -o out.yuv --api {api} --scale 640x360");
        assert_eq!(options(&args(&a)), None, "{a}");
    }
    let o = options(&args("in.h265 -o out.yuv --tonemap sdr")).unwrap();
    assert_eq!((o.api, first_api(&o)), (Api::Auto, Api::Vulkan));
    let o = options(&args("in.h265 -o out.yuv --api vulkan --depth 8")).unwrap();
    assert_eq!(first_api(&o), Api::Vulkan);
    let o = options(&args("in.h265 -o out.yuv")).unwrap();
    assert_eq!(first_api(&o), Api::Auto, "nothing to process");
}
