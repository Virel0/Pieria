//! Describes the program stream test files `pieria-ts`'s `tests/files/make.sh` made with ffmpeg,
//! and checks each field against what ffprobe reports for the same file, noted beside each check.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

mod common;

use std::cell::Cell;
use std::path::Path;

use common::{audio, report, video};
use pieria_core::{Limits, Source};
use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};
use pieria_probe::{Chroma, Codec, Container, Details, Report, probe};

/// Each stream's number, codec, duration and bit rate.
fn streams(r: &Report) -> Vec<(u64, Codec, Option<u64>, Option<u64>)> {
    r.streams
        .iter()
        .map(|s| (s.id, s.codec.clone(), s.duration_ns, s.bit_rate))
        .collect()
}

#[test]
fn mpeg_2_and_ac_3() {
    // ffprobe: mpeg, start_time 0.534667, duration 0.925333
    let r = report("pieria-ts", "ps-ac3.vob");
    assert_eq!(r.container, Container::MpegPs);
    assert_eq!(
        (r.start_ns, r.duration_ns),
        (Some(534_666_666), Some(925_333_333))
    );
    // ffprobe: 0x1e0 mpeg2video 0.920000; 0x80 ac3 0.800000, 64000
    assert_eq!(
        streams(&r),
        [
            (0x1E0, Codec::Mpeg2Video, Some(920_000_000), None),
            (0x80, Codec::Ac3, Some(800_000_000), Some(64_000)),
        ]
    );
    // ffprobe: 64x48, 1:1, 25/1 and 25/1, Main at level 8, yuv420p, progressive, has_b_frames 1
    let v = video(&r, 0);
    assert_eq!((v.width, v.height), (64, 48));
    assert_eq!(v.sample_aspect_ratio, Some((1, 1)));
    assert_eq!(
        (v.frame_rate, v.average_frame_rate),
        (Some((25, 1)), Some((25, 1)))
    );
    assert_eq!((v.profile_name, v.level), (Some("Main"), Some(8)));
    assert_eq!(
        (v.chroma, v.interlaced),
        (Some(Chroma::Yuv420), Some(false))
    );
    assert_eq!(v.reorder_frames, Some(1));
    // ffprobe: 48000 Hz, mono
    let a = audio(&r, 1);
    assert_eq!(
        (a.sample_rate, a.channels, a.speakers),
        (Some(48_000), Some(1), Some(C))
    );
}

#[test]
fn starts_below_zero_before_the_clocks_wrap() {
    // ffprobe: start_time -0.383022, duration 0.925333, streams 0.920000 and 0.800000
    let r = report("pieria-ts", "ps-wrap.vob");
    assert_eq!(
        (r.start_ns, r.duration_ns),
        (Some(-383_022_222), Some(925_333_333))
    );
    let lasts: Vec<_> = r.streams.iter().map(|s| s.duration_ns).collect();
    assert_eq!(lasts, [Some(920_000_000), Some(800_000_000)]);
}

#[test]
fn numbers_streams_as_ffprobe_does_navigation_packets_included() {
    // ffprobe: start_time 0.529978, duration 1.010022; 0 dvd_nav_packet 0x1bf, 1 mpeg2video
    // 0x1e0 1.000000, 2 mp2 0x1c0 0.792000
    let r = report("pieria-ts", "ps-nav.mpg");
    assert_eq!(
        (r.start_ns, r.duration_ns),
        (Some(529_977_777), Some(1_010_022_222))
    );
    assert_eq!(
        streams(&r),
        [
            (0x1BF, Codec::Other("ps.1BF".into()), None, None),
            (0x1E0, Codec::Mpeg2Video, Some(1_000_000_000), None),
            (0x1C0, Codec::Mp2, Some(792_000_000), None),
        ]
    );
    // ffprobe: 64x48 with 4:3 pixels, a 16:9 picture
    assert_eq!(video(&r, 1).sample_aspect_ratio, Some((4, 3)));
}

#[test]
fn dvds_lpcm_and_dts() {
    // ffprobe: 0xa0 pcm_dvd stereo 1536000, 0xa1 pcm_dvd 5.1 6912000 at 24 bits, 0x88 dts mono
    // 0.042667 768000, 0x1e0 mpeg2video
    let r = report("pieria-ts", "ps-audio.vob");
    let named: Vec<_> = streams(&r).into_iter().map(|s| (s.0, s.1, s.3)).collect();
    assert_eq!(
        named,
        [
            (0xA0, Codec::Pcm, Some(1_536_000)),
            (0xA1, Codec::Pcm, Some(6_912_000)),
            (0x88, Codec::Dts, Some(768_000)),
            (0x1E0, Codec::Mpeg2Video, None),
        ]
    );
    let of = |i: usize| {
        let a = audio(&r, i);
        (a.sample_rate, a.channels, a.speakers, a.bit_depth)
    };
    assert_eq!(of(0), (Some(48_000), Some(2), Some(L | R), Some(16)));
    let surround = L | R | C | LFE1 | LS | RS;
    assert_eq!(of(1), (Some(48_000), Some(6), Some(surround), Some(24)));
    assert_eq!(r.streams[2].duration_ns, Some(42_666_666));
    // ffprobe: 0.052289 and 0.050411 s, two ticks of 11 us less.
    assert_eq!(r.streams[0].duration_ns, Some(52_311_111));
    assert_eq!(r.streams[1].duration_ns, Some(50_433_333));
}

#[test]
fn dvds_subpictures() {
    // ffprobe: 1 dvd_subtitle 0x20, start_time 1.040000, no duration
    let r = report("pieria-ts", "ps-subpictures.vob");
    assert_eq!(
        (r.streams[1].id, &r.streams[1].codec),
        (0x20, &Codec::VobSub)
    );
    assert!(matches!(&r.streams[1].details, Details::Subtitle(s) if !s.text));
    assert_eq!(r.streams[1].duration_ns, None);
    assert_eq!(r.duration_ns, Some(920_000_000));
}

#[test]
fn joined_files_last_as_long_as_both() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-ts/tests/files/ps-ac3.vob");
    let one = std::fs::read(path).unwrap();
    let r = probe(&[&one[..], &one].concat()[..], &Limits::default()).unwrap();
    // ffprobe gives 0.925333, the second file's length alone, where ffmpeg decodes 50 frames of
    // video, 2 s: the files hold 1 s of video and 1.024 s of audio each.
    assert_eq!(r.duration_ns, Some(925_333_333 + 1_024_000_000));
    assert_eq!(r.start_ns, Some(534_666_666));
}

/// A source that counts the bytes read from it.
struct Counted {
    data: Vec<u8>,
    read: Cell<u64>,
}

impl Source for Counted {
    fn size(&self) -> Option<u64> {
        self.data.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.data.read_at(offset, buf)?;
        self.read.set(self.read.get() + n as u64);
        Ok(n)
    }
}

/// A pack with clock reference 0, and a PES packet of the stream `code`.
fn packet(code: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8];
    out.extend_from_slice(&[0, 0, 1, code]);
    out.extend_from_slice(&(data.len() as u16 + 3).to_be_bytes());
    out.extend_from_slice(&[0x80, 0, 0]);
    out.extend_from_slice(data);
    out
}

/// A sequence header of 64x48 with MPEG-2's extension.
const HEADER: [u8; 22] = [
    0, 0, 1, 0xB3, 0x04, 0x00, 0x30, 0x23, 0xFF, 0xFF, 0xE0, 0x18, //
    0, 0, 1, 0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00,
];

/// The streams' codecs, and how much was read to tell them.
fn codecs(data: Vec<u8>) -> (Vec<Codec>, u64) {
    let source = Counted {
        data,
        read: Cell::new(0),
    };
    let r = probe(&source, &Limits::default()).unwrap();
    let codecs = r.streams.iter().map(|s| s.codec.clone()).collect();
    (codecs, source.read.get())
}

#[test]
fn reads_no_more_of_a_long_file_for_little_video() {
    const MIB: u64 = 1024 * 1024;
    let sound = packet(0xC0, &[0; 2000]).repeat(32_000);
    assert!(sound.len() as u64 > 60 * MIB);
    // One still, its headers together or cut across packets with others between.
    let still = packet(0xE0, &HEADER);
    let (found, read) = codecs([&still[..], &sound].concat());
    assert_eq!(found[0], Codec::Mpeg2Video);
    assert!(read < 16 * MIB, "{read}");
    let cut: Vec<u8> = HEADER
        .iter()
        .flat_map(|&b| [packet(0xE0, &[b]), packet(0xC0, &[0; 100])].concat())
        .collect();
    let (found, read) = codecs([&cut[..], &sound].concat());
    assert_eq!(found[0], Codec::Mpeg2Video);
    assert!(read < 32 * MIB, "{read}");
    // Sixteen streams that hold no header.
    let none: Vec<u8> = (0xE0..=0xEF).flat_map(|c| packet(c, &[7; 9])).collect();
    let (found, read) = codecs([&none[..], &sound].concat());
    assert_eq!(found.len(), 17);
    assert_eq!(found[15], Codec::Other("ps.1EF".to_owned()));
    assert!(read < 32 * MIB, "{read}");
}

#[test]
fn a_blu_ray_stream_can_start_as_a_pack_does() {
    let read = |name: &str| {
        let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-ts/tests/files");
        std::fs::read(files.join(name)).unwrap()
    };
    let mut data = read("lpcm.m2ts");
    let before = probe(&data, &Limits::default()).unwrap();
    // The first packet's arrival time, which nothing reads.
    data[..4].copy_from_slice(&[0, 0, 1, 0xBA]);
    let after = probe(&data, &Limits::default()).unwrap();
    assert_eq!(after.container, Container::MpegTs);
    assert_eq!(after, before);
    // And a pack's fifth byte can be a transport packet's sync byte.
    let mut data = read("ps-ac3.vob");
    data[4] = 0x47;
    let r = probe(&data, &Limits::default()).unwrap();
    assert_eq!(r.container, Container::MpegPs);
}

#[test]
fn mpeg_1s_video_and_layer_ii() {
    // ffprobe: mpeg, start_time 0.529089, duration 2.324900; 0x1e0 mpeg1video 64x48, 1:1, 25/1,
    // yuv420p, progressive, has_b_frames 1, and 1.98 s, counting a last frame of half its length;
    // 0x1c0 mp2 2.324900, 44100 Hz mono
    let r = report("pieria-ts", "mpeg1-video.mpg");
    assert_eq!(
        (r.start_ns, r.duration_ns),
        (Some(529_088_888), Some(2_324_900_000))
    );
    let named: Vec<_> = streams(&r).into_iter().map(|s| (s.0, s.1, s.2)).collect();
    assert_eq!(
        named,
        [
            (0x1E0, Codec::Mpeg1Video, Some(2_000_000_000)),
            (0x1C0, Codec::Mp2, Some(2_324_900_000)),
        ]
    );
    let v = video(&r, 0);
    assert_eq!((v.width, v.height), (64, 48));
    assert_eq!(v.sample_aspect_ratio, Some((1, 1)));
    assert_eq!(v.average_frame_rate, Some((25, 1)));
    assert_eq!(
        (v.chroma, v.interlaced, v.reorder_frames),
        (Some(Chroma::Yuv420), Some(false), Some(1))
    );
    assert_eq!((v.profile_name, v.level), (None, None));
    let a = audio(&r, 1);
    assert_eq!((a.sample_rate, a.channels), (Some(44_100), Some(1)));
}
