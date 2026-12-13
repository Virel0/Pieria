//! Decodes the lossless (XLL) streams `tests/files/xll.py` wrote and compares every channel, bit
//! for bit, with the PCM they were written from (`tests/files/xll-reference.txt`), which ffmpeg's
//! decoder gives back too: the script checks that when it writes them.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::collections::BTreeMap;
use std::path::Path;

use pieria_core::Error;
use pieria_dts::{Core, Lossless, lossless_data};

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/files")
            .join(name),
    )
    .unwrap()
}

/// The core samples `xll.py` stored for a stream over a lossy core: planar per frame.
fn core_samples(name: &str) -> Option<Vec<i32>> {
    name.contains("core").then(|| {
        bytes(&name.replace(".dtshd", ".s32"))
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| i32::from_le_bytes(*c))
            .collect()
    })
}

/// The primary set's speakers in the streams over the core: C, L, R, LFE1, Lss, Rss.
const CORE_MASK: u32 = 0x627;

/// Each channel's samples by speaker bit, the bits per sample and the rate.
type Decoded = (BTreeMap<u32, Vec<i32>>, u8, u32);

/// Decodes every frame of `data`: each channel's samples by speaker bit, the bits per sample,
/// the rate, or the first error.
fn decode(data: &[u8], core: Option<&[i32]>) -> Result<Decoded, Error> {
    let mut decoder = Lossless::default();
    let mut out: BTreeMap<u32, Vec<i32>> = BTreeMap::new();
    let (mut bits, mut rate) = (0, 0);
    let mut at = 0;
    let mut frame = 0;
    while at < data.len() {
        let found = lossless_data(&data[at..])?.unwrap();
        let samples = core.map(|c| &c[frame * 6 * 512..(frame + 1) * 6 * 512]);
        let core = samples.map(|samples| Core {
            mask: CORE_MASK,
            len: 512,
            samples,
        });
        let decoded = decoder.decode(found.xll, found.one_to_one.unwrap(), core)?;
        let speakers = (0..32)
            .map(|b| 1u32 << b)
            .filter(|b| decoded.speakers & b != 0);
        for (c, speaker) in speakers.enumerate() {
            out.entry(speaker)
                .or_default()
                .extend_from_slice(decoded.audio.channel(c).unwrap());
        }
        (bits, rate) = (decoded.audio.bits_per_sample, decoded.audio.sample_rate);
        at += found.size;
        frame += 1;
    }
    Ok((out, bits, rate))
}

#[test]
fn matches_the_pcm_ffmpeg_gives_back() {
    let text = String::from_utf8(bytes("xll-reference.txt")).unwrap();
    let mut files: BTreeMap<&str, Vec<(u32, usize, u32)>> = BTreeMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let [name, _, bit, count, crc] = f.as_slice() else {
            panic!("a short line");
        };
        files.entry(name).or_default().push((
            bit.parse().unwrap(),
            count.parse().unwrap(),
            u32::from_str_radix(crc, 16).unwrap(),
        ));
    }
    assert_eq!(files.len(), 10);
    for (name, channels) in files {
        let core = core_samples(name);
        let (decoded, _, _) = decode(&bytes(name), core.as_deref()).unwrap();
        let speakers: Vec<u32> = decoded.keys().copied().collect();
        let want: Vec<u32> = channels.iter().map(|c| c.0).collect();
        assert_eq!(speakers, want, "{name}");
        for (bit, count, crc) in channels {
            let samples = &decoded[&bit];
            assert_eq!(samples.len(), count, "{name} {bit:#x}");
            let raw: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            assert_eq!(pieria_bits::crc32_ieee(&raw), crc, "{name} {bit:#x}");
        }
    }
}

#[test]
fn gives_the_storage_width_and_rate() {
    let (_, bits, rate) = decode(&bytes("xll-16bit.dtshd"), None).unwrap();
    assert_eq!((bits, rate), (16, 48_000));
    let (decoded, bits, rate) = decode(&bytes("xll-96k.dtshd"), None).unwrap();
    assert_eq!((bits, rate), (24, 96_000));
    assert_eq!(decoded[&0x2].len(), 2 * 1024);
    // 20-bit audio is stored in 24 bits with the four bits below it empty.
    let (decoded, bits, _) = decode(&bytes("xll-20bit.dtshd"), None).unwrap();
    assert_eq!(bits, 24);
    assert!(decoded.values().flatten().all(|s| s & 0xF == 0));
}

#[test]
fn refuses_channels_over_the_core_without_it() {
    for name in ["xll-core.dtshd", "xll-core16.dtshd"] {
        let e = decode(&bytes(name), None).unwrap_err();
        assert!(matches!(e, Error::Unsupported { .. }), "{name}: {e:?}");
    }
}

#[test]
fn a_damaged_header_fails_its_crc() {
    let mut data = bytes("xll-stereo.dtshd");
    let found = lossless_data(&data).unwrap().unwrap();
    let xll = found.size - found.xll.len();
    // A bit of the common header's segment count.
    data[xll + 7] ^= 0x01;
    let e = decode(&data, None).unwrap_err();
    assert!(matches!(e, Error::Invalid { .. }), "{e:?}");
}

#[test]
fn every_cut_of_a_frame_is_an_error_not_a_panic() {
    let data = bytes("xll-prediction.dtshd");
    let found = lossless_data(&data).unwrap().unwrap();
    let mut decoder = Lossless::default();
    for len in 0..found.xll.len() {
        assert!(
            decoder.decode(&found.xll[..len], true, None).is_err(),
            "{len}"
        );
    }
    assert!(decoder.decode(found.xll, true, None).is_ok());
}

#[test]
fn refuses_a_frame_split_across_substreams() {
    // Rather than take it for a frame cut short by damage.
    let e = lossless_data(&bytes("xll-split.dtshd")).unwrap_err();
    assert!(matches!(e, Error::Unsupported { .. }), "{e:?}");
}

#[test]
fn checks_band_crcs() {
    let mut data = bytes("xll-crc.dtshd");
    assert!(decode(&data, None).is_ok());
    // A byte of the last segment's LSB part, just before its CRC: only the CRC can tell.
    let found = lossless_data(&data).unwrap().unwrap();
    let xll = found.size - found.xll.len();
    let end = xll + found.xll.len() - found.xll.iter().rev().take_while(|&&b| b == 0).count();
    data[end - 3] ^= 0x01;
    let e = decode(&data, None).unwrap_err();
    assert!(matches!(e, Error::Invalid { .. }), "{e:?}");
}

#[test]
fn a_damaged_channel_set_header_is_damage_not_a_refusal() {
    let mut data = bytes("xll-stereo.dtshd");
    let found = lossless_data(&data).unwrap().unwrap();
    let xll = found.size - found.xll.len();
    let common = usize::from(((data[xll + 4] & 0x0F) << 4) | (data[xll + 5] >> 4)) + 1;
    // The set's replacement-set field, 32 bits in for a stereo set, its CRC left as it was.
    data[xll + common + 4] ^= 0x80;
    let e = decode(&data, None).unwrap_err();
    assert!(matches!(e, Error::Invalid { .. }), "{e:?}");
}

#[test]
fn a_damaged_sync_word_is_damage_not_a_split() {
    // The asset says its lossless frame starts at its data, so a missing sync word is damage.
    let mut data = bytes("xll-stereo.dtshd");
    let found = lossless_data(&data).unwrap().unwrap();
    let xll = found.size - found.xll.len();
    data[xll] ^= 0x01;
    let e = lossless_data(&data).unwrap_err();
    assert!(matches!(e, Error::Invalid { .. }), "{e:?}");
}

#[test]
fn the_scaled_up_core_is_kept_to_24_bits() {
    // The side surrounds carry the rear ones' downmix at −3 dB, so the core's are scaled back up
    // by 92682 / 2^16 before the residual is added; ffmpeg's decoder keeps the result to 24
    // bits. Lss is the fifth core channel of C, L, R, LFE1, Lss, Rss and the seventh decoded
    // one of C, L, R, LFE1, Lsr, Rsr, Lss, Rss.
    const INVERSE: i64 = 92682;
    let data = bytes("xll-core.dtshd");
    let found = lossless_data(&data).unwrap().unwrap();
    let stored = core_samples("xll-core.dtshd").unwrap()[..6 * 512].to_vec();
    let decode_with = |core: &[i32]| {
        let mut decoder = Lossless::default();
        let core = Core {
            mask: CORE_MASK,
            len: 512,
            samples: core,
        };
        let frame = decoder.decode(found.xll, true, Some(core)).unwrap();
        frame.audio.channel(6).unwrap().to_vec()
    };
    let before = decode_with(&stored);
    let scaled = |c: i32| (i64::from(c) * INVERSE + (1 << 15)) >> 16;
    // A sample whose residual is far enough below the scaled core for the sum to stay in range.
    let at = (0..512)
        .find(|&i| i64::from(before[i]) - scaled(stored[4 * 512 + i]) < -1_000_000)
        .unwrap();
    let with_scaled = |target: i64| {
        let mut core = stored.clone();
        core[4 * 512 + at] = ((target << 16) / INVERSE) as i32;
        decode_with(&core)[at]
    };
    let top = 1 << 23;
    assert_ne!(with_scaled(top - 200_000), with_scaled(top - 100_000));
    assert_eq!(with_scaled(top + 100_000), with_scaled(top + 200_000));
}
