//! H.264 on the processor behind `gpu-decode`: when it's chosen, and every frame it writes, bit
//! for bit as `pieria-h264` decodes the stream alone and as ffmpeg's decoder does (the `.crc`
//! files the CPU decoder's and the GPU decoders' tests check against).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use pieria_headers::nal::annex_b;

use super::*;
use crate::gpu_decode::container::tests::{crc32, crcs};
use crate::gpu_decode::{Summary, decode, options};

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

#[test]
fn chooses_the_processor_where_asked_or_where_no_gpu_interface_exists() {
    let never = |_: Interface| -> bool { panic!("asked what the choice doesn't depend on") };
    let chosen = |api, codec, device, present: &dyn Fn(Interface) -> bool| {
        chosen(api, codec, device, present).map_err(|f| f.code)
    };
    // `--api cpu` takes H.264 whatever the machine has, and refuses the rest.
    assert_eq!(chosen(Api::Cpu, Codec::H264, None, &never), Ok(true));
    assert_eq!(chosen(Api::Cpu, Codec::H264, Some(1), &never), Ok(true));
    for codec in [Codec::H265, Codec::Av1] {
        assert_eq!(chosen(Api::Cpu, codec, None, &never), Err(4));
    }
    // `auto` takes H.264 only where no interface at all is found, each asked in turn.
    let asked = std::cell::RefCell::new(Vec::new());
    let none = |i| {
        asked.borrow_mut().push(i);
        false
    };
    assert_eq!(chosen(Api::Auto, Codec::H264, None, &none), Ok(true));
    let all = [
        Interface::RenderNode,
        Interface::Nvdec,
        Interface::VulkanVideo,
    ];
    assert_eq!(*asked.borrow(), all);
    for found in all {
        let only = |i| i == found;
        assert_eq!(chosen(Api::Auto, Codec::H264, None, &only), Ok(false));
    }
    // A render node, the first asked, is enough: nothing else is asked.
    let node = |i| match i {
        Interface::RenderNode => true,
        _ => panic!("asked past the first interface found"),
    };
    assert_eq!(chosen(Api::Auto, Codec::H264, None, &node), Ok(false));
    // Never with `--device`, never for another codec, never through another interface.
    assert_eq!(chosen(Api::Auto, Codec::H264, Some(0), &never), Ok(false));
    for codec in [Codec::H265, Codec::Av1] {
        assert_eq!(chosen(Api::Auto, codec, None, &never), Ok(false));
    }
    for api in [Api::Vulkan, Api::Vaapi, Api::Nvdec] {
        for codec in [Codec::H264, Codec::H265, Codec::Av1] {
            assert_eq!(chosen(api, codec, None, &never), Ok(false));
        }
    }
}

#[test]
fn reads_api_cpu_and_refuses_processing_with_it() {
    let o = options(&args("in.h264 -o out.yuv --api cpu")).unwrap();
    assert_eq!(o.api, Api::Cpu);
    assert_eq!(Api::named("cpu"), Some(Api::Cpu));
    assert_eq!(Api::named("CPU"), None);
    // Only Vulkan Video's decoders process pictures or burn subtitles in.
    for processing in [
        "--scale 64x48",
        "--depth 10",
        "--matrix bt709",
        "--tonemap sdr",
        "--subtitles in.ass",
    ] {
        let line = format!("in.h264 -o out.yuv --api cpu {processing}");
        assert_eq!(options(&args(&line)), None, "{processing}");
    }
}

/// `pieria-h264`'s own frames of the Annex B stream at `path`, on one thread: each frame's
/// bytes, as NV12.
fn own_frames(path: &Path) -> Vec<Vec<u8>> {
    let data = std::fs::read(path).unwrap();
    let mut d = pieria_h264::Decoder::new(&Limits::default());
    let mut frames = Vec::new();
    let mut sink = |f: &pieria_h264::Frame<'_>| {
        frames.push(f.data.to_vec());
        Ok(())
    };
    for nal in annex_b(&data) {
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    frames
}

/// Runs `gpu-decode IN -o OUT --api cpu` with `extra` options; gives its summary or exit
/// status, and the bytes written.
fn gpu_decode_cpu(input: &Path, extra: &str) -> (Result<Summary, u8>, Vec<u8>) {
    let name = input.file_name().unwrap().to_string_lossy();
    let out = std::env::temp_dir().join(format!("pieria-cpu-{}-{name}.yuv", std::process::id()));
    let mut command = vec![
        input.as_os_str().to_owned(),
        "-o".into(),
        out.clone().into(),
    ];
    command.extend(args(&format!("--api cpu {extra}")));
    let result = decode(&options(&command).unwrap()).map_err(|f| f.code);
    let written = std::fs::read(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    (result, written)
}

/// Each Annex B stream, the file holding it (itself, or a Matroska or MP4 copy), and the CRCs
/// ffmpeg's decoder gave its frames.
fn streams() -> Vec<(PathBuf, PathBuf, PathBuf)> {
    let own = crates().join("pieria-h264/tests/files");
    let mut names: Vec<PathBuf> = std::fs::read_dir(&own)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "h264"))
        .collect();
    names.sort();
    // The GPU decoders' own streams, checked against the same CRCs as on a GPU.
    for gpu in ["high-176x144.h264", "pyramid-176x144.h264"] {
        names.push(crates().join("pieria-gpu/tests/files").join(gpu));
    }
    let mut out: Vec<_> = names
        .into_iter()
        .map(|p| (p.clone(), p.clone(), p.with_extension("crc")))
        .collect();
    let cli = crates().join("pieria-cli/tests/files/h264-pyramid-176x144");
    for file in ["h264", "mkv", "mp4"] {
        let (stream, crc) = (cli.with_extension("h264"), cli.with_extension("crc"));
        out.push((stream, cli.with_extension(file), crc));
    }
    out
}

#[test]
fn writes_every_frame_as_the_processors_decoder_and_ffmpeg_do() {
    let streams = streams();
    assert_eq!(streams.len(), 18);
    for (stream, file, crc) in streams {
        let frames = own_frames(&stream);
        let (summary, written) = gpu_decode_cpu(&file, "");
        let summary = summary.unwrap_or_else(|code| panic!("{}: {code}", file.display()));
        assert_eq!((summary.api, summary.device.as_str()), ("cpu", "processor"));
        assert_eq!((summary.codec, summary.pixel_format), ("h264", "nv12"));
        assert_eq!(summary.frames, frames.len() as u64, "{}", file.display());
        assert!(written == frames.concat(), "{}", file.display());
        let theirs: Vec<u32> = frames.iter().map(|f| crc32(f)).collect();
        assert_eq!(theirs, crcs(&crc), "{}", file.display());
    }
}

#[test]
fn describes_the_stream_as_the_gpu_path_does() {
    let path = crates().join("pieria-h264/tests/files/crop-122x92.h264");
    let (summary, _) = gpu_decode_cpu(&path, "");
    let s = summary.unwrap();
    assert_eq!((s.width, s.height), (122, 92));
    assert_eq!((s.coded_width, s.coded_height), (128, 96));
    assert_eq!((s.output_width, s.output_height), (122, 92));
    assert_eq!((s.profile_idc, s.bit_depth), (100, 8));
    // Coded as possibly interlaced (`frame_mbs_only_flag` clear), in progressive frames.
    assert!(s.interlaced);
    assert_eq!((s.skipped_slices, s.dropped_pictures), (0, 0));
    // A stream that changes size at an IDR picture: its first picture's format.
    let path = crates().join("pieria-h264/tests/files/joined-a-b-a.h264");
    let s = gpu_decode_cpu(&path, "").0.unwrap();
    assert_eq!((s.width, s.height, s.frames), (128, 96, 18));
}

#[test]
fn writes_yuv4mpeg2_as_the_gpu_path_does() {
    // The same frames through the GPU path's writer give the same bytes.
    let path = crates().join("pieria-h264/tests/files/cavlc-main.h264");
    let mut want = Vec::new();
    let mut writer = crate::gpu_decode::y4m::Writer::new();
    for (n, data) in own_frames(&path).iter().enumerate() {
        let frame = Frame {
            size: [128, 96],
            data,
            order: n as i32,
            tag: None,
        };
        writer.write(&mut want, &frame).unwrap();
    }
    let name = std::process::id();
    let out = std::env::temp_dir().join(format!("pieria-cpu-{name}-cavlc-main.y4m"));
    let mut command = vec![path.into_os_string(), "-o".into(), out.clone().into()];
    command.extend(args("--api cpu"));
    decode(&options(&command).unwrap())
        .map_err(|f| f.code)
        .unwrap();
    let written = std::fs::read(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    assert!(written.starts_with(b"YUV4MPEG2 W128 H96 "));
    assert!(written == want);
}

/// The bits of `bytes`, most significant first.
fn bits(bytes: &[u8]) -> Vec<bool> {
    bytes
        .iter()
        .flat_map(|b| (0..8).rev().map(move |k| b >> k & 1 == 1))
        .collect()
}

/// `stream`, whose sequence may code fields (`frame_mbs_only_flag` clear) and whose pictures
/// are frames, with its first slice made a top field picture: `field_pic_flag` 1 and
/// `bottom_field_flag` 0 put in after its `frame_num`, as no encoder at hand writes fields.
fn first_slice_as_field(stream: &[u8]) -> Vec<u8> {
    let units = annex_b(stream);
    let sps = units.iter().find(|u| u[0] & 0x1F == 7).unwrap();
    let sps = pieria_headers::h264::parse_sequence(sps, &Limits::default()).unwrap();
    assert!(!sps.frame_mbs_only && !sps.mb_adaptive_frame_field);
    let mut out = Vec::new();
    let mut done = false;
    for unit in units {
        out.extend_from_slice(&[0, 0, 0, 1]);
        if done || unit[0] & 0x1F != 5 {
            out.extend_from_slice(unit);
            continue;
        }
        let mut b = bits(&pieria_headers::nal::rbsp(&unit[1..]));
        // first_mb_in_slice, slice_type and pic_parameter_set_id, then frame_num.
        let mut at = 0;
        for _ in 0..3 {
            let zeros = b[at..].iter().take_while(|&&x| !x).count();
            at += 2 * zeros + 1;
        }
        at += usize::from(sps.log2_max_frame_num_minus4) + 4;
        b.splice(at..at, [true, false]);
        b.resize(b.len().div_ceil(8) * 8, false);
        let rbsp: Vec<u8> = b
            .chunks(8)
            .map(|c| c.iter().fold(0, |v, &x| v << 1 | u8::from(x)))
            .collect();
        out.push(unit[0]);
        out.extend(pieria_headers::nal::emulation_prevented(&rbsp));
        done = true;
    }
    out
}

#[test]
fn refuses_fields_and_mbaff_with_the_gpu_paths_status_and_no_wrong_picture() {
    let field = std::env::temp_dir().join(format!("pieria-cpu-{}-field.h264", std::process::id()));
    let frames = std::fs::read(crates().join("pieria-h264/tests/files/crop-122x92.h264")).unwrap();
    std::fs::write(&field, first_slice_as_field(&frames)).unwrap();
    for path in [
        crates().join("pieria-gpu/tests/files/mbaff-176x144.h264"),
        crates().join("pieria-headers/tests/files/h264/mbaff.h264"),
        crates().join("pieria-headers/tests/files/h264-interlaced.h264"),
        field.clone(),
    ] {
        let (result, written) = gpu_decode_cpu(&path, "");
        assert_eq!(result.map(|_| ()), Err(4), "{}", path.display());
        assert!(
            written.is_empty(),
            "{}: {} bytes",
            path.display(),
            written.len()
        );
    }
    // The refusal names fields, as `pieria-h264` does, not a header it couldn't read.
    let mut command = vec![field.clone().into_os_string(), "-o".into()];
    command.push(std::env::temp_dir().join("pieria-cpu-field.yuv").into());
    command.extend(args("--api cpu"));
    let refused = decode(&options(&command).unwrap()).unwrap_err();
    assert_eq!(refused.code, 4);
    assert!(
        refused.message.contains("field pictures"),
        "{}",
        refused.message
    );
    let _ = std::fs::remove_file(std::env::temp_dir().join("pieria-cpu-field.yuv"));
    std::fs::remove_file(&field).unwrap();
}

#[test]
fn refuses_other_codecs_on_the_processor() {
    for path in [
        "pieria-cli/tests/files/hevc-open-gop-176x144.h265",
        "pieria-cli/tests/files/hevc-open-gop-176x144.mkv",
        "pieria-cli/tests/files/av1-access-256x144.webm",
    ] {
        let (result, written) = gpu_decode_cpu(&crates().join(path), "");
        assert_eq!(result.map(|_| ()), Err(4), "{path}");
        assert!(written.is_empty(), "{path}");
    }
}
