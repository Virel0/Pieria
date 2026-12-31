//! H.265 on the processor behind `gpu-decode`: every frame it writes, bit for bit as
//! `pieria-hevc` decodes the stream alone and as ffmpeg's decoder does, the summary, tags and
//! order the GPU path gives the same stream, and what is refused.

use pieria_gpu::decode::Step;
use pieria_gpu::decode::hevc::Stream;

use super::*;
use crate::testing::h265::refused_part_way;

/// `pieria-hevc`'s own frames of the Annex B stream at `path`, on one thread: each frame's
/// bytes, as NV12 or P010.
fn own_frames(path: &Path) -> Vec<Vec<u8>> {
    let data = std::fs::read(path).unwrap();
    let mut d = pieria_hevc::Decoder::new(&Limits::default());
    let mut frames = Vec::new();
    let mut sink = |f: &pieria_hevc::Frame<'_>| {
        frames.push(f.data.to_vec());
        Ok(())
    };
    for nal in annex_b(&data) {
        d.push(nal, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    frames
}

/// The committed Annex B streams of `folder` in `crates`, named `*.EXTENSION`, but those the
/// decoder refuses.
fn streams_in(folder: &str, extension: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(crates().join(folder))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == extension))
        .filter(|p| !p.to_string_lossy().contains("hevc-refused"))
        .collect();
    paths.sort();
    paths
}

/// Every committed Annex B stream of H.265 the decoder takes: `pieria-hevc`'s 13, the GPU
/// decoders' 7, the CLI's 2 and the 10 of the headers' tests.
fn streams() -> Vec<PathBuf> {
    let mut out = streams_in("pieria-hevc/tests/files", "hevc");
    out.extend(streams_in("pieria-gpu/tests/files", "h265"));
    out.extend(streams_in("pieria-cli/tests/files", "h265"));
    out.extend(streams_in("pieria-headers/tests/files/hevc", "h265"));
    assert_eq!(out.len(), 32);
    out
}

#[test]
fn sends_h265_where_h264_goes_and_no_other_codec() {
    let all = [
        Interface::RenderNode,
        Interface::Nvdec,
        Interface::VulkanVideo,
    ];
    let went = |api, codec, device, found: Option<Interface>| {
        let present = |i| Some(i) == found;
        chosen(api, codec, device, &present).map_err(|f| f.code)
    };
    for api in [Api::Auto, Api::Vulkan, Api::Vaapi, Api::Nvdec, Api::Cpu] {
        for device in [None, Some(0)] {
            for found in [None].into_iter().chain(all.map(Some)) {
                let alone = api == Api::Auto && device.is_none() && found.is_none();
                for codec in [Codec::H264, Codec::H265, Codec::Av1] {
                    let taken = api == Api::Cpu || alone;
                    assert_eq!(went(api, codec, device, found), Ok(taken), "{api:?}");
                }
                // Under `auto`, which GPU decodes VP9 is asked elsewhere (`vp9_choice`).
                let taken = api == Api::Cpu;
                assert_eq!(went(api, Codec::Vp9, device, found), Ok(taken), "{api:?}");
                // The GPUs' VC-1 has to be named, so `auto` takes the processor whatever is there.
                let taken = matches!(api, Api::Auto | Api::Cpu);
                assert_eq!(went(api, Codec::Vc1, device, found), Ok(taken), "{api:?}");
            }
        }
    }
}

#[test]
fn writes_every_frame_as_the_processors_decoder_and_ffmpeg_do() {
    let mut files: Vec<(PathBuf, PathBuf)> =
        streams().into_iter().map(|s| (s.clone(), s)).collect();
    for name in ["hevc-open-gop-176x144", "hevc-main10-176x144"] {
        let stream = crates().join(format!("pieria-cli/tests/files/{name}.h265"));
        for file in ["mkv", "mp4"] {
            files.push((stream.clone(), stream.with_extension(file)));
        }
    }
    let mut compared = 0;
    for (stream, file) in files {
        let frames = own_frames(&stream);
        let (summary, written) = gpu_decode_cpu(&file, "");
        let summary = summary.unwrap_or_else(|code| panic!("{}: {code}", file.display()));
        assert_eq!((summary.api, summary.device.as_str()), ("cpu", "processor"));
        let format = if summary.bit_depth == 10 {
            "p010"
        } else {
            "nv12"
        };
        assert_eq!((summary.codec, summary.pixel_format), ("hevc", format));
        assert_eq!(summary.frames, frames.len() as u64, "{}", file.display());
        assert!(!frames.is_empty(), "{}", file.display());
        assert!(written == frames.concat(), "{}", file.display());
        // The headers' streams and one of the GPU decoders' have no pictures recorded.
        let crc = stream.with_extension("crc");
        if crc.exists() {
            let own: Vec<u32> = frames.iter().map(|f| crc32(f)).collect();
            assert_eq!(own, crcs(&crc), "{}", file.display());
            compared += 1;
        }
    }
    assert_eq!(compared, 25);
}

/// What a decoder makes of a stream but its samples: its format, its counters, and each
/// picture's place in output order with the tag of the unit it came from.
type Described = (Option<Format>, Stats, Vec<(i32, Option<u64>)>);

/// What the GPU path makes of `units`, tagged by their places, with no GPU to decode them; none
/// if it refuses them.
fn on_a_gpu(units: &[&[u8]]) -> Option<Described> {
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for (n, unit) in (0..).zip(units) {
        stream.set_tag(Some(n));
        stream.push(unit, &mut steps).ok()?;
    }
    stream.finish(&mut steps);
    let (mut format, mut shown) = (None, Vec::new());
    for step in steps {
        match step {
            Step::Decode(job) => format = format.or(Some(job.format)),
            Step::Output { order, tag, .. } => shown.push((order, tag)),
            Step::Conceal { .. } => panic!("H.265 is never concealed"),
        }
    }
    Some((format, stream.stats(), shown))
}

/// What the processor's decoder makes of them, on `threads`.
fn on_the_processor(units: &[&[u8]], threads: usize) -> Described {
    let limits = Limits::default();
    pieria_hevc::decode_threaded(Threads::new(threads), limits, |d| {
        let mut d = CpuDecoder::new(d, &limits);
        let mut shown = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            shown.push((f.order, f.tag));
            Ok(())
        };
        for (n, unit) in (0..).zip(units) {
            d.set_tag(Some(n));
            d.push(unit, &mut sink).map_err(|s| s.failure).unwrap();
        }
        d.finish(&mut sink).map_err(|s| s.failure).unwrap();
        (d.format(), d.stats(), shown)
    })
    .unwrap()
}

#[test]
fn describes_counts_orders_and_tags_as_the_gpu_path_does() {
    let (mut skipped, mut refused) = (0, Vec::new());
    for path in streams() {
        let data = std::fs::read(&path).unwrap();
        let units = annex_b(&data);
        // Whole, and from its second parameter sets or picture on, as a stream cut anywhere.
        for from in [0, units.len() / 3, units.len() / 2] {
            // The sets first, as a file's configuration has them.
            let sets = units[..from]
                .iter()
                .filter(|u| (32..35).contains(&(u[0] >> 1)));
            let cut: Vec<&[u8]> = sets.chain(&units[from..]).copied().collect();
            let Some(gpu) = on_a_gpu(&cut) else {
                refused.push(path.file_name().unwrap().to_owned());
                break;
            };
            for threads in [1, 3] {
                let own = on_the_processor(&cut, threads);
                assert_eq!(own, gpu, "{} from {from}", path.display());
            }
            skipped += gpu.1.skipped_pictures;
        }
    }
    assert!(skipped > 0, "no picture was left out where decoding starts");
    // x265 marks an intra-only stream with a range extensions profile, whose tools it doesn't
    // use: only the processor's decoder takes it.
    assert_eq!(refused, ["intra-64.hevc"]);
}

#[test]
fn says_so_where_a_stream_holds_no_picture_to_begin_with() {
    // An open GOP's pictures without the CRA or IDR picture they need: all are passed over, so
    // nothing is written, as on a GPU.
    let path = crates().join("pieria-cli/tests/files/hevc-open-gop-176x144.h265");
    let data = std::fs::read(path).unwrap();
    let mut stream = Vec::new();
    for unit in annex_b(&data) {
        if !(16..24).contains(&(unit[0] >> 1)) {
            stream.extend_from_slice(&[0, 0, 1]);
            stream.extend_from_slice(unit);
        }
    }
    let input = crate::testing::saved("no-start.h265", &stream);
    let (result, written) = gpu_decode_cpu(Path::new(&*input), "");
    assert_eq!(result.map(|_| ()), Err(5));
    assert!(written.is_empty());
}

#[test]
fn writes_main_10_as_yuv4mpeg2_as_the_gpu_path_does() {
    let path = crates().join("pieria-cli/tests/files/hevc-main10-176x144.h265");
    let mut want = Vec::new();
    let mut writer = crate::gpu_decode::y4m::Writer::new();
    for data in own_frames(&path) {
        let frame = frame([176, 144], &data, 0, None);
        writer.write(&mut want, &frame).unwrap();
    }
    let name = std::process::id();
    let out = std::env::temp_dir().join(format!("pieria-cpu-{name}-hevc-main10.y4m"));
    let mut command = vec![path.into_os_string(), "-o".into(), out.clone().into()];
    command.extend(args("--api cpu"));
    decode(&options(&command).unwrap())
        .map_err(|f| f.code)
        .unwrap();
    let written = std::fs::read(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    assert!(written.starts_with(b"YUV4MPEG2 W176 H144 Ip A0:0 C420p10 "));
    assert!(written == want);
}

#[test]
fn refuses_the_formats_the_gpu_path_refuses() {
    for (format, what) in [
        ("yuv422p", "chroma formats"),
        ("yuv444p", "chroma formats"),
        ("gray", "chroma formats"),
        ("yuv420p12le", "bit depths"),
    ] {
        let path = crates().join(format!(
            "pieria-cli/tests/files/hevc-refused-{format}-64x64.h265"
        ));
        let out = std::env::temp_dir().join(format!(
            "pieria-cpu-{}-hevc-{format}.yuv",
            std::process::id()
        ));
        let mut command = vec![path.clone().into(), "-o".into(), out.clone().into()];
        command.extend(args("--api cpu"));
        let refused = decode(&options(&command).unwrap()).unwrap_err();
        assert_eq!(refused.code, 4, "{format}");
        assert!(refused.message.contains(what), "{}", refused.message);
        assert!(!out.exists(), "{format}: output left behind");
        // The GPU path stops at the same picture.
        let data = std::fs::read(&path).unwrap();
        let mut gpu = Stream::new(&Limits::default());
        let taken = annex_b(&data)
            .into_iter()
            .try_for_each(|u| gpu.push(u, &mut Vec::new()));
        assert!(taken.is_err(), "{format}");
    }
}

#[test]
fn removes_what_it_wrote_when_a_refused_picture_comes_part_way() {
    // The first two groups of pictures come out before the 4:2:2 picture is met: those are
    // written, then the refusal removes them with the output.
    let stream = refused_part_way();
    let mut d = pieria_hevc::Decoder::new(&Limits::default());
    let mut before = 0;
    let mut sink = |_: &pieria_hevc::Frame<'_>| {
        before += 1;
        Ok(())
    };
    let refused = annex_b(&stream)
        .into_iter()
        .try_for_each(|u| d.push(u, &mut sink));
    assert!(refused.is_err());
    assert!(before > 0, "no frame before the refused picture");
    let input = crate::testing::saved("part-way.h265", &stream);
    for out in ["hevc-part-way.yuv", "hevc-part-way.y4m"] {
        let out = std::env::temp_dir().join(format!("pieria-cpu-{}-{out}", std::process::id()));
        let mut command = vec![input.clone(), "-o".into(), out.clone().into()];
        command.extend(args("--api cpu"));
        let refused = decode(&options(&command).unwrap()).unwrap_err();
        assert_eq!(refused.code, 4);
        let message = refused.message;
        assert!(message.contains("chroma formats"), "{message}");
        assert!(!out.exists(), "{} left behind", out.display());
    }
}
