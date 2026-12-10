//! Reads the files `tests/files/make.sh` made with ffmpeg, and checks what Pieria finds against
//! what ffprobe reports for the same files: every packet's stream, time, size and keyframe flag.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;

use pieria_avi::{
    Avi, Format, Index, IndexKind, StreamKind, VideoCodec, each_chunk, read, read_index,
    video_codec,
};
use pieria_core::Limits;

fn bytes(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

fn open(name: &str) -> (Vec<u8>, Avi, Index) {
    let data = bytes(name);
    let avi = read(data.as_slice(), &Limits::default()).unwrap();
    let index = read_index(data.as_slice(), &avi, &Limits::default()).unwrap();
    (data, avi, index)
}

/// Every packet of the file as ffprobe lists them in expected.txt.
fn expected(name: &str) -> Vec<String> {
    let all = String::from_utf8(bytes("expected.txt")).unwrap();
    all.split("file ")
        .find_map(|part| part.strip_prefix(&format!("{name}\n")))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Every chunk Pieria reads from the file, as expected.txt lists packets.
fn packets(name: &str) -> Vec<String> {
    let (data, avi, index) = open(name);
    let all: Vec<usize> = (0..avi.streams.len()).collect();
    let mut out = Vec::new();
    each_chunk(
        data.as_slice(),
        &avi,
        &index,
        &all,
        0,
        &Limits::default(),
        |c| {
            let key = if c.keyframe { "K" } else { "-" };
            out.push(format!("{} {} {} {key}", c.stream, c.time, c.data.len()));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    out
}

/// The packets of each stream in order. ffmpeg hands out the streams' packets in the order of
/// their times, where Pieria keeps the file's order, so the two interleave streams differently.
fn by_stream(packets: Vec<String>) -> Vec<String> {
    let mut sorted = packets;
    sorted.sort_by_key(|p| p.split(' ').next().map(str::to_owned));
    sorted
}

#[test]
fn every_packet_matches_ffprobes_in_every_file() {
    for name in [
        "h264-mp3.avi",
        "h264-aac.avi",
        "mpeg4-ac3.avi",
        "mjpeg-pcm.avi",
        "dropped.avi",
        "h264-dropped.avi",
        "noindex.avi",
        "broken-index.avi",
        "absolute-index.avi",
        "truncated.avi",
    ] {
        assert_eq!(
            by_stream(packets(name)),
            by_stream(expected(name)),
            "{name}"
        );
    }
}

#[test]
fn a_pcm_chunk_ffmpeg_splits_holds_the_same_samples() {
    // ffmpeg hands a large PCM chunk out as packets of 128 frames; Pieria hands out the chunk.
    let sum = |packets: Vec<String>| -> (usize, u64) {
        let audio: Vec<Vec<u64>> = packets
            .iter()
            .filter(|p| p.starts_with("1 "))
            .map(|p| {
                p.split(' ')
                    .skip(1)
                    .take(2)
                    .map(|n| n.parse().unwrap())
                    .collect()
            })
            .collect();
        (audio.len(), audio.iter().map(|p| p[1]).sum())
    };
    assert_eq!(sum(packets("mjpeg-pcm-5.1.avi")), (1, 3840));
    assert_eq!(sum(expected("mjpeg-pcm-5.1.avi")), (3, 3840));
}

#[test]
fn indexes_come_from_idx1_or_a_walk_of_the_data() {
    for (name, kind) in [
        ("h264-mp3.avi", IndexKind::Idx1),
        ("absolute-index.avi", IndexKind::Idx1),
        ("noindex.avi", IndexKind::Scanned),
        ("broken-index.avi", IndexKind::Scanned),
        ("truncated.avi", IndexKind::Scanned),
    ] {
        assert_eq!(open(name).2.kind, kind, "{name}");
    }
}

#[test]
fn h264_and_mp3_streams_as_ffprobe_describes_them() {
    let (_, avi, _) = open("h264-mp3.avi");
    // ffprobe: codec_tag_string=H264, 64x48, r_frame_rate=25/1, nb_frames=12
    let v = &avi.streams[0];
    assert_eq!(v.kind, StreamKind::Video);
    let Format::Video(b) = &v.format else {
        panic!()
    };
    assert_eq!(video_codec(b.compression), VideoCodec::H264);
    assert_eq!((b.width, b.height), (64, 48));
    assert_eq!((v.rate / v.scale, v.length), (25, 12));
    let p = v.properties.unwrap();
    assert_eq!(p.frame_aspect_ratio, (4, 3));
    // ffprobe: codec_tag=0x0055, 44100 Hz, mono, time_base=32/1225
    let a = &avi.streams[1];
    let Format::Audio(w) = &a.format else {
        panic!()
    };
    assert_eq!(
        (w.format_tag, w.samples_per_sec, w.channels),
        (0x55, 44_100, 1)
    );
    assert_eq!((a.scale, a.rate, a.sample_size), (32, 1225, 0));
    assert_eq!(avi.total_frames, None);
}

#[test]
fn aac_carries_its_config_and_six_channel_pcm_its_mask() {
    let (_, avi, _) = open("h264-aac.avi");
    // ffprobe: r_frame_rate=30000/1001; aac extradata_size=5
    assert_eq!((avi.streams[0].scale, avi.streams[0].rate), (1001, 30_000));
    let Format::Audio(w) = &avi.streams[1].format else {
        panic!()
    };
    assert_eq!((w.format_tag, w.extra.len()), (0xFF, 5));
    let (_, avi, _) = open("mjpeg-pcm-5.1.avi");
    // ffprobe: pcm_s16le, channel_layout=5.1, bits_per_sample=16
    let Format::Audio(w) = &avi.streams[1].format else {
        panic!()
    };
    assert_eq!((w.format_tag, w.channels, w.bits_per_sample), (1, 6, 16));
    assert_eq!(w.extensible.map(|e| e.channel_mask), Some(0x3F));
}

/// Where each frame's data starts, in the order ffmpeg's decoder shows them.
fn expected_shown(name: &str) -> Vec<u64> {
    let all = String::from_utf8(bytes("expected-shown.txt")).unwrap();
    let line = all.lines().find(|l| l.starts_with(name)).unwrap();
    line.split(' ')
        .skip(1)
        .map(|n| n.parse().unwrap())
        .collect()
}

#[test]
fn h264_frames_are_shown_in_the_order_ffmpegs_decoder_shows_them() {
    for name in ["h264-mp3.avi", "h264-aac.avi"] {
        let (data, avi, index) = open(name);
        let Format::Video(b) = &avi.streams[0].format else {
            panic!()
        };
        let mut order = pieria_avi::H264Order::new(&b.extra, Limits::default());
        let mut shown = Vec::new();
        let mut offsets = std::collections::HashMap::new();
        each_chunk(
            data.as_slice(),
            &avi,
            &index,
            &[0],
            0,
            &Limits::default(),
            |c| {
                offsets.insert(c.time, c.offset);
                shown.extend(order.push(c.time, &c.data));
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
        shown.extend(order.finish());
        // Every decode time is some frame's presentation time, each once.
        let mut times: Vec<u64> = shown.iter().map(|&(_, at)| at).collect();
        times.sort_unstable();
        assert_eq!(times, (0..times.len() as u64).collect::<Vec<_>>(), "{name}");
        shown.sort_by_key(|&(_, at)| at);
        let got: Vec<u64> = shown.iter().map(|(d, _)| offsets[d]).collect();
        assert_eq!(got, expected_shown(name), "{name}");
    }
}

#[test]
fn keyframes_are_shown_where_a_copy_starting_at_them_shows_them() {
    let (data, avi, index) = open("h264-aac.avi");
    let keys = pieria_avi::keyframes(data.as_slice(), &avi, &index, 0, &Limits::default()).unwrap();
    // ffprobe: keyframes at decode times 0 and 8, both IDR pictures, shown when decoded.
    let times: Vec<(u64, u64)> = keys.iter().map(|k| (k.decode, k.time)).collect();
    assert_eq!(times, [(0, 0), (8, 8)]);
    let (data, avi, index) = open("noindex.avi");
    let keys = pieria_avi::keyframes(data.as_slice(), &avi, &index, 0, &Limits::default()).unwrap();
    assert_eq!(keys.iter().map(|k| k.decode).collect::<Vec<_>>(), [0, 6]);
}

/// Counts the bytes read from a source.
struct Counting<'a> {
    data: &'a [u8],
    read: std::cell::Cell<u64>,
}

impl pieria_core::Source for Counting<'_> {
    fn size(&self) -> Option<u64> {
        self.data.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.data.read_at(offset, buf)?;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

#[test]
fn listing_keyframes_reads_only_the_keyframes_first_bytes() {
    let (data, avi, index) = open("h264-aac.avi");
    let counting = Counting {
        data: &data,
        read: std::cell::Cell::new(0),
    };
    let keys = pieria_avi::keyframes(&counting, &avi, &index, 0, &Limits::default()).unwrap();
    assert_eq!(keys.len(), 2);
    // The two keyframes' first 4 KiB at most, none of the other 28 frames.
    let keyframe_bytes: u64 = index.streams[0]
        .iter()
        .filter(|e| e.keyframe == Some(true))
        .map(|e| u64::from(e.size).min(4096))
        .sum();
    assert_eq!(counting.read.get(), keyframe_bytes);
}

/// Each frame's decode time and presentation time from an order run over every frame of the
/// video stream of `name`, and where each frame's data starts, by decode time.
fn shown_by(
    name: &str,
    mut order: pieria_avi::FrameOrder,
) -> (Vec<(u64, u64)>, std::collections::HashMap<u64, u64>) {
    let (data, avi, index) = open(name);
    let mut shown = Vec::new();
    let mut offsets = std::collections::HashMap::new();
    each_chunk(
        data.as_slice(),
        &avi,
        &index,
        &[0],
        0,
        &Limits::default(),
        |c| {
            offsets.insert(c.time, c.offset);
            shown.extend(order.push(c.time, &c.data));
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    shown.extend(order.finish());
    (shown, offsets)
}

#[test]
fn hevc_frames_are_shown_in_the_order_ffmpegs_decoder_shows_them() {
    // Open groups of pictures, a CRA picture's RASL pictures shown before it; closed ones.
    for name in ["hevc-mp3.avi", "hevc-aac.avi"] {
        let (data, _, index) = open(name);
        // ffmpeg's AVI writer stores no setup data: the parameter sets come with each keyframe.
        let first = index.streams[0].iter().find(|e| e.size > 0).unwrap();
        let start = pieria_avi::read_chunk(data.as_slice(), first, &Limits::default()).unwrap();
        let order = pieria_avi::FrameOrder::new(VideoCodec::Hevc, &start, Limits::default());
        let (mut shown, offsets) = shown_by(name, order.unwrap());
        let mut times: Vec<u64> = shown.iter().map(|&(_, at)| at).collect();
        times.sort_unstable();
        assert_eq!(times, (0..times.len() as u64).collect::<Vec<_>>(), "{name}");
        shown.sort_by_key(|&(_, at)| at);
        let got: Vec<u64> = shown.iter().map(|(d, _)| offsets[d]).collect();
        assert_eq!(got, expected_shown(name), "{name}");
    }
}

#[test]
fn hevc_keyframes_are_shown_where_ffmpegs_decoder_shows_them() {
    // An IDR picture without leading pictures, then a CRA picture decoded third and shown after
    // the three RASL pictures decoded after it: where a copy from it shows it, as in the whole
    // stream, it's the frame ffmpeg's decoder shows sixth.
    let (data, avi, index) = open("hevc-mp3.avi");
    let keys = pieria_avi::keyframes(data.as_slice(), &avi, &index, 0, &Limits::default()).unwrap();
    let shown = expected_shown("hevc-mp3.avi");
    let place = |offset: u64| shown.iter().position(|&o| o == offset).unwrap() as u64;
    let times: Vec<(u64, u64)> = keys.iter().map(|k| (k.decode, k.time)).collect();
    assert_eq!(times, [(0, 0), (3, place(keys[1].offset))]);
    assert_eq!(times[1].1, 6);
    // Closed groups: the second keyframe is an IDR picture that may have RADL pictures, shown
    // at its decode time as none follow it.
    let (data, avi, index) = open("hevc-aac.avi");
    let keys = pieria_avi::keyframes(data.as_slice(), &avi, &index, 0, &Limits::default()).unwrap();
    let times: Vec<(u64, u64)> = keys.iter().map(|k| (k.decode, k.time)).collect();
    assert_eq!(times, [(0, 0), (8, 8)]);
}

#[test]
fn keyframes_without_their_own_parameter_sets_take_the_first_keyframes() {
    // No setup data, and parameter sets only before the first keyframe's slice: each later
    // keyframe, open-GOP H.264 (a non-IDR I picture) or an HEVC CRA picture, is listed where
    // ffmpeg's decoder shows it, from the first keyframe's sets, as a copy reads them.
    for (name, decoded) in [
        ("h264-first-sets.avi", vec![0, 9, 21]),
        ("hevc-first-sets.avi", vec![0, 3]),
    ] {
        let (data, avi, index) = open(name);
        let Format::Video(b) = &avi.streams[0].format else {
            panic!()
        };
        assert!(b.extra.is_empty(), "{name}: no setup data");
        let keys =
            pieria_avi::keyframes(data.as_slice(), &avi, &index, 0, &Limits::default()).unwrap();
        let shown = expected_shown(name);
        let place = |offset: u64| shown.iter().position(|&o| o == offset).unwrap() as u64;
        let times: Vec<(u64, u64)> = keys.iter().map(|k| (k.decode, k.time)).collect();
        let expected: Vec<(u64, u64)> = keys.iter().map(|k| (k.decode, place(k.offset))).collect();
        assert_eq!(times, expected, "{name}");
        assert_eq!(keys.iter().map(|k| k.decode).collect::<Vec<_>>(), decoded);
    }
}
