use pieria_probe::Container;

use super::encoders::{MOST_PICTURES, VideoCodec};
use super::*;
use crate::cut::Cut;

mod asf;
mod av1;
mod avi_audio;
mod edits;
mod fallback;
mod hevc;
mod hosted;
pub(super) mod lost_audio;
mod mpeg2;
mod mpeg4;
mod processor;
pub(super) mod program_streams;
mod recordings;
#[cfg(feature = "dolby-vision-5")]
mod reshaped;
mod sources;
mod ten_bits;
mod undecoded;
mod vp8;
mod vp9;

#[test]
fn widths_follow_ffmpegs_scale_to_a_height() {
    // As ffmpeg's `scale=-2:H` gave them (ffmpeg 8, observed).
    for (w, h, to, want) in [
        (1920, 1080, 720, 1280),
        (1920, 1080, 480, 854),
        (1920, 800, 720, 1728),
        (1440, 1080, 480, 640),
        (1918, 1080, 720, 1278),
        (1918, 1080, 480, 852),
        (1000, 562, 720, 1282),
        (1280, 534, 720, 1726),
        (1280, 534, 480, 1150),
        (720, 576, 720, 900),
    ] {
        assert_eq!(even_width(w, h, to), want, "{w}x{h} to {to}");
    }
}

#[test]
fn a_call_takes_the_longest_segment_with_two_to_spare() {
    let s = 1_000_000_000;
    assert_eq!(gop(&[0, 6 * s, 12 * s], 0, [24_000, 1001]), 145);
    assert_eq!(gop(&[0, 6 * s, 20 * s], 1, [25, 1]), 352);
    // One segment: six seconds' worth.
    assert_eq!(gop(&[0], 0, [30, 1]), 182);
    // A very long segment is encoded twenty seconds at a time.
    assert_eq!(gop(&[0, 100_000 * s], 0, [60, 1]), 1202);
    assert_eq!(gop(&[0, 100_000 * s], 0, [10_000, 1]), MOST_PICTURES);
}

#[test]
fn an_av1_call_takes_at_most_128_pictures() {
    let parse = |text: &str| {
        let args: Vec<OsString> = text.split_whitespace().map(OsString::from).collect();
        options::options(&args).unwrap()
    };
    // Six-second segments at 30 fps: 182 pictures a call, but 128 for AV1.
    let hls = "in.mkv out --video 0 --starts 0,6000000000,12000000000 --codec";
    assert_eq!(plan(&parse(&format!("{hls} h265")), [30, 1]).gop, 182);
    assert_eq!(
        plan(&parse(&format!("{hls} av1 --encoder vulkan")), [30, 1]).gop,
        128
    );
    let whole = "in.mkv out.mp4 --video 0 --format mp4 --codec av1 --encoder vulkan";
    assert_eq!(plan(&parse(whole), [30, 1]).gop, 128);
    assert_eq!(
        plan(&parse(&format!("{hls} av1 --encoder vulkan")), [10, 1]).gop,
        62
    );
}

#[test]
fn the_encoders_frame_rate_falls_back_to_24() {
    assert_eq!(frame_rate(Some((24_000, 1001))), [24_000, 1001]);
    assert_eq!(frame_rate(None), [24, 1]);
    assert_eq!(frame_rate(Some((0, 1))), [24, 1]);
    assert_eq!(frame_rate(Some((1 << 40, 1))), [24, 1]);
}

#[test]
fn the_depth_follows_the_codec_and_tone_mapping() {
    let mut o = options::options(
        &[
            "in.mkv", "out", "--video", "0", "--starts", "0", "--codec", "h265",
        ]
        .map(OsString::from),
    )
    .unwrap();
    assert_eq!(target_depth(&o, 10), 10);
    assert_eq!(target_depth(&o, 8), 8);
    o.processing.tonemap = Some(203);
    assert_eq!(target_depth(&o, 10), 8);
    o.depth = Some(10);
    assert_eq!(target_depth(&o, 8), 10);
    o.encoder.codec = VideoCodec::H264;
    o.depth = None;
    assert_eq!(target_depth(&o, 10), 8);
    o.encoder.codec = VideoCodec::Av1;
    assert_eq!(target_depth(&o, 10), 8, "tone-mapped");
    o.processing.tonemap = None;
    assert_eq!(target_depth(&o, 10), 10);
    assert_eq!(target_depth(&o, 8), 8);
}

#[test]
fn a_pictures_depth_follows_its_bytes() {
    let nv12 = vec![0u8; 6 * 4 * 3 / 2];
    let p010 = vec![0u8; 6 * 4 * 3];
    let frame = |data: &[u8]| {
        depth_of(&pieria_gpu::decode::Frame {
            size: [6, 4],
            data,
            order: 0,
            tag: None,
        })
    };
    assert_eq!(frame(&nv12), 8);
    assert_eq!(frame(&p010), 10);
}

#[test]
fn the_containers_colour_follows_the_processing() {
    let pq = pieria_probe::Colour {
        primaries: 9,
        transfer: 16,
        matrix: 9,
        full_range: Some(false),
    };
    let mut wanted = crate::gpu_decode::process::Wanted::default();
    assert_eq!(colour(Some(&pq), &wanted), Some(([9, 16, 9], false)));
    wanted.tonemap = Some(203);
    assert_eq!(colour(Some(&pq), &wanted), Some(([1, 1, 1], false)));
    assert_eq!(colour(None, &wanted), Some(([1, 1, 1], false)));
    wanted.tonemap = None;
    wanted.matrix = Some(pieria_gpu::picture::Matrix::Bt709);
    assert_eq!(colour(Some(&pq), &wanted), Some(([9, 16, 1], false)));
    let unsaid = pieria_probe::Colour {
        primaries: 2,
        transfer: 2,
        matrix: 2,
        full_range: None,
    };
    assert_eq!(
        colour(
            Some(&unsaid),
            &crate::gpu_decode::process::Wanted::default()
        ),
        None
    );
}

#[test]
fn takes_vp9_to_its_decoder_at_the_depth_its_headers_give() {
    let limits = Limits::default();
    for (name, bits) in [
        ("vp9-altref-256x144.webm", 8),
        ("vp9-altref-256x144.mp4", 8),
        ("vp9-pq-256x144.webm", 10),
        ("vp9-twelve-bit.webm", 12),
        ("vp9-four-four-four.webm", 8),
    ] {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name);
        let source = open(&path.into_os_string()).unwrap();
        let report = pieria_probe::probe(&source, &limits).unwrap();
        let (stream, codec) = video_stream(&report, 0).unwrap();
        assert_eq!(stream.codec, pieria_probe::Codec::Vp9);
        assert_eq!(codec, Codec::Vp9);
        let Details::Video(details) = &stream.details else {
            panic!("{name}: not video");
        };
        // The probe reads VP9's first frame for its depth, as the transcode's own scan does.
        assert_eq!(details.bit_depth, Some(bits), "{name}");
        let read = match report.container {
            Container::Mp4 => Read::Mp4(pieria_mp4::read(&source, &limits).unwrap()),
            _ => Read::Matroska(pieria_mkv::read(&source, &limits).unwrap()),
        };
        let tracks = Tracks {
            video: stream.id,
            audio: None,
            reorder_frames: 0,
            frame_rate: (24, 1),
            audio_samples: None,
        };
        let file = read.file();
        let depth = source_depth((&source, &file), (&tracks, None), (codec, details));
        assert_eq!(depth.unwrap(), Some(bits), "{name}");
    }
}

#[test]
fn vp9_the_gpu_path_doesnt_take_is_refused_with_status_4() {
    // The decoders' own front end refuses 4:4:4 (profile 1) and 12 bits as their first frame
    // comes, before anything reaches a driver.
    let limits = Limits::default();
    for name in ["vp9-four-four-four.webm", "vp9-twelve-bit.webm"] {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name);
        let source = open(&path.into_os_string()).unwrap();
        let mkv = pieria_mkv::read(&source, &limits).unwrap();
        let mut front = pieria_gpu::decode::vp9::Stream::new(&limits);
        let mut refused = None;
        pieria_mkv::each_frame(&source, &mkv, &[1], None, &limits, |f| {
            let mut steps = Vec::new();
            refused = front.push(&f.data, &mut steps).err();
            Ok(if refused.is_some() {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            })
        })
        .unwrap();
        let failure = crate::gpu_decode::failure(refused.unwrap());
        assert_eq!(failure.code, 4, "{name}: {}", failure.message);
    }
}

/// The audio's start and the video's first picture, in nanoseconds on the file's timeline, as
/// the transcode times them, for the committed test file `name`.
fn starts_of(name: &str) -> (i64, i64) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let args: Vec<OsString> = [
        path.as_os_str(),
        "out".as_ref(),
        "--video".as_ref(),
        "0".as_ref(),
    ]
    .into_iter()
    .chain(["--starts", "0", "--codec", "h264", "--audio", "1"].map(std::ffi::OsStr::new))
    .map(OsString::from)
    .collect();
    let o = options::options(&args).unwrap();
    let limits = Limits::default();
    let source = open(&o.file).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let read = match report.container {
        Container::Matroska => Read::Matroska(pieria_mkv::read(&source, &limits).unwrap()),
        _ => Read::Mp4(pieria_mp4::read(&source, &limits).unwrap()),
    };
    let file = read.file();
    let audio = audio_zero(&source, &file, &report, &o).unwrap();
    let tracks = Tracks {
        video: report.streams[0].id,
        audio: None,
        reorder_frames: 0,
        frame_rate: (24, 1),
        audio_samples: None,
    };
    let (clock, _) = pieria_remux::clocks(&file, &tracks).unwrap();
    let mut first = i64::MAX;
    pieria_remux::each_packet(&source, &file, &tracks, None, &limits, |p| {
        first = first.min(p.pts);
        Ok(std::ops::ControlFlow::Continue(()))
    })
    .unwrap();
    let video =
        i64::try_from(i128::from(first) * 1_000_000_000 / i128::from(clock.timescale)).unwrap();
    (audio, video)
}

#[test]
fn audio_that_starts_late_keeps_its_place_against_the_video() {
    // ffprobe gives these files' audio a start of 0.078667 s (MP4: an empty edit, then the
    // audio from its first sample) and 0.079 s (Matroska: its first block), the video 0.
    let (audio, video) = starts_of("av-late-audio-176x144.mp4");
    assert_eq!(video, 0);
    assert!(
        (audio - 78_666_667).abs() < 1_000,
        "MP4 audio at {audio} ns"
    );
    let (audio, video) = starts_of("av-late-audio-176x144.mkv");
    assert_eq!((audio, video), (79_000_000, 0));
}

#[test]
fn empty_edits_count_until_the_first_that_shows_media() {
    let edit = |duration, media_time| pieria_mp4::Edit {
        duration,
        media_time,
        rate: 0x10000,
    };
    let edits = [
        edit(3776, None),
        edit(500, None),
        edit(44_032, Some(0)),
        edit(9, None),
    ];
    assert_eq!(
        empty_edits_ns(&edits, 48_000),
        4276 * 1_000_000_000 / 48_000
    );
    assert_eq!(empty_edits_ns(&[edit(100, Some(1024))], 48_000), 0);
    assert_eq!(empty_edits_ns(&[], 0), 0);
}

#[test]
fn vaapi_decoding_is_refused_up_front_where_the_depth_changes() {
    // An 8-bit source asked for H.265 at 10 bits: the depth changes, which needs processing,
    // which only Vulkan Video's decoders do. Refused before any GPU is opened.
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files/h264-pyramid-176x144.mkv");
    let out = std::env::temp_dir().join(format!(
        "pieria-transcode-vaapi-depth-{}",
        std::process::id()
    ));
    let args: Vec<OsString> = [path.as_os_str(), out.as_os_str()]
        .into_iter()
        .map(OsString::from)
        .chain(
            [
                "--video", "0", "--starts", "0", "--codec", "h265", "--qp", "30", "--depth", "10",
            ]
            .into_iter()
            .chain(["--api", "vaapi"])
            .map(OsString::from),
        )
        .collect();
    let o = options::options(&args).unwrap();
    let refused = transcode(&o).unwrap_err();
    assert_eq!(refused.code, 2, "{}", refused.message);
    let _ = std::fs::remove_dir_all(out);
}

/// What `transcode`'s decoding of `path` through `--api cpu` did: each picture handed on, as its
/// time on the file's timeline and its CRC-32, and the device it says decoded; and how it
/// ended, the pictures put out or the exit status and message.
type OnProcessor = (
    Vec<(i64, u32)>,
    Vec<placement::DecodedOn>,
    Result<u64, (u8, String)>,
);

/// Decodes `path` as `transcode` does, through `--api cpu`.
fn decoded_on_the_processor(path: &std::path::Path) -> OnProcessor {
    decoded_from(path, None)
}

/// [`decoded_on_the_processor`], reading from where a run from a segment that starts at `at`
/// nanoseconds reads.
fn decoded_from(path: &std::path::Path, at: Option<i64>) -> OnProcessor {
    decoded_seeing(path, at, None)
}

/// [`decoded_from`], telling `seen` each picture's shape in the source.
fn decoded_seeing(
    path: &std::path::Path,
    at: Option<i64>,
    seen: Option<&dyn Fn(Option<shapes::Shape>)>,
) -> OnProcessor {
    use crate::gpu_decode::container::tests::crc32;
    let mut got = Vec::new();
    let mut out = |f: &pieria_gpu::decode::Frame<'_>, ns| got.push((ns, crc32(f.data)));
    let (told, ended) = decoded_through(Api::Cpu, (path, at), seen, &mut out);
    (got, told, ended)
}

/// What decoded, and the pictures put out or the exit status and message.
type Ended = (Vec<placement::DecodedOn>, Result<u64, (u8, String)>);

/// Decodes `path` as `transcode` does through `api`, reading from where a run from a segment that
/// starts at `at` reads, and hands each picture to `out` with its time.
pub(super) fn decoded_through(
    api: Api,
    from: (&std::path::Path, Option<i64>),
    seen: Option<&dyn Fn(Option<shapes::Shape>)>,
    out: &mut dyn FnMut(&pieria_gpu::decode::Frame<'_>, i64),
) -> Ended {
    decoded_to(None, api, from, seen, out)
}

/// [`decoded_through`], a file cut short decoded as far as it goes where `cut` is there to note it.
fn decoded_to(
    cut: Option<&Cut>,
    api: Api,
    (path, at): (&std::path::Path, Option<i64>),
    seen: Option<&dyn Fn(Option<shapes::Shape>)>,
    out: &mut dyn FnMut(&pieria_gpu::decode::Frame<'_>, i64),
) -> Ended {
    use crate::gpu_decode::run::Stopped;
    let limits = Limits::default();
    let source = std::fs::File::open(path).unwrap();
    let report = pieria_probe::probe(&source, &limits).unwrap();
    let read = Read::open(&source, &report.container, &limits).unwrap();
    let file = read.file();
    let (stream, codec) = video_stream(&report, 0).unwrap();
    let Details::Video(details) = &stream.details else {
        panic!("{}: no video", path.display())
    };
    let tracks = Tracks {
        video: stream.id,
        audio: None,
        reorder_frames: details.reorder_frames.unwrap_or(0),
        frame_rate: details.frame_rate.unwrap_or((1, 1)),
        audio_samples: None,
    };
    let input = video::Input {
        source: &source,
        file: &file,
        stream,
        codec,
        tracks,
        start: at.and_then(|at| {
            let args = format!(
                "in out --video 0 --starts {},{at} --from 1 --codec h264",
                i64::MIN / 1024
            );
            let args: Vec<OsString> = args.split(' ').map(OsString::from).collect();
            let o = options::options(&args).unwrap();
            start(&source, &file, (stream, codec, &tracks), &o)
                .unwrap()
                .map(|s| s.0)
        }),
    };
    let wanted = crate::gpu_decode::process::Wanted::default();
    let processing = video::Processing {
        wanted: &wanted,
        script: None,
        seen,
    };
    let mut told = Vec::new();
    let threads = Some(pieria_core::Threads::new(2));
    let run = |d: &mut Decoder<'_>| {
        let mut out = |f: &pieria_gpu::decode::Frame<'_>, ns| {
            out(f, ns);
            Ok(())
        };
        let mut on_device = |on| told.push(on);
        video::decode_to(cut, &input, d, &processing, (&mut out, &mut on_device))
            .map_err(Stopped::from)
    };
    let decoded = match (codec, api) {
        (Codec::Mpeg2, Api::Vaapi) => vaapi::with_decoder((codec, None), &limits, run),
        _ => with_decoder((api, codec, None), (threads, &limits), run),
    };
    let ended = decoded.map_err(|s| (s.failure.code, s.failure.message));
    (told, ended)
}

#[test]
fn decodes_h264_on_the_processor_as_ffmpeg_does_at_the_files_times() {
    use crate::gpu_decode::container::tests::crcs;
    let files = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let want = crcs(&files.join("h264-pyramid-176x144.crc"));
    for name in ["h264-pyramid-176x144.mkv", "h264-pyramid-176x144.mp4"] {
        let (got, told, ended) = decoded_on_the_processor(&files.join(name));
        assert_eq!(ended, Ok(got.len() as u64), "{name}");
        let (times, frames): (Vec<i64>, Vec<u32>) = got.into_iter().unzip();
        assert_eq!(frames, want, "{name}");
        for (n, pair) in times.windows(2).enumerate() {
            let step = pair[1] - pair[0];
            assert!(
                (step - 41_666_667).abs() <= 1_000_000,
                "{name}: {n}: {step}"
            );
        }
        let processor = placement::DecodedOn {
            api: "cpu",
            name: "processor".to_owned(),
            index: None,
        };
        assert_eq!(told, [processor], "{name}");
    }
    // The whole run: encoded where a GPU encodes, else refused with status 4 for want of one,
    // said so, before decoding starts or anything is written.
    let out = std::env::temp_dir().join(format!("pieria-transcode-cpu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let args: Vec<OsString> = [files.join("h264-pyramid-176x144.mkv"), out.clone()]
        .into_iter()
        .map(OsString::from)
        .chain(
            [
                "--video", "0", "--starts", "0", "--codec", "h264", "--api", "cpu",
            ]
            .into_iter()
            .map(OsString::from),
        )
        .collect();
    let o = options::options(&args).unwrap();
    match transcode(&o) {
        Ok(summary) => assert_eq!(summary.decode_api, "cpu"),
        Err(f) => {
            let refused = (f.code, f.message.as_str());
            assert_eq!(refused, (4, placement::NO_GPU_ENCODER));
            assert!(!out.exists(), "written before refusing");
        }
    }
    let _ = std::fs::remove_dir_all(out);
}

#[test]
fn stops_with_status_4_after_the_pictures_before_a_refused_picture() {
    use crate::testing::h264::{h264_matroska, refused_part_way};
    use crate::testing::saved;
    // The pictures before the High 4:4:4 picture are handed on, then decoding stops with status 4
    // without saying the stream ended: as for a GPU's refusal part way, the encoder writes only
    // the segments already whole, and the list isn't ended.
    let mkv = saved(
        "part-way.mkv",
        &h264_matroska(&refused_part_way(), [122, 92]),
    );
    let (got, _, ended) = decoded_on_the_processor(std::path::Path::new(&*mkv));
    let (code, message) = ended.unwrap_err();
    assert_eq!(code, 4);
    assert!(message.contains("High 4:4:4"), "{message}");
    assert!(!got.is_empty() && got.len() < 18, "{} pictures", got.len());
}

#[test]
fn reads_no_more_than_16_packets_for_vp9s_depth() {
    // Packets that don't read as VP9 and flag no keyframe: the scan stops after 16.
    let mut scan = setup::DepthScan::default();
    let taken = (0..1000)
        .take_while(|_| scan.take(&[0xFF; 8], false).is_continue())
        .count();
    assert_eq!((taken, scan.depth), (15, None));
    // A packet flagged as a keyframe ends it at once.
    let mut scan = setup::DepthScan::default();
    assert!(scan.take(&[0xFF; 8], true).is_break());
}

#[test]
fn audio_the_output_cant_carry_is_refused_before_anything_is_written() {
    let file = |name: &str| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        root.join("../pieria-remux/tests/files").join(name)
    };
    let out = std::env::temp_dir().join(format!("pieria-refused-audio-{}", std::process::id()));
    for (source, flags) in [
        // MPEG-TS has no FLAC or ALAC.
        ("h264-lead.mkv", "--audio 1 --audio-codec flac"),
        ("h264-lead.mkv", "--audio 1 --audio-codec alac"),
    ] {
        let text = format!("--video 0 --starts 0 --codec h264 {flags}");
        let mut args = vec![file(source).into_os_string(), out.clone().into_os_string()];
        args.extend(text.split_whitespace().map(OsString::from));
        let o = options::options(&args).unwrap();
        let refused = transcode(&o).unwrap_err();
        assert_eq!(refused.code, 4, "{source}: {}", refused.message);
        assert!(refused.message.contains("MPEG-TS"), "{}", refused.message);
        assert!(!out.exists());
    }
}
