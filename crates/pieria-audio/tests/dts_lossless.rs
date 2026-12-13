//! DTS-HD Master Audio's lossless audio, decoded through the audio jobs' entry point from
//! Matroska and MP4: bit for bit the PCM the stream was written from, which ffmpeg's decoder
//! gives back too (`pieria-dts`'s `tests/files/xll.py` checks it), a stream coded over its lossy
//! core included.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::PathBuf;

use pieria_audio::{Audio, each_block};
use pieria_core::{Error, Limits};

fn here(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(name)
}

/// Each channel's samples by speaker bit, and the bits per sample.
fn decode(name: &str) -> Result<(BTreeMap<u32, Vec<i32>>, u8), Error> {
    let data = std::fs::read(here("tests/files").join(name)).unwrap();
    let mut out: BTreeMap<u32, Vec<i32>> = BTreeMap::new();
    let mut bits = 0;
    each_block(&data, None, &Limits::default(), |audio, speakers| {
        let Audio::Int(block) = audio else {
            panic!("lossless audio as floats");
        };
        bits = block.bits_per_sample;
        for (c, &speaker) in speakers.iter().enumerate() {
            out.entry(speaker)
                .or_default()
                .extend_from_slice(block.channel(c).unwrap());
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok((out, bits))
}

#[test]
fn lossless_audio_is_the_pcm_written() {
    let reference =
        std::fs::read_to_string(here("../pieria-dts/tests/files/xll-reference.txt")).unwrap();
    let want: BTreeMap<u32, u32> = reference
        .lines()
        .filter_map(|l| l.strip_prefix("xll-16bit.dtshd "))
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            (
                f[1].parse().unwrap(),
                u32::from_str_radix(f[3], 16).unwrap(),
            )
        })
        .collect();
    assert_eq!(want.len(), 4);
    for name in ["xll-16bit.mka", "xll-16bit.mp4"] {
        let (channels, bits) = decode(name).unwrap();
        assert_eq!(bits, 16, "{name}");
        // Table 6-22's bits are the speaker bits: left, right and the surrounds.
        let got: BTreeMap<u32, u32> = channels
            .iter()
            .map(|(&speaker, samples)| {
                let raw: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
                (speaker, pieria_bits::crc32_ieee(&raw))
            })
            .collect();
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn audio_over_the_lossy_core_is_the_pcm_written() {
    // The core decoded in fixed point, as the residual over it was taken.
    let reference =
        std::fs::read_to_string(here("../pieria-dts/tests/files/xll-reference.txt")).unwrap();
    let want: BTreeMap<u32, u32> = reference
        .lines()
        .filter_map(|l| l.strip_prefix("xll-core.dtshd "))
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            (
                f[1].parse().unwrap(),
                u32::from_str_radix(f[3], 16).unwrap(),
            )
        })
        .collect();
    assert_eq!(want.len(), 8);
    for name in ["xll-core.mka", "xll-core.mp4"] {
        let (channels, bits) = decode(name).unwrap();
        assert_eq!(bits, 24, "{name}");
        let got: BTreeMap<u32, u32> = channels
            .iter()
            .map(|(&speaker, samples)| {
                let raw: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
                (speaker, pieria_bits::crc32_ieee(&raw))
            })
            .collect();
        assert_eq!(got, want, "{name}");
    }
}

/// Annex B's CRC-CCITT.
fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0xFFFF, |crc, &b| {
        (0..8).fold(crc ^ (u16::from(b) << 8), |c, _| {
            if c & 0x8000 != 0 {
                (c << 1) ^ 0x1021
            } else {
                c << 1
            }
        })
    })
}

/// A raw stream of `xll-16bit.dtshd`'s frames with the second frame's XLL syntax version
/// raised and its header's CRC made right again: a form not decoded, not damage.
fn raw_with_later_version() -> Vec<u8> {
    let mut data = std::fs::read(here("../pieria-dts/tests/files/xll-16bit.dtshd")).unwrap();
    let mut at = 0;
    let mut starts = Vec::new();
    while at < data.len() {
        let found = pieria_dts::lossless_data(&data[at..]).unwrap().unwrap();
        starts.push(at + found.size - found.xll.len());
        at += found.size;
    }
    let xll = starts[1];
    data[xll + 4] |= 0x10;
    let header = usize::from(((data[xll + 4] & 0x0F) << 4) | (data[xll + 5] >> 4)) + 1;
    let crc = crc16(&data[xll + 4..xll + header - 2]);
    data[xll + header - 2..xll + header].copy_from_slice(&crc.to_be_bytes());
    data
}

#[test]
fn a_refused_frame_ends_a_raw_stream_rather_than_leave_a_gap() {
    let data = raw_with_later_version();
    let result = each_block(&data, None, &Limits::default(), |_, _| {
        Ok(ControlFlow::Continue(()))
    });
    assert!(
        matches!(result, Err(Error::Unsupported { .. })),
        "{result:?}"
    );
}

#[test]
fn damaged_lossless_data_doesnt_leave_the_core_behind() {
    // A raw stream over the lossy core whose second frame's substream header is damaged: that
    // frame is skipped, and the third, whose core carries on from the second's, decodes as it
    // does in the whole stream.
    let whole = std::fs::read(here("../pieria-dts/tests/files/xll-core.dtshd")).unwrap();
    let decode = |data: &[u8]| {
        let mut out: BTreeMap<u32, Vec<i32>> = BTreeMap::new();
        each_block(data, None, &Limits::default(), |audio, speakers| {
            let Audio::Int(block) = audio else {
                panic!("lossless audio as floats");
            };
            for (c, &speaker) in speakers.iter().enumerate() {
                out.entry(speaker)
                    .or_default()
                    .extend_from_slice(block.channel(c).unwrap());
            }
            Ok(ControlFlow::Continue(()))
        })
        .map(|_| out)
    };
    let mut damaged = whole.clone();
    let first = pieria_dts::lossless_data(&whole).unwrap().unwrap().size;
    let second = &whole[first..];
    let core = pieria_headers::dts::parse_core(second).unwrap().size;
    // A byte of the substream header, under its CRC.
    damaged[first + core + 6] ^= 0x01;
    let want = decode(&whole).unwrap();
    let got = decode(&damaged).unwrap();
    assert_eq!(got.len(), want.len());
    for (speaker, samples) in &got {
        let all = &want[speaker];
        let expected: Vec<i32> = all[..512].iter().chain(&all[1024..]).copied().collect();
        assert_eq!(samples, &expected, "speaker {speaker:#x}");
    }
}

/// Each channel's samples by speaker bit, decoding `data` through the audio jobs' entry point.
fn decode_bytes(data: &[u8]) -> Result<BTreeMap<u32, Vec<i32>>, Error> {
    let mut out: BTreeMap<u32, Vec<i32>> = BTreeMap::new();
    each_block(data, None, &Limits::default(), |audio, speakers| {
        let Audio::Int(block) = audio else {
            panic!("lossless audio as floats");
        };
        for (c, &speaker) in speakers.iter().enumerate() {
            out.entry(speaker)
                .or_default()
                .extend_from_slice(block.channel(c).unwrap());
        }
        Ok(ControlFlow::Continue(()))
    })
    .map(|_| out)
}

#[test]
fn a_damaged_core_frame_leaves_a_gap_not_the_end() {
    // xll-core.dtshd three times over, raw, with the second frame's core sync word damaged:
    // that frame goes, the next is held back while the core's state is rebuilt, and the rest
    // come out as in the whole stream.
    let once = std::fs::read(here("../pieria-dts/tests/files/xll-core.dtshd")).unwrap();
    let whole: Vec<u8> = once.iter().copied().cycle().take(once.len() * 3).collect();
    let first = pieria_dts::lossless_data(&whole).unwrap().unwrap().size;
    let mut damaged = whole.clone();
    damaged[first] ^= 0x01;
    let want = decode_bytes(&whole).unwrap();
    let got = decode_bytes(&damaged).unwrap();
    assert_eq!(got.len(), want.len());
    for (speaker, samples) in &got {
        let all = &want[speaker];
        assert_eq!(all.len(), 9 * 512);
        let frames: Vec<Option<usize>> = samples
            .chunks(512)
            .map(|c| all.chunks(512).position(|w| w == c))
            .collect();
        eprintln!("DBG got {} frames match {:?}", samples.len() / 512, frames);
        let expected: Vec<i32> = all[..512].iter().chain(&all[3 * 512..]).copied().collect();
        assert_eq!(samples, &expected, "speaker {speaker:#x}");
    }
}

#[test]
fn a_frame_lost_from_a_container_holds_the_next_back() {
    // xll-core.dtshd in Matroska without its second frame, the timestamps showing the gap: the
    // third frame's core would run a frame behind, so it's held back, not given wrong.
    let whole = decode_bytes(&std::fs::read(here("tests/files/xll-core.mka")).unwrap()).unwrap();
    let lost =
        decode_bytes(&std::fs::read(here("tests/files/xll-core-lost.mka")).unwrap()).unwrap();
    assert_eq!(lost.len(), whole.len());
    for (speaker, samples) in &lost {
        assert_eq!(samples[..], whole[speaker][..512], "speaker {speaker:#x}");
    }
}
