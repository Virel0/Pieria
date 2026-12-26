//! H.264 no GPU takes through the jobs: chosen for the processor under `auto` whatever the
//! machine has, and its pictures those `pieria-h264` and ffmpeg's decoder give.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use pieria_headers::nal::annex_b;
use pieria_probe::Details;

use super::*;
use crate::gpu_decode::container::tests::{crc32, crcs};
use crate::gpu_decode::{Summary, decode, options};
use crate::testing::h264::h264_matroska;
use crate::testing::{crates, saved};

/// One of `pieria-h264`'s streams of 9 or 10 bits.
fn stream(name: &str) -> PathBuf {
    let files = crates().join("pieria-h264/tests/files/deep");
    files.join(name).with_extension("264")
}

/// Runs `gpu-decode IN -o OUT` with `extra` options, OUT ending in `ending`: its summary or its
/// failure, and the bytes written.
fn run(input: &Path, ending: &str, extra: &[&str]) -> (Result<Summary, Failure>, Vec<u8>) {
    let name = input.file_name().unwrap().to_string_lossy();
    // Tests run beside each other, so each command writes a file of its own.
    let name = format!(
        "pieria-deep-{}-{name}{}.{ending}",
        std::process::id(),
        extra.concat()
    );
    let out = std::env::temp_dir().join(name);
    let mut command: Vec<OsString> = vec![input.into(), "-o".into(), out.clone().into()];
    command.extend(extra.iter().map(OsString::from));
    let result = decode(&options(&command).unwrap());
    let written = std::fs::read(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    (result, written)
}

#[test]
fn only_autos_h264_with_no_device_is_settled_by_its_depth() {
    let codecs = [Codec::H264, Codec::H265, Codec::Av1, Codec::Vc1, Codec::Vp9];
    for api in [Api::Auto, Api::Vulkan, Api::Vaapi, Api::Nvdec, Api::Cpu] {
        for codec in codecs {
            for device in [None, Some(0)] {
                let alone = (api, codec, device) == (Api::Auto, Codec::H264, None);
                let deep = if alone { Api::Cpu } else { api };
                assert_eq!(settled(api, codec, device, true), deep);
                assert_eq!(settled(api, codec, device, false), api);
                assert_eq!(matters(api, codec, device), alone);
            }
        }
    }
}

#[test]
fn auto_writes_ffmpegs_frames_of_ten_bit_streams_on_any_machine() {
    for name in ["ten-cavlc", "ten-cabac", "ten-mbaff-cabac", "ten-paff"] {
        let elementary = stream(name);
        let want = crcs(&elementary.with_extension("crc"));
        let size = if name == "ten-cabac" {
            [122, 90]
        } else {
            [128, 96]
        };
        let bytes = std::fs::read(&elementary).unwrap();
        let mkv = saved(&format!("{name}.mkv"), &h264_matroska(&bytes, size));
        let mut inputs = vec![elementary.as_path()];
        // The helper takes each frame to be one picture, which a field pair isn't.
        if name != "ten-paff" {
            inputs.push(Path::new(&*mkv));
        }
        for input in inputs {
            let (summary, written) = run(input, "yuv", &[]);
            let s = summary.unwrap_or_else(|f| panic!("{name}: {}", f.message));
            assert_eq!((s.api, s.device.as_str()), ("cpu", "processor"), "{name}");
            assert_eq!((s.profile_idc, s.bit_depth), (110, 10), "{name}");
            assert_eq!(
                (s.pixel_format, [s.width, s.height].map(u64::from)),
                ("p010", size)
            );
            assert_eq!(s.frames, want.len() as u64, "{name}");
            let frames: Vec<u32> = written
                .chunks((size[0] * size[1] * 3) as usize)
                .map(crc32)
                .collect();
            assert_eq!(frames, want, "{name}");
        }
    }
}

#[test]
fn nine_bit_pictures_are_written_in_the_top_bits() {
    // As planes, YUV4MPEG2 has 10 bits a sample, so 9-bit ones are doubled; ffmpeg's own
    // checksums are of the numbers themselves.
    let input = stream("nine-cavlc");
    let (summary, written) = run(&input, "y4m", &[]);
    let s = summary.unwrap_or_else(|f| panic!("{}", f.message));
    assert_eq!(
        (s.api, s.bit_depth, s.pixel_format),
        ("cpu", 9, "yuv420p10le")
    );
    let header = written.iter().position(|&b| b == b'\n').unwrap() + 1;
    assert!(written.starts_with(b"YUV4MPEG2 W128 H96 "));
    let frames: Vec<u32> = written[header..]
        .chunks(b"FRAME\n".len() + 128 * 96 * 3)
        .map(|frame| {
            let samples = frame.strip_prefix(b"FRAME\n").unwrap();
            let halved: Vec<u8> = samples
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|&s| (u16::from_le_bytes(s) / 2).to_le_bytes())
                .collect();
            crc32(&halved)
        })
        .collect();
    assert_eq!(frames, crcs(&input.with_extension("crc")));
}

/// The H.264 stream `path`, its sequence parameter sets saying `profile`, their other fields as
/// they were.
fn said_to_be(path: &Path, profile: u8) -> Vec<Vec<u8>> {
    let data = std::fs::read(path).unwrap();
    let mut units: Vec<Vec<u8>> = annex_b(&data).into_iter().map(<[u8]>::to_vec).collect();
    for unit in units.iter_mut().filter(|u| u[0] & 0x1F == 7) {
        unit[1] = profile;
    }
    units
}

/// `units` as an Annex B byte stream.
fn joined(units: &[Vec<u8>]) -> Vec<u8> {
    units
        .iter()
        .flat_map(|u| [&[0, 0, 1], &u[..]].concat())
        .collect()
}

/// Why the GPU interfaces' H.264 reader, which needs no GPU, refuses `units`; none if it takes
/// them.
fn refused_by_gpus(units: &[Vec<u8>]) -> Option<String> {
    let mut stream = pieria_gpu::decode::Stream::new(&Limits::default());
    let mut steps = Vec::new();
    let refused = units.iter().find_map(|u| stream.push(u, &mut steps).err());
    refused.map(|e| e.to_string())
}

#[test]
fn what_asks_for_a_gpu_still_refuses_ten_bits() {
    let eight = crates().join("pieria-h264/tests/files/cavlc-high.h264");
    let ten = stream("ten-cavlc");
    // Every GPU's reader refuses the profile, and so says why, with a GPU or without.
    let why = refused_by_gpus(&said_to_be(&ten, 110)).unwrap();
    assert!(why.contains("H.264 profile 110"), "{why}");
    assert_eq!(refused_by_gpus(&said_to_be(&eight, 100)), None);
    // An interface or device named, or processing, which only a GPU does: where that takes 8
    // bits here, 10 are refused for the profile, and elsewhere for that or, as 8, for what is
    // missing, whichever is found first.
    for asked in [
        ["--api", "vulkan"],
        ["--api", "vaapi"],
        ["--api", "nvdec"],
        ["--device", "0"],
        ["--scale", "64x48"],
    ] {
        let failure = run(&ten, "yuv", &asked).0.unwrap_err();
        assert_eq!(failure.code, 4, "{asked:?}");
        let alike = match run(&eight, "yuv", &asked).0 {
            Ok(_) => false,
            Err(eight) => failure.message == eight.message,
        };
        let said = failure.message.contains("H.264 profile 110");
        assert!(said || alike, "{asked:?}: {}", failure.message);
    }
}

#[test]
fn eight_bits_said_to_be_of_a_deeper_profile_go_to_the_processor() {
    // No GPU's reader takes the profiles above High, whatever the samples are.
    let eight = crates().join("pieria-h264/tests/files/cavlc-high.h264");
    let want = crcs(&eight.with_extension("crc"));
    for (profile, alone) in [(100, false), (110, true), (122, true)] {
        let units = said_to_be(&eight, profile);
        assert_eq!(refused_by_gpus(&units).is_some(), alone, "{profile}");
        let mut none = || Ok(None);
        let sps = units.iter().find(|u| u[0] & 0x1F == 7).cloned();
        let deep = Ahead::new(sps, &mut none).deep(&Limits::default());
        assert!(deep.is_ok_and(|d| d == alone), "{profile}: from the stream");
        let bytes = joined(&units);
        let mkv = saved(
            &format!("said-{profile}.mkv"),
            &h264_matroska(&bytes, [128, 96]),
        );
        let file = std::fs::File::open(&*mkv).unwrap();
        let report = pieria_probe::probe(&file, &Limits::default()).unwrap();
        let video = report.streams.iter().find_map(|s| match &s.details {
            Details::Video(v) => Some(v),
            _ => None,
        });
        assert_eq!(probed(video.unwrap()), alone, "{profile}: from the probe");
        if alone {
            let (summary, written) = run(Path::new(&*mkv), "yuv", &[]);
            let s = summary.unwrap_or_else(|f| panic!("{}", f.message));
            let is = (s.api, s.profile_idc, s.bit_depth, s.pixel_format);
            assert_eq!(is, ("cpu", profile, 8, "nv12"));
            let frames: Vec<u32> = written.chunks(128 * 96 * 3 / 2).map(crc32).collect();
            assert_eq!(frames, want, "{profile}");
        }
    }
}

#[test]
fn reads_ahead_no_further_than_the_first_sequence_and_keeps_every_unit() {
    let limits = Limits::default();
    let units = |path: &Path| -> Vec<Vec<u8>> {
        let data = std::fs::read(path).unwrap();
        annex_b(&data).into_iter().map(<[u8]>::to_vec).collect()
    };
    let ten = units(&stream("ten-cavlc"));
    let eight = units(&crates().join("pieria-h264/tests/files/cavlc-main.h264"));
    // Slices from before a cut, a set that doesn't read, then the stream.
    let slices = ten.iter().filter(|u| u[0] & 0x1F == 1).take(3).cloned();
    let cut: Vec<Vec<u8>> = slices.chain([vec![0x67]]).chain(ten.clone()).collect();
    let both: Vec<Vec<u8>> = eight.iter().chain(&ten).cloned().collect();
    for (stream, deep, ahead) in [(&ten, true, 1), (&cut, true, 5), (&both, false, 1)] {
        let mut rest = stream.iter().skip(1).cloned();
        let read = std::cell::Cell::new(1);
        let mut next = || {
            read.set(read.get() + 1);
            Ok(rest.next())
        };
        let mut units = Ahead::new(stream.first().cloned(), &mut next);
        assert!(units.deep(&limits).is_ok_and(|d| d == deep));
        assert_eq!(read.get(), ahead);
        let mut got = Vec::new();
        while let Ok(Some(unit)) = units.next_unit() {
            got.push(unit);
        }
        assert_eq!(&got, stream);
    }
}

#[test]
fn a_stream_with_no_sequence_is_read_ahead_only_so_far() {
    let limits = Limits::default();
    let mut none = || Ok(None);
    let mut empty = Ahead::new(None, &mut none);
    assert!(empty.deep(&limits).is_ok_and(|d| !d));
    assert!(empty.next_unit().is_ok_and(|u| u.is_none()));
    // Endless slices: some of what may be held, and no more.
    let mut read = 0;
    let mut endless = || {
        read += 1;
        Ok(Some(vec![0x41; 1 << 20]))
    };
    let mut units = Ahead::new(Some(vec![0x41]), &mut endless);
    assert!(units.deep(&limits).is_ok_and(|d| !d));
    assert_eq!(read, 16);
}
