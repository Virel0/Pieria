//! Decodes H.264 streams of 9 and 10 bits a sample: x264's 10-bit ones, the same said to be of
//! 9 bits, and field pictures crafted from them (`files/deep/make.sh`), against ffmpeg's decoder, as
//! CRC-32s of each frame in output order, on one thread and on several; hand-made I_PCM
//! macroblocks, whose samples the stream gives; and what of these profiles is refused.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

mod synth;

use std::path::{Path, PathBuf};

use pieria_bits::crc32_ieee;
use pieria_core::{Error, Limits, Threads};
use pieria_h264::{DecodeError, Frame, Stats, decode_threaded};
use pieria_headers::nal::annex_b;
use synth::{Slice, Writer, pps};

/// A frame put out: its size, its bit depth and its samples.
type Picture = ([u32; 2], u8, Vec<u8>);

/// Decodes `units` on `threads` threads, as planes if `planar`.
fn decode<U: AsRef<[u8]>>(
    units: &[U],
    threads: usize,
    planar: bool,
) -> Result<(Vec<Picture>, Stats), DecodeError> {
    decode_threaded(Threads::new(threads), Limits::default(), |d| {
        d.set_planar(planar);
        let mut frames = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            frames.push((f.size, f.bit_depth, f.data.to_vec()));
            Ok(())
        };
        for nal in units {
            d.push(nal.as_ref(), &mut sink)?;
        }
        d.finish(&mut sink)?;
        Ok((frames, d.stats()))
    })
    .unwrap()
}

fn file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/files/deep/{name}.264"))
}

/// Checks that `name`, of `bits` a sample, decodes to ffmpeg's frames, cleanly, on one thread
/// and on several.
fn matches(name: &str, bits: u8, planar: bool) {
    let path = file(name);
    let data = std::fs::read(&path).unwrap();
    let units = annex_b(&data);
    let want: Vec<u32> = std::fs::read_to_string(path.with_extension("crc"))
        .unwrap()
        .lines()
        .map(|l| u32::from_str_radix(l.trim(), 16).unwrap())
        .collect();
    for threads in [1, 2, 4, 16] {
        let (frames, stats) = decode(&units, threads, planar).unwrap();
        let crcs: Vec<u32> = frames.iter().map(|(_, _, d)| crc32_ieee(d)).collect();
        assert_eq!(crcs, want, "{name}, {threads} threads");
        assert!(frames.iter().all(|&(_, b, _)| b == bits), "{name}");
        assert_eq!(stats.damaged_slices, 0, "{name}");
        assert_eq!(stats.concealed_macroblocks, 0, "{name}");
    }
}

#[test]
fn ten_bit_frames_match_ffmpeg() {
    for name in [
        "ten-cavlc",
        "ten-cabac",
        "ten-low-cavlc",
        "ten-low-cabac",
        "ten-steps",
    ] {
        matches(name, 10, false);
    }
}

#[test]
fn ten_bit_interlaced_pictures_match_ffmpeg() {
    for name in ["ten-mbaff-cabac", "ten-mbaff-cavlc", "ten-paff"] {
        matches(name, 10, false);
    }
}

#[test]
fn nine_bit_frames_match_ffmpeg() {
    for name in ["nine-cavlc", "nine-mbaff"] {
        matches(name, 9, true);
    }
}

/// What a sequence parameter set of the High profiles says, as far as these tests vary it.
#[derive(Clone, Copy)]
struct Deep {
    profile: u64,
    /// `chroma_format_idc`.
    chroma: u32,
    /// `bit_depth_luma_minus8` and `bit_depth_chroma_minus8`.
    above_8: (u32, u32),
    /// `qpprime_y_zero_transform_bypass_flag`.
    bypass: bool,
}

/// High 10 at `bits` a sample.
const fn high10(bits: u32) -> Deep {
    Deep {
        profile: 110,
        chroma: 1,
        above_8: (bits - 8, bits - 8),
        bypass: false,
    }
}

impl Deep {
    /// The parameter sets of a stream of one macroblock a picture, and an IDR picture of it: an
    /// I_PCM macroblock of `luma` and `chroma`.
    fn stream(&self, luma: impl Fn(u32) -> u64, chroma: impl Fn(u32) -> u64) -> [Vec<u8>; 3] {
        let mut s = Writer::default();
        s.u(8, self.profile).u(8, 0).u(8, 30).ue(0); // profile, constraints, level, id
        s.ue(self.chroma).ue(self.above_8.0).ue(self.above_8.1);
        s.u(1, self.bypass.into()).u(1, 0); // transform bypass, no scaling matrix
        s.ue(0).ue(0).ue(4); // log2_max_frame_num − 4, order count type 0, its LSBs − 4
        s.ue(1).u(1, 0).ue(0).ue(0); // refs, gaps, size
        s.u(1, 1).u(1, 1).u(1, 0).u(1, 0); // frames only, 8x8 inference, no crop, no VUI
        let slice = Slice {
            reference: 3,
            idr: true,
            slice_type: 7,
            frame_num: 0,
            order_lsb: 0,
            spatial: false,
            active: None,
            mmco5: false,
        };
        let mut w = slice.header();
        w.ue(25).align_zeros(); // I_PCM, pcm_alignment_zero_bit
        for i in 0..256 {
            w.u(8 + self.above_8.0, luma(i));
        }
        for i in 0..128 {
            w.u(8 + self.above_8.1, chroma(i));
        }
        [s.nal(0x67, true), pps(), w.nal(slice.nal_header(), true)]
    }
}

#[test]
fn pcm_samples_have_the_depth_of_the_stream() {
    for bits in [8u8, 9, 10] {
        let most = (1u64 << bits) - 1;
        let luma = |i: u32| u64::from(i) * 5 % (most + 1);
        let chroma = |i: u32| most - u64::from(i) * 7 % (most + 1);
        let units = high10(bits.into()).stream(luma, chroma);
        for planar in [false, true] {
            let (frames, stats) = decode(&units, 1, planar).unwrap();
            assert_eq!(stats.concealed_macroblocks, 0);
            let [(size, depth, data)] = &frames[..] else {
                panic!("{} frames", frames.len());
            };
            assert_eq!((*size, *depth), ([16, 16], bits));
            // Semi-planar samples are at the top of their 16 bits, planar ones at the bottom.
            let up = if planar || bits == 8 { 0 } else { 16 - bits };
            let of = |v: u64| match bits {
                8 => vec![v as u8],
                _ => ((v as u16) << up).to_le_bytes().to_vec(),
            };
            let chroma_at = |i: u32| if planar { i } else { i / 2 + 64 * (i % 2) };
            let want: Vec<u8> = (0..256)
                .flat_map(|i| of(luma(i)))
                .chain((0..128).flat_map(|i| of(chroma(chroma_at(i)))))
                .collect();
            assert_eq!(data, &want, "{bits} bits, planar: {planar}");
        }
    }
}

#[test]
fn other_depths_and_formats_are_refused() {
    let of = |above_8, chroma, profile| Deep {
        profile,
        chroma,
        above_8,
        bypass: false,
    };
    for (sps, reason) in [
        (
            of((2, 1), 1, 110),
            "H.264 luma and chroma of different bit depths",
        ),
        (
            of((0, 2), 1, 110),
            "H.264 luma and chroma of different bit depths",
        ),
        (of((3, 3), 1, 110), "H.264 above 10 bits"),
        (of((6, 6), 1, 110), "H.264 above 10 bits"),
        (of((2, 2), 1, 100), "H.264 above 8 bits"),
        (of((2, 2), 0, 110), "H.264 monochrome (4:0:0)"),
        (of((2, 2), 2, 122), "H.264 High 4:2:2 profile"),
        (
            Deep {
                bypass: true,
                ..high10(10)
            },
            "H.264 lossless macroblocks",
        ),
    ] {
        let refused = decode(&sps.stream(|_| 0, |_| 0), 1, false);
        match refused {
            Err(DecodeError::Stream(Error::Unsupported { what, .. })) => assert_eq!(what, reason),
            other => panic!("{reason}: not refused: {other:?}"),
        }
    }
}

/// The units of a stream of 8 bits a sample beside this crate's deep ones, or of a deep one.
fn stream(name: &str) -> Vec<Vec<u8>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let data = std::fs::read(folder.join(name)).unwrap();
    annex_b(&data).into_iter().map(<[u8]>::to_vec).collect()
}

/// ffmpeg's CRC-32 of each frame of the stream `name`.
fn crcs(name: &str) -> Vec<u32> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let text = std::fs::read_to_string(folder.join(name).with_extension("crc")).unwrap();
    let crc = |l: &str| u32::from_str_radix(l.trim(), 16).unwrap();
    text.lines().map(crc).collect()
}

#[test]
fn frames_waiting_where_the_depth_changes_at_the_same_size_are_put_out() {
    // B-frames wait at the IDR picture that changes the depth and nothing else.
    let (eight, ten) = ("cabac-temporal.h264", "deep/ten-cabac.264");
    let nine = "deep/nine-cavlc.264";
    for (first, then) in [(eight, ten), (ten, eight), (ten, nine), (nine, eight)] {
        let units = [stream(first), stream(then)].concat();
        let want = [crcs(first), crcs(then)].concat();
        for threads in [1, 2, 4, 16] {
            // ffmpeg's checksums of 9 bits are of planes, so of those only the count is checked.
            let (frames, stats) = decode(&units, threads, false).unwrap();
            assert_eq!(
                frames.len(),
                want.len(),
                "{first}, {then}, {threads} threads"
            );
            for ((_, bits, data), want) in frames.iter().zip(&want) {
                assert!(*bits == 9 || crc32_ieee(data) == *want, "{first}, {then}");
            }
            assert_eq!((stats.dropped_pictures, stats.missing_references), (0, 0));
        }
    }
}

#[test]
fn a_new_depth_without_an_idr_picture_is_left_out() {
    // As a new size is: the pictures of the new depth are dropped, and no frame before is lost.
    let ten = stream("deep/ten-cabac.264");
    let later = ten.into_iter().filter(|u| u[0] & 0x1F != 5);
    let units: Vec<Vec<u8>> = stream("cabac-temporal.h264")
        .into_iter()
        .chain(later)
        .collect();
    for threads in [1, 2, 4] {
        let (frames, stats) = decode(&units, threads, false).unwrap();
        let ours: Vec<u32> = frames.iter().map(|(_, _, d)| crc32_ieee(d)).collect();
        assert_eq!(ours, crcs("cabac-temporal.h264"), "{threads} threads");
        assert!(
            stats.dropped_pictures > 0 && stats.missing_references == 0,
            "{stats:?}"
        );
    }
}
