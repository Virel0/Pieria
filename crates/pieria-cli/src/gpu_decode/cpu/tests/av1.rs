//! AV1 on the processor behind `gpu-decode`: every frame it writes, bit for bit as
//! `pieria-av1dec` decodes the stream alone and as ffmpeg's libdav1d decoder does, without film
//! grain; the summary, tags and order the GPU path gives the same stream; and what is refused.

use pieria_gpu::decode::Step;
use pieria_gpu::decode::av1::Stream;
use pieria_headers::av1::{kind, obus, temporal_units};

use super::*;
use crate::testing::av1::{high_profile, refused_part_way};

/// `pieria-av1dec`'s own frames of the OBU stream at `path`, on one thread and without film
/// grain: each frame's bytes, as NV12 or P010, and whether it is monochrome.
fn own_frames(path: &Path) -> (Vec<Vec<u8>>, bool) {
    let data = std::fs::read(path).unwrap();
    let limits = Limits::default();
    let mut d = pieria_av1dec::Decoder::new(&limits);
    d.set_film_grain(false);
    let (mut frames, mut monochrome) = (Vec::new(), false);
    let mut sink = |f: &pieria_av1dec::Frame<'_>| {
        frames.push(f.data.to_vec());
        monochrome |= f.monochrome;
        Ok(())
    };
    for unit in temporal_units(&data, &limits).unwrap() {
        d.push(unit, &mut sink).unwrap();
    }
    d.finish(&mut sink).unwrap();
    (frames, monochrome)
}

/// Every committed OBU stream of AV1: `pieria-av1dec`'s 23, the GPU decoders' 6, the CLI's own
/// and the 12 of the headers' tests.
fn streams() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for folder in ["av1dec", "gpu", "cli", "headers"] {
        let sub = if folder == "headers" { "/av1" } else { "" };
        let folder = crates().join(format!("pieria-{folder}/tests/files{sub}"));
        let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "obu"))
            .collect();
        paths.sort();
        out.extend(paths);
    }
    assert_eq!(out.len(), 42);
    out
}

/// The CRC-32s ffmpeg's libdav1d decoder gave the frames of `stream` without film grain, if
/// they are recorded.
fn recorded(stream: &Path) -> Option<Vec<u32>> {
    ["plain.crc", "crc"]
        .into_iter()
        .map(|e| stream.with_extension(e))
        .find(|p| p.exists())
        .map(|p| crcs(&p))
}

#[test]
fn sends_av1_where_h265_goes() {
    let all = [
        Interface::RenderNode,
        Interface::Nvdec,
        Interface::VulkanVideo,
    ];
    for api in [Api::Auto, Api::Vulkan, Api::Vaapi, Api::Nvdec, Api::Cpu] {
        for device in [None, Some(0)] {
            for found in [None].into_iter().chain(all.map(Some)) {
                let went = |codec| {
                    let present = |i| Some(i) == found;
                    chosen(api, codec, device, &present).map_err(|f| f.code)
                };
                let alone = api == Api::Auto && device.is_none() && found.is_none();
                assert_eq!(went(Codec::Av1), Ok(api == Api::Cpu || alone), "{api:?}");
                assert_eq!(went(Codec::Av1), went(Codec::H265), "{api:?}");
            }
        }
    }
}

#[test]
fn writes_every_frame_as_the_processors_decoder_and_ffmpeg_do() {
    let mut files: Vec<(PathBuf, PathBuf)> =
        streams().into_iter().map(|s| (s.clone(), s)).collect();
    for (folder, name) in [
        ("pieria-gpu", "av1-access-256x144"),
        ("pieria-cli", "av1-grain10-176x144"),
    ] {
        let stream = crates().join(format!("{folder}/tests/files/{name}.obu"));
        for kind in ["webm", "mp4"] {
            let file = crates().join(format!("pieria-cli/tests/files/{name}.{kind}"));
            files.push((stream.clone(), file));
        }
    }
    let mut compared = 0;
    for (stream, file) in files {
        let (frames, monochrome) = own_frames(&stream);
        let (summary, written) = gpu_decode_cpu(&file, "");
        let summary = summary.unwrap_or_else(|code| panic!("{}: {code}", file.display()));
        assert_eq!((summary.api, summary.device.as_str()), ("cpu", "processor"));
        let format = if summary.bit_depth == 10 {
            "p010"
        } else {
            "nv12"
        };
        assert_eq!((summary.codec, summary.pixel_format), ("av1", format));
        assert_eq!(summary.frames, frames.len() as u64, "{}", file.display());
        assert!(!frames.is_empty(), "{}", file.display());
        assert!(written == frames.concat(), "{}", file.display());
        // Of a monochrome stream only the luma is recorded, which `pieria-av1dec`'s own tests
        // compare; the headers' streams and one of the GPU decoders' have nothing recorded.
        if let Some(want) = recorded(&stream).filter(|_| !monochrome) {
            let own: Vec<u32> = frames.iter().map(|f| crc32(f)).collect();
            assert_eq!(own, want, "{}", file.display());
            compared += 1;
        }
    }
    assert_eq!(compared, 31);
}

/// What a decoder makes of a stream but its samples: its format, its counters, and each frame's
/// place in output order with the tag of the unit that showed it.
type Described = (Option<Format>, Stats, Vec<(i32, Option<u64>)>);

/// What the GPU path makes of `units`, tagged by their places, with no GPU to decode them; why,
/// if it refuses them.
fn on_a_gpu(units: &[Vec<u8>]) -> Result<Described, String> {
    let mut stream = Stream::new(&Limits::default());
    let mut steps = Vec::new();
    for (n, unit) in (0..).zip(units) {
        stream.set_tag(Some(n));
        stream.push(unit, &mut steps).map_err(|e| e.to_string())?;
    }
    let (mut format, mut shown) = (None, Vec::new());
    for step in steps {
        match step {
            Step::Decode(job) => format = format.or(Some(job.format)),
            Step::Output { order, tag, .. } => shown.push((order, tag)),
            Step::Conceal { .. } => panic!("AV1 is never concealed"),
        }
    }
    Ok((format, stream.stats(), shown))
}

/// What the processor's decoder makes of them, on `threads`.
fn on_the_processor(units: &[Vec<u8>], threads: usize) -> Result<Described, String> {
    let limits = Limits::default();
    pieria_av1dec::decode_threaded(Threads::new(threads), limits, |d| {
        let mut d = CpuDecoder::new(d, &limits);
        let mut shown = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            shown.push((f.order, f.tag));
            Ok(())
        };
        for (n, unit) in (0..).zip(units) {
            d.set_tag(Some(n));
            d.push(unit, &mut sink).map_err(|s| s.failure.message)?;
        }
        d.finish(&mut sink).map_err(|s| s.failure.message)?;
        Ok((d.format(), d.stats(), shown))
    })
    .unwrap()
}

/// The sequence header OBU of `unit`, as a unit of its own, as a file's configuration has it.
fn sequence_of(unit: &[u8]) -> Vec<u8> {
    let read = obus(unit).unwrap();
    let sequence = read.iter().find(|o| o.obu_type == kind::SEQUENCE_HEADER);
    let sequence = sequence.unwrap();
    unit[sequence.offset..sequence.payload_offset + sequence.payload.len()].to_vec()
}

/// The units of the stream at `path`, and changed: from a third and from half of it on after its
/// sequence header, as a stream cut anywhere, and with the unit half way broken off.
fn whole_and_cut(path: &Path) -> [Vec<Vec<u8>>; 4] {
    let data = std::fs::read(path).unwrap();
    let units: Vec<Vec<u8>> = temporal_units(&data, &Limits::default())
        .unwrap()
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();
    let from = |at: usize| {
        let mut cut = vec![sequence_of(&units[0])];
        cut.extend_from_slice(&units[at..]);
        cut
    };
    let mut broken = units.clone();
    let half = &mut broken[units.len() / 2];
    half.truncate(half.len() / 2);
    [
        units.clone(),
        from(units.len() / 3),
        from(units.len() / 2),
        broken,
    ]
}

#[test]
fn describes_counts_orders_and_tags_as_the_gpu_path_does() {
    let (mut skipped, mut dropped, mut grain) = (0, 0, 0);
    let mut only_here = Vec::new();
    for path in streams() {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        for (n, units) in whole_and_cut(&path).iter().enumerate() {
            let own = on_the_processor(units, 1).unwrap();
            assert_eq!(on_the_processor(units, 3).unwrap(), own, "{name}, cut {n}");
            let gpu = on_a_gpu(units);
            // Monochrome streams, which the GPU path refuses, and frames larger than their
            // sequence says, as SVT-AV1 writes with superres, whose units it drops.
            let monochrome = gpu.as_ref().is_err_and(|why| why.contains("4:2:0"));
            let oversized = name == "svt-oversized" && own.1.pictures > 0;
            if monochrome || oversized {
                let taken = gpu.map_or(0, |g| g.1.pictures);
                assert!(own.1.pictures > taken, "{name}, cut {n}");
                only_here.push(name.clone());
                continue;
            }
            assert_eq!(Ok(&own), gpu.as_ref(), "{name}, cut {n}");
            skipped += own.1.skipped_pictures;
            dropped += own.1.dropped_pictures;
            grain += own.1.grain_left_out;
        }
    }
    assert!(skipped > 0 && dropped > 0 && grain > 0);
    only_here.dedup();
    assert_eq!(only_here, ["crafted-76", "crafted-83", "svt-oversized"]);
}

#[test]
fn drops_a_unit_whose_sequence_changes_after_its_frame_as_the_gpu_path_does() {
    let gpu = crates().join("pieria-gpu/tests/files");
    let [units, ..] = whole_and_cut(&gpu.join("av1-access-256x144.obu"));
    let [other, ..] = whole_and_cut(&gpu.join("av1-tiles-512x256.obu"));
    let mut changed = units.clone();
    changed[3].extend(sequence_of(&other[0]));
    let own = on_the_processor(&changed, 1).unwrap();
    assert_eq!(own.1.dropped_pictures, 1);
    assert_eq!(on_the_processor(&changed, 3).unwrap(), own);
    assert_eq!(on_a_gpu(&changed).unwrap(), own);
}

#[test]
fn says_so_where_a_stream_holds_no_frame_to_begin_with() {
    // The frames between two key frames, after the sequence header: all are passed over, so
    // nothing is written, as on a GPU.
    let path = crates().join("pieria-gpu/tests/files/av1-access-256x144.obu");
    let [units, ..] = whole_and_cut(&path);
    let mut stream = vec![0x12, 0x00];
    let sequence = sequence_of(&units[0]);
    stream.extend(&sequence);
    stream.extend(units[1..8].concat());
    let input = crate::testing::saved("no-start.obu", &stream);
    let (result, written) = gpu_decode_cpu(Path::new(&*input), "");
    assert_eq!(result.map(|_| ()), Err(5));
    assert!(written.is_empty());
    // The same of the High profile: no frame needing it came, so it isn't refused.
    let units = units[1..8].iter().cloned();
    let high: Vec<Vec<u8>> = std::iter::once(high_profile(&sequence))
        .chain(units)
        .collect();
    let own = on_the_processor(&high, 1).unwrap();
    assert_eq!(on_a_gpu(&high).unwrap(), own);
    assert_eq!((own.0, own.1.skipped_pictures > 0), (None, true));
}

#[test]
fn writes_10_bits_as_yuv4mpeg2_as_the_gpu_path_does() {
    let path = crates().join("pieria-cli/tests/files/av1-grain10-176x144.obu");
    let mut want = Vec::new();
    let mut writer = crate::gpu_decode::y4m::Writer::new();
    for data in own_frames(&path).0 {
        let frame = frame([176, 144], &data, 0, None);
        writer.write(&mut want, &frame).unwrap();
    }
    let name = std::process::id();
    let out = std::env::temp_dir().join(format!("pieria-cpu-{name}-av1-grain10.y4m"));
    let mut command = vec![path.into_os_string(), "-o".into(), out.clone().into()];
    command.extend(args("--api cpu"));
    let summary = decode(&options(&command).unwrap())
        .map_err(|f| f.code)
        .unwrap();
    // Every frame asks for grain, and none has it.
    assert_eq!((summary.frames, summary.grain_left_out), (12, 12));
    let written = std::fs::read(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    assert!(written.starts_with(b"YUV4MPEG2 W176 H144 Ip A0:0 C420p10 "));
    assert!(written == want);
}

/// Checks that `stream` is refused with status 4 and a message holding `what`, and leaves no
/// output, raw or YUV4MPEG2.
fn refused(name: &str, stream: &[u8], what: &str) {
    let input = crate::testing::saved(&format!("{name}.obu"), stream);
    for kind in ["yuv", "y4m"] {
        let file = format!("pieria-cpu-{}-av1-{name}.{kind}", std::process::id());
        let out = std::env::temp_dir().join(file);
        let mut command = vec![input.clone(), "-o".into(), out.clone().into()];
        command.extend(args("--api cpu"));
        let refused = decode(&options(&command).unwrap()).unwrap_err();
        assert_eq!(refused.code, 4, "{name}");
        assert!(refused.message.contains(what), "{}", refused.message);
        assert!(!out.exists(), "{} left behind", out.display());
    }
}

#[test]
fn refuses_what_the_gpu_path_refuses_and_removes_what_it_wrote() {
    let gpu = crates().join("pieria-gpu/tests/files");
    let [units, ..] = whole_and_cut(&gpu.join("av1-access-256x144.obu"));
    // The High profile from the start, and at the second key frame, after eight frames.
    let mut high = units.clone();
    high[0] = high_profile(&high[0]);
    assert!(on_a_gpu(&high).unwrap_err().contains("profile"));
    refused("high", &high.concat(), "profile other than Main");
    let part_way = refused_part_way();
    let limits = Limits::default();
    let mut d = pieria_av1dec::Decoder::new(&limits);
    let mut before = 0;
    let mut sink = |_: &pieria_av1dec::Frame<'_>| {
        before += 1;
        Ok(())
    };
    let ended = temporal_units(&part_way, &limits)
        .unwrap()
        .into_iter()
        .try_for_each(|u| d.push(u, &mut sink));
    assert!(ended.is_err());
    assert_eq!(before, 8);
    refused("part-way", &part_way, "profile other than Main");
    // An operating point of two spatial layers: `operating_point_idc` 0x301, whose twelve bits
    // begin after the profile's three, four flags' and the points' count's five.
    let mut layered = units.clone();
    let start = sequence_of(&units[0]).len();
    let at = obus(&units[0]).unwrap()[1].payload_offset;
    assert!(at < start + 2);
    assert_eq!(layered[0][at + 1] & 0x0F, 0, "one operating point");
    layered[0][at + 1] |= 0x03;
    layered[0][at + 2] |= 0x01;
    let why = "more than one spatial layer";
    assert!(on_a_gpu(&layered).unwrap_err().contains(why));
    refused("layers", &layered.concat(), why);
    // A later sequence of another bit depth, which no GPU session opened for the first takes.
    let grain = std::fs::read(gpu.join("av1-grain10-256x144.obu")).unwrap();
    let mut deeper = units.concat();
    deeper.extend(grain);
    refused("deeper", &deeper, "bit depth changes");
}
