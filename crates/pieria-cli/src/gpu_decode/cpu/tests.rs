//! H.264 on the processor behind `gpu-decode`: when it's chosen, and every frame it writes, bit
//! for bit as `pieria-h264` decodes the stream alone and as ffmpeg's decoder does (the `.crc`
//! files the CPU decoder's and the GPU decoders' tests check against).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use pieria_headers::nal::annex_b;

use pieria_gpu::decode::Frame;

use super::*;
use crate::gpu_decode::container::tests::{crc32, crcs};
use crate::gpu_decode::{Summary, decode, options};
use crate::testing::h264::refused_part_way;

mod av1;
mod hevc;
mod mpeg4;
mod ten_bits;
mod vp8;
mod vp9;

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
    // `--api cpu` takes H.264 and VP9 whatever the machine has.
    assert_eq!(chosen(Api::Cpu, Codec::H264, None, &never), Ok(true));
    assert_eq!(chosen(Api::Cpu, Codec::H264, Some(1), &never), Ok(true));
    assert_eq!(chosen(Api::Cpu, Codec::Vp9, None, &never), Ok(true));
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
    assert_eq!(chosen(Api::Auto, Codec::Vp9, None, &never), Ok(false));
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
    // 22 of `pieria-h264`'s, field pictures and MBAFF frames among them, the GPU decoders' two
    // and the CLI's three files.
    assert_eq!(streams.len(), 27);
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

#[test]
fn writes_mbaff_frames_as_the_processors_decoder_does() {
    // Interlaced streams of MBAFF frames, refused until MBAFF was decoded: every frame written,
    // as `pieria-h264` decodes the stream alone, and as ffmpeg's decoder does where the GPU
    // decoders' tests recorded its CRCs.
    for path in [
        crates().join("pieria-gpu/tests/files/mbaff-176x144.h264"),
        crates().join("pieria-headers/tests/files/h264/mbaff.h264"),
        crates().join("pieria-headers/tests/files/h264-interlaced.h264"),
    ] {
        let frames = own_frames(&path);
        let (summary, written) = gpu_decode_cpu(&path, "");
        let summary = summary.unwrap_or_else(|code| panic!("{}: {code}", path.display()));
        assert!(summary.interlaced, "{}", path.display());
        assert_eq!(summary.frames, frames.len() as u64, "{}", path.display());
        assert!(
            !frames.is_empty() && written == frames.concat(),
            "{}",
            path.display()
        );
        let crc = path.with_extension("crc");
        if crc.exists() {
            let theirs: Vec<u32> = frames.iter().map(|f| crc32(f)).collect();
            assert_eq!(theirs, crcs(&crc), "{}", path.display());
        }
    }
}

#[test]
fn takes_vp9_on_the_processor_and_refuses_what_its_decoder_does() {
    let files = crates().join("pieria-cli/tests/files");
    let (result, written) = gpu_decode_cpu(&files.join("vp9-altref-256x144.webm"), "");
    let summary = result.unwrap();
    assert_eq!((summary.api, summary.codec), ("cpu", "vp9"));
    let frames: Vec<u32> = written.chunks(256 * 144 * 3 / 2).map(crc32).collect();
    let theirs = crates().join("pieria-gpu/tests/files/vp9-altref-256x144.crc");
    assert_eq!(frames, crcs(&theirs));
    for name in ["vp9-four-four-four.webm", "vp9-twelve-bit.webm"] {
        let (result, written) = gpu_decode_cpu(&files.join(name), "");
        assert_eq!(result.map(|_| ()), Err(4), "{name}");
        assert!(written.is_empty(), "{name}");
    }
}

#[test]
fn removes_what_it_wrote_when_a_refused_picture_comes_part_way() {
    // The processor's decoder hands on frames of the first two copies before it meets the High
    // 10 picture: those are written, then the refusal removes them with the output.
    let stream = refused_part_way();
    let mut d = pieria_h264::Decoder::new(&Limits::default());
    let mut before = 0;
    let mut sink = |_: &pieria_h264::Frame<'_>| {
        before += 1;
        Ok(())
    };
    let refused = annex_b(&stream)
        .into_iter()
        .try_for_each(|u| d.push(u, &mut sink));
    assert!(refused.is_err());
    assert!(before > 0, "no frame before the refused picture");
    let name = std::process::id();
    let input = std::env::temp_dir().join(format!("pieria-cpu-{name}-part-way.h264"));
    std::fs::write(&input, &stream).unwrap();
    for out in ["part-way.yuv", "part-way.y4m"] {
        let out = std::env::temp_dir().join(format!("pieria-cpu-{name}-{out}"));
        let mut command = vec![
            input.clone().into_os_string(),
            "-o".into(),
            out.clone().into(),
        ];
        command.extend(args("--api cpu"));
        let refused = decode(&options(&command).unwrap()).unwrap_err();
        assert_eq!(refused.code, 4);
        assert!(
            refused.message.contains("High 4:4:4"),
            "{}",
            refused.message
        );
        assert!(!out.exists(), "{} left behind", out.display());
    }
    std::fs::remove_file(&input).unwrap();
}
