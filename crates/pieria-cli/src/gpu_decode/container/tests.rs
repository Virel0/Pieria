//! Video read from Matroska, WebM and MP4 files against the same video read as its elementary
//! stream (`tests/files/make.sh` makes both), and the pictures' times as a decoder puts the
//! pictures out, with `pieria-gpu`'s stream readers standing in for the GPU.

use std::path::PathBuf;

use pieria_gpu::decode::Step;
use pieria_headers::nal::annex_b;

use super::*;
use crate::testing::{Built, Saved, VideoTrack, crates, saved, write};

mod burn;
mod drops;
mod gpu;
mod place;

fn file(name: &str) -> OsString {
    crates()
        .join("pieria-cli/tests/files")
        .join(name)
        .into_os_string()
}

fn gpu_file(name: &str) -> PathBuf {
    crates().join("pieria-gpu/tests/files").join(name)
}

/// Every unit `name`'s first video stream hands the decoder, the configuration's first.
fn units(name: &OsString) -> Vec<Vec<u8>> {
    let limits = Limits::default();
    let chosen = choose(name, None, &limits).unwrap().unwrap();
    read(name, &chosen, &limits, false, |next, presented| {
        assert!(presented.is_none(), "times are kept only when asked for");
        let mut all = Vec::new();
        while let Some(unit) = next().unwrap() {
            all.push(unit);
        }
        all
    })
    .unwrap()
}

/// The units that make pictures: H.264's and H.265's slices, AV1's frames, frame headers and
/// tile groups, with their headers.
fn coded(codec: Codec, units: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for unit in units {
        match codec {
            Codec::H264 if matches!(unit[0] & 0x1F, 1..=5) => out.push(unit.clone()),
            Codec::H265 if (unit[0] >> 1) & 0x3F < 32 => out.push(unit.clone()),
            Codec::Av1 => out.extend(
                pieria_headers::av1::obus(unit)
                    .unwrap()
                    .iter()
                    .filter(|o| matches!(o.obu_type, 3 | 4 | 6))
                    .map(|o| unit[o.offset..o.payload_offset + o.payload.len()].to_vec()),
            ),
            _ => {}
        }
    }
    out
}

/// The CRC-32 (IEEE 802.3) of `data`, as ffmpeg's `framehash` gives it.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// The CRCs ffmpeg's decoder gave the stream's pictures.
pub(crate) fn crcs(path: &std::path::Path) -> Vec<u32> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| u32::from_str_radix(l.trim_start_matches("0x"), 16).unwrap())
        .collect()
}

/// Each file, the elementary stream it holds, that stream's codec and the CRCs of its pictures.
pub(super) fn pairs() -> Vec<(OsString, PathBuf, Codec, PathBuf)> {
    let cli = |n: &str| crates().join("pieria-cli/tests/files").join(n);
    let mut out = Vec::new();
    for (stream, codec) in [
        ("h264-pyramid-176x144.h264", Codec::H264),
        ("hevc-open-gop-176x144.h265", Codec::H265),
    ] {
        let base = stream.rsplit_once('.').unwrap().0;
        for wrapper in ["mkv", "mp4"] {
            let crc = cli(&format!("{base}.crc"));
            out.push((file(&format!("{base}.{wrapper}")), cli(stream), codec, crc));
        }
    }
    for wrapper in ["webm", "mp4"] {
        let (obu, crc) = (
            gpu_file("av1-access-256x144.obu"),
            gpu_file("av1-access-256x144.crc"),
        );
        out.push((
            file(&format!("av1-access-256x144.{wrapper}")),
            obu,
            Codec::Av1,
            crc,
        ));
    }
    out
}

#[test]
fn hands_on_the_same_coded_pictures_as_the_elementary_stream() {
    for (name, stream, codec, _) in pairs() {
        let data = std::fs::read(&stream).unwrap();
        let theirs: Vec<Vec<u8>> = match codec {
            Codec::Av1 => pieria_headers::av1::temporal_units(&data, &Limits::default())
                .unwrap()
                .into_iter()
                .map(<[u8]>::to_vec)
                .collect(),
            _ => annex_b(&data).into_iter().map(<[u8]>::to_vec).collect(),
        };
        let ours = units(&name);
        let want = coded(codec, &theirs);
        assert!(want.len() >= 16, "{name:?}");
        assert_eq!(coded(codec, &ours), want, "{name:?}");
        assert_eq!(
            choose(&name, None, &Limits::default())
                .unwrap()
                .unwrap()
                .codec,
            codec
        );
    }
}

#[test]
fn hands_on_the_same_units_from_asf_as_from_matroska() {
    let asf = crates().join("pieria-asf/tests/files");
    let probe = crates().join("pieria-probe/tests/files");
    for (wmv, mkv, codec) in [
        (
            file("h264-pyramid-176x144.wmv"),
            file("h264-pyramid-176x144.mkv"),
            Codec::H264,
        ),
        (
            file("vp8-vorbis-96x64.wmv"),
            file("vp8-vorbis-96x64.webm"),
            Codec::Vp8,
        ),
        (
            asf.join("vc1-main.wmv").into(),
            probe.join("vc1-main.mkv").into(),
            Codec::Vc1,
        ),
        (
            asf.join("vc1-advanced.wmv").into(),
            probe.join("vc1-advanced.mkv").into(),
            Codec::Vc1,
        ),
    ] {
        let chosen = choose(&wmv, None, &Limits::default()).unwrap().unwrap();
        assert_eq!(chosen.codec, codec, "{wmv:?}");
        let (ours, theirs) = (units(&wmv), units(&mkv));
        assert!(ours.len() > 10 && ours == theirs, "{wmv:?}");
    }
    // Codecs nothing here decodes.
    for name in ["wmv1-mp3-ac3.wmv", "wmv2-wmav2.wmv", "msmpeg4-wmav1.wmv"] {
        let refused = choose(&asf.join(name).into(), None, &Limits::default()).unwrap_err();
        assert_eq!(refused.code, 4, "{name}");
    }
}

#[test]
fn chooses_the_video_stream_named_or_the_first() {
    let limits = Limits::default();
    let mkv = crates()
        .join("pieria-remux/tests/files/h264-bframes.mkv")
        .into_os_string();
    let chosen = choose(&mkv, None, &limits).unwrap().unwrap();
    assert_eq!((chosen.index, chosen.codec), (0, Codec::H264));
    assert_eq!(choose(&mkv, Some(0), &limits).unwrap(), Some(chosen));
    // Stream 1 is the audio; there is no stream 2.
    for wanted in [1, 2] {
        assert_eq!(choose(&mkv, Some(wanted), &limits).unwrap_err().code, 4);
    }
    // Elementary streams, and a file that can't be opened, are read as before.
    for other in [
        gpu_file("high-176x144.h264").into_os_string(),
        gpu_file("av1-access-256x144.obu").into_os_string(),
        OsString::from("no-such-file.h264"),
    ] {
        assert_eq!(choose(&other, None, &limits).unwrap(), None, "{other:?}");
    }
    assert!(is_container(&[0, 0, 0, 0x20, b'f', b't', b'y', b'p']));
    assert!(!is_container(&[0, 0, 0, 1, 0x67, 0x64, 0, 0x0B]));
    // VP9 and VP8 are chosen; Theora, which nothing here decodes, isn't.
    let vp9 = with_video("V_VP9", Vec::new(), vec![(0, vec![0; 8])]);
    assert_eq!(
        choose(&vp9, None, &limits).unwrap().unwrap().codec,
        Codec::Vp9
    );
    let vp8 = with_video("V_VP8", Vec::new(), vec![(0, vec![0; 8])]);
    assert_eq!(
        choose(&vp8, None, &limits).unwrap().unwrap().codec,
        Codec::Vp8
    );
    let theora = with_video("V_THEORA", Vec::new(), vec![(0, vec![0; 8])]);
    assert_eq!(choose(&theora, None, &limits).unwrap_err().code, 4);
}

/// A Matroska file holding one video track of `codec_id`, its CodecPrivate `private` and
/// `frames` (time in milliseconds, data) in that order.
pub(crate) fn with_video(
    codec_id: &'static str,
    private: Vec<u8>,
    frames: Vec<(i64, Vec<u8>)>,
) -> Saved {
    let built = Built {
        videos: vec![VideoTrack {
            codec_id,
            private,
            frames,
        }],
        ..Built::default()
    };
    saved("video.mkv", &write(&built))
}

/// A frame as stored: its time in milliseconds, its data, and whether it's a keyframe.
pub(crate) type Stored = (i64, Vec<u8>, bool);

/// `name`'s video track: its CodecPrivate and frames, as stored.
pub(crate) fn frames(name: &OsString) -> (Vec<u8>, Vec<Stored>) {
    let source = std::fs::File::open(name).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let mut out = Vec::new();
    pieria_mkv::each_frame(&source, &mkv, &[1], None, &limits, |f| {
        out.push((f.timestamp, f.data, f.keyframe));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (mkv.tracks[0].codec_private.clone(), out)
}

/// The tags of the pictures `steps` put out.
fn tags<J>(steps: &[Step<J>]) -> Vec<Option<u64>> {
    steps
        .iter()
        .filter_map(|s| match s {
            Step::Output { tag, .. } => Some(*tag),
            _ => None,
        })
        .collect()
}

/// Hands every unit `next` reads to `$stream`, a `pieria-gpu` stream reader, each tagged with
/// the number of its frame as `$presented` gives it, as `gpu-decode` tags them, then ends the
/// stream where it has an end, calling `$out` with the tags of the pictures each step puts out.
macro_rules! drive {
    ($stream:expr, $next:expr, $presented:expr, $out:expr $(, $finish:ident)?) => {{
        let (mut stream, mut steps) = ($stream, Vec::new());
        while let Some(unit) = $next().unwrap() {
            stream.set_tag($presented.borrow().current());
            stream.push(&unit, &mut steps).unwrap();
            $out(tags(&steps));
            steps.clear();
        }
        $(
            stream.$finish(&mut steps);
            $out(tags(&steps));
        )?
    }};
}

/// The times, in nanoseconds, of the pictures a decoder of `name`'s first video stream puts
/// out, asked for as each comes out, as burning in asks; then how many frames read gave no
/// picture.
pub(super) fn output_times(name: &OsString) -> (Vec<i64>, usize) {
    try_output_times(name).unwrap()
}

/// As [`output_times`], or the first picture whose time is refused.
pub(super) fn try_output_times(name: &OsString) -> Result<(Vec<i64>, usize), DecodeError> {
    let limits = Limits::default();
    let chosen = choose(name, None, &limits).unwrap().unwrap();
    read(name, &chosen, &limits, true, |next, presented| {
        let presented = presented.unwrap();
        let mut times = Vec::new();
        let mut refused = None;
        let mut out = |tags: Vec<Option<u64>>| {
            for tag in tags {
                match presented.borrow_mut().of(tag) {
                    Ok(t) => times.push(t),
                    Err(e) => refused = refused.take().or(Some(e)),
                }
            }
        };
        let p = &presented;
        match chosen.codec {
            Codec::H264 => drive!(
                pieria_gpu::decode::Stream::new(&limits),
                next,
                p,
                out,
                finish
            ),
            Codec::H265 => drive!(
                pieria_gpu::decode::hevc::Stream::new(&limits),
                next,
                p,
                out,
                finish
            ),
            // AV1's stream reader puts each frame out as it reads it, and has no end.
            Codec::Av1 => drive!(pieria_gpu::decode::av1::Stream::new(&limits), next, p, out),
            Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8 => {
                unreachable!("no file here is chosen as any of them")
            }
            // No file timed here is VC-1; its last anchor would come out at the end.
            Codec::Vc1 => drive!(pieria_gpu::decode::vc1::Stream::new(&limits), next, p, out),
            // Each VP9 frame shown comes out as it is read.
            Codec::Vp9 => drive!(pieria_gpu::decode::vp9::Stream::new(&limits), next, p, out),
        }
        let unshown = presented.borrow().frames.iter().filter(|f| !f.1).count();
        refused.map_or(Ok((times, unshown)), Err)
    })
    .unwrap()
}

/// Whether `times` are `step` nanoseconds apart from 0, each within `within` nanoseconds:
/// Matroska's timestamps are rounded to the millisecond, so times from a first picture past 0
/// may be a millisecond out.
fn spaced(times: &[i64], step: f64, within: f64) -> bool {
    times
        .iter()
        .enumerate()
        .all(|(i, &t)| (t as f64 - i as f64 * step).abs() <= within)
}

#[test]
fn times_pictures_by_the_files_timestamps_as_they_come_out() {
    for (name, _, codec, crc) in pairs() {
        let (times, unshown) = output_times(&name);
        // As many pictures as ffmpeg's decoder put out, each frame read put out, in
        // presentation order from 0.
        assert_eq!(times.len(), crcs(&crc).len(), "{name:?}");
        assert_eq!(unshown, 0, "{name:?}");
        let step = match codec {
            Codec::Av1 => 40_000_000.0,
            _ => 1e9 / 24.0,
        };
        assert!(spaced(&times, step, 500_000.0), "{name:?}: {times:?}");
    }
}

#[test]
fn times_pictures_by_the_files_timestamps_not_the_streams_frame_rate() {
    // The H.265 stream (24 fps by its headers) stored at half speed, a picture every 83 ms,
    // starting 2 s in.
    let (private, stored) = frames(&file("hevc-open-gop-176x144.mkv"));
    let slow = stored
        .into_iter()
        .map(|(at, data, _)| (2_000 + 2 * at, data))
        .collect();
    let slow = with_video("V_MPEGH/ISO/HEVC", private, slow);
    let (times, unshown) = output_times(&slow);
    assert_eq!(times.len(), 24);
    assert_eq!(unshown, 0);
    assert!(spaced(&times, 2e9 / 24.0, 1_000_000.0), "{times:?}");
}

#[test]
fn times_a_cut_stream_from_its_first_picture_put_out() {
    // The H.265 stream from its second CRA picture on: the RASL pictures stored after it,
    // shown before it, refer to pictures before the cut, so a decoder leaves them out.
    let (private, stored) = frames(&file("hevc-open-gop-176x144.mkv"));
    let cra = stored.iter().skip(1).position(|f| f.2).unwrap() + 1;
    let cut: Vec<(i64, Vec<u8>)> = stored[cra..]
        .iter()
        .map(|(t, d, _)| (*t, d.clone()))
        .collect();
    let first = cut[0].0;
    let leading = cut.iter().filter(|(t, _)| *t < first).count();
    assert_eq!(leading, 3);
    let cut_len = cut.len();
    let cut = with_video("V_MPEGH/ISO/HEVC", private, cut);
    let (times, unshown) = output_times(&cut);
    assert_eq!(times.len(), cut_len - leading);
    assert_eq!(unshown, leading, "the RASL pictures make none");
    assert!(spaced(&times, 1e9 / 24.0, 1_000_000.0), "{times:?}");
}

#[test]
fn times_each_picture_by_the_frame_it_came_from() {
    let mut presented = Presented::new((1, 1_000));
    for pts in 0..MOST_HELD as i64 + 10 {
        assert_eq!(presented.read(pts), pts as u64);
    }
    assert_eq!(presented.current(), Some(MOST_HELD as u64 + 9));
    assert_eq!(presented.frames.len(), MOST_HELD);
    // The first ten frames' times are no longer held.
    assert!(presented.of(Some(9)).is_err());
    assert_eq!(
        presented.of(Some(12)).unwrap(),
        0,
        "the first picture is time zero"
    );
    assert_eq!(presented.of(Some(15)).unwrap(), 3_000_000);
    assert_eq!(presented.of(None).unwrap(), 3_000_000, "no frame: held");
    assert_eq!(
        presented.of(Some(10)).unwrap(),
        0,
        "before the first: held at 0"
    );
    assert_eq!(presented.of(Some(14)).unwrap(), 2_000_000);
    assert!(
        presented.of(Some(14)).is_err(),
        "a second picture of one frame"
    );
    assert!(presented.of(Some(5_000)).is_err(), "a frame not read");
}

#[test]
fn refuses_dolby_vision_profile_5() {
    // Pieria's profile 8.1 test file, its record's profile made 5 and its base layer's
    // compatibility 0, as profile 5's are.
    let mut data =
        std::fs::read(crates().join("pieria-remux/tests/files/dolby-vision-81.mp4")).unwrap();
    let at = data
        .windows(4)
        .position(|w| w == b"dvvC" || w == b"dvcC")
        .unwrap()
        + 4;
    let level = ((data[at + 2] & 1) << 5) | (data[at + 3] >> 3);
    data[at + 2] = (5 << 1) | (level >> 5);
    data[at + 4] &= 0x0F;
    let p5 = saved("p5.mp4", &data);
    let limits = Limits::default();
    let chosen = choose(&p5, None, &limits).unwrap().unwrap();
    let Details::Video(v) = &chosen.stream.details else {
        panic!("video");
    };
    assert_eq!(v.dolby_vision.as_ref().map(|d| d.profile), Some(5));
    let failure = read(&p5, &chosen, &limits, false, |_, _| ()).unwrap_err();
    assert_eq!(failure.code, 4);
    assert!(
        failure.message.contains("Dolby Vision"),
        "{}",
        failure.message
    );
    // Profile 8.1 itself reads.
    let p81 = crates()
        .join("pieria-remux/tests/files/dolby-vision-81.mp4")
        .into_os_string();
    let chosen = choose(&p81, None, &limits).unwrap().unwrap();
    assert!(read(&p81, &chosen, &limits, false, |_, _| ()).is_ok());
}

/// With `--dolby-vision 5`, the same profile 5 file's base layer is read for the pass, and
/// any other stream is left as it is.
#[cfg(feature = "dolby-vision-5")]
#[test]
fn reads_profile_5s_base_layer_for_the_pass() {
    use crate::gpu_decode::dovi::as_base_layer;
    let mut data =
        std::fs::read(crates().join("pieria-remux/tests/files/dolby-vision-81.mp4")).unwrap();
    let at = data
        .windows(4)
        .position(|w| w == b"dvvC" || w == b"dvcC")
        .unwrap()
        + 4;
    let level = ((data[at + 2] & 1) << 5) | (data[at + 3] >> 3);
    data[at + 2] = (5 << 1) | (level >> 5);
    data[at + 4] &= 0x0F;
    let p5 = saved("p5-base.mp4", &data);
    let limits = Limits::default();
    let chosen = choose(&p5, None, &limits).unwrap().unwrap();
    let base = as_base_layer(&chosen).unwrap();
    let units = read(&p5, &base, &limits, false, |next, _| {
        let mut n = 0;
        while next().unwrap().is_some() {
            n += 1;
        }
        n
    })
    .unwrap();
    assert!(units > 0);
    let p81 = crates()
        .join("pieria-remux/tests/files/dolby-vision-81.mp4")
        .into_os_string();
    let chosen = choose(&p81, None, &limits).unwrap().unwrap();
    assert_eq!(as_base_layer(&chosen), None);
}

#[test]
fn refuses_a_frame_whose_units_overrun_it() {
    let (private, mut stored) = frames(&file("h264-pyramid-176x144.mkv"));
    // The fourth frame's first length made to run past its end.
    stored[3].1[0] = 0x7F;
    let broken = stored.into_iter().map(|(t, d, _)| (t, d)).collect();
    let broken = with_video("V_MPEG4/ISO/AVC", private, broken);
    let limits = Limits::default();
    let chosen = choose(&broken, None, &limits).unwrap().unwrap();
    let read = read(&broken, &chosen, &limits, false, |next, _| {
        let mut count = 0;
        loop {
            match next() {
                Ok(Some(_)) => count += 1,
                Ok(None) => return Ok(count),
                Err(f) => return Err((count, f.code)),
            }
        }
    });
    let (count, code) = read.unwrap().unwrap_err();
    assert!(count >= 4, "the units before it were handed on");
    assert_eq!(code, 5);
}

#[test]
fn takes_the_video_stream_option_without_subtitles_for_a_file_only() {
    let out = std::env::temp_dir().join(format!("pieria-container-{}.yuv", std::process::id()));
    let args = |input: OsString| {
        vec![
            input,
            "-o".into(),
            out.clone().into_os_string(),
            "--video-stream".into(),
            "0".into(),
        ]
    };
    let o = crate::gpu_decode::options(&args(file("h264-pyramid-176x144.mkv"))).unwrap();
    assert_eq!(o.video_stream, Some(0));
    let stream = gpu_file("high-176x144.h264").into_os_string();
    let failure = crate::gpu_decode::run(&args(stream)).unwrap_err();
    assert_eq!(failure.code, 4);
    assert!(
        failure.message.contains("--video-stream"),
        "{}",
        failure.message
    );
    assert!(!out.exists(), "refused before any output");
}

#[test]
fn reads_nal_units_after_two_byte_lengths() {
    // The H.264 file's frames with each length rewritten in two bytes, the record saying so.
    let name = file("h264-pyramid-176x144.mkv");
    let (mut private, stored) = frames(&name);
    private[4] = (private[4] & !0x03) | 0x01;
    let short = stored
        .into_iter()
        .map(|(t, data, _)| {
            let mut out = Vec::new();
            for unit in pieria_headers::nal::length_prefixed(&data, 4).unwrap() {
                out.extend(u16::try_from(unit.len()).unwrap().to_be_bytes());
                out.extend(unit);
            }
            (t, out)
        })
        .collect();
    let short = with_video("V_MPEG4/ISO/AVC", private, short);
    assert_eq!(units(&short), units(&name));
}
