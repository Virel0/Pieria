//! Decodes audio from the program streams `pieria-ts`'s `tests/files/make.sh` made with ffmpeg.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_audio::{Audio, each_block, each_block_from};
use pieria_core::Limits;
use pieria_probe::Codec;
use pieria_probe::speakers::{C, L, LFE1, LS, R, RS};
use pieria_ts::ps::each_chunk;

fn read(name: &str) -> Vec<u8> {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pieria-ts/tests/files");
    std::fs::read(files.join(name)).unwrap()
}

/// Stream `stream`'s samples in the raw bytes they're stored in, interleaved, integers as
/// `s32le` at full scale and floats as `f32le`, and the speakers.
fn decode(data: &[u8], stream: Option<usize>) -> (Vec<u8>, Vec<u32>) {
    let (mut out, mut order) = (Vec::new(), Vec::new());
    each_block(data, stream, &Limits::default(), |audio, speakers| {
        order = speakers.to_vec();
        match audio {
            Audio::Int(b) => {
                let mut samples = Vec::new();
                b.interleave(&mut samples);
                let up = 32 - u32::from(b.bits_per_sample);
                out.extend(samples.iter().flat_map(|s| (s << up).to_le_bytes()));
            }
            Audio::Float(b) => {
                let mut samples = Vec::new();
                b.interleave(&mut samples);
                out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
            }
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (out, order)
}

/// The elementary stream `id` of `data`, its packets put together.
fn raw(data: &[u8], id: u16) -> Vec<u8> {
    let limits = Limits::default();
    let ps = pieria_ts::ps::read(data, &limits).unwrap();
    let mut out = Vec::new();
    each_chunk(data, &ps, id, |c| {
        out.extend_from_slice(c.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn dvds_lpcm_is_ffmpegs_to_the_bit() {
    let data = read("ps-audio.vob");
    // ffmpeg -i ps-audio.vob -map 0:0 -f s32le (and 0:1), their lengths and CRC-32.
    let (stereo, order) = decode(&data, Some(0));
    assert_eq!(
        (stereo.len(), pieria_bits::crc32_ieee(&stereo)),
        (19_200, 0xE17E_A31D)
    );
    assert_eq!(order, [L, R]);
    let (surround, order) = decode(&data, Some(1));
    assert_eq!(
        (surround.len(), pieria_bits::crc32_ieee(&surround)),
        (57_600, 0x78E0_216B)
    );
    assert_eq!(order, [L, R, C, LFE1, LS, RS]);
}

#[test]
fn frames_cut_across_packets_decode_as_the_raw_stream() {
    for (name, stream, id) in [
        ("ps-ac3.vob", 1, 0x80),
        ("ps-nav.mpg", 2, 0x1C0),
        ("ps-audio.vob", 2, 0x88),
    ] {
        let data = read(name);
        let (samples, _) = decode(&data, Some(stream));
        assert!(!samples.is_empty());
        assert!(samples == decode(&raw(&data, id), None).0, "{name}");
    }
}

#[test]
fn goes_on_through_joined_files_and_places_them_on_one_timeline() {
    let one = read("ps-ac3.vob");
    let two = [&one[..], &one].concat();
    // ffmpeg: 49,152 samples and 98,304.
    assert_eq!(decode(&one, None).0.len(), 4 * 49_152);
    assert_eq!(decode(&two, None).0.len(), 4 * 98_304);
    let places = |data: &[u8]| {
        let mut out = Vec::new();
        each_block_from(
            data,
            None,
            &Limits::default(),
            1,
            |_| {},
            |_, _, at| {
                out.push(at);
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
        out
    };
    // ffprobe: the sound starts at 0.534667 s, and at -0.383022 s in the file that wraps.
    let at = places(&two);
    assert_eq!((at[0], at[1]), (25_664, 25_664 + 1536));
    assert_eq!(at.len(), 64);
    assert_eq!(places(&read("ps-wrap.vob"))[0], -18_385);
}

#[test]
fn starts_near_a_time_with_the_same_samples() {
    // Forty joined copies, 1.024 s each on the timeline.
    let data = read("ps-ac3.vob").repeat(40);
    let from = |ns: u64| {
        let mut out: Vec<(i64, Vec<f32>)> = Vec::new();
        each_block_from(
            &data[..],
            None,
            &Limits::default(),
            ns,
            |_| {},
            |audio, _, at| {
                let Audio::Float(b) = audio else {
                    panic!("AC-3 decodes to floats")
                };
                out.push((at, b.samples.to_vec()));
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
        out
    };
    let all = from(0);
    assert_eq!(all.len(), 40 * 32);
    let near = from(30_000_000_000);
    let start = near[0].0;
    assert!((26 * 48_000..=30 * 48_000).contains(&start), "{start}");
    // The first frame lacks the one before it to overlap with.
    assert!(all.ends_with(&near[1..]));
}

/// `es` in a program stream as the packets of stream `code`, `size` bytes in each, after `head`.
fn wrapped(es: &[u8], code: u8, head: &[u8], size: usize) -> Vec<u8> {
    es.chunks(size)
        .flat_map(|data| {
            let mut out = vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8];
            out.extend_from_slice(&[0, 0, 1, code]);
            let length = 3 + head.len() + data.len();
            out.extend_from_slice(&(length as u16).to_be_bytes());
            out.extend_from_slice(&[0x80, 0, 0]);
            out.extend_from_slice(head);
            out.extend_from_slice(data);
            out
        })
        .collect()
}

#[test]
fn aac_and_e_ac_3_decode_as_the_raw_streams() {
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files");
    let aac = std::fs::read(files.join("aac-he.aac")).unwrap();
    let eac3 = std::fs::read(files.join("eac3.eac3")).unwrap();
    // E-AC-3 with DVD's number and header, which says that no frame starts, and without them.
    for (es, code, head, codec) in [
        (&aac, 0xC0, &[][..], Codec::Aac),
        (&eac3, 0xBD, &[0x80, 0, 0, 0], Codec::Eac3),
        (&eac3, 0xBD, &[], Codec::Eac3),
    ] {
        let raw = decode(es, None);
        assert!(!raw.0.is_empty());
        for size in [1000, 2000, 5000] {
            let data = wrapped(es, code, head, size);
            let r = pieria_probe::probe(&data, &Limits::default()).unwrap();
            assert_eq!(r.streams.len(), 1, "{codec:?} {size}");
            assert_eq!(r.streams[0].codec, codec);
            assert!(decode(&data, None) == raw, "{codec:?} {size}");
        }
    }
}

#[test]
fn lpcm_joined_within_a_group_of_samples_keeps_its_channels() {
    let whole = read("ps-audio.vob");
    // The first 5.1 packet, in the third pack, ends half way into a group.
    let cut = &whole[..3 * 2048];
    let (alone, _) = decode(cut, Some(1));
    let (all, _) = decode(&whole, Some(1));
    let (joined, _) = decode(&[cut, &whole].concat(), Some(1));
    assert!(!alone.is_empty());
    assert!(joined == [&alone[..], &all].concat());
    // A damaged clock reference alone joins nothing.
    let mut damaged = whole.clone();
    damaged[7 * 2048 + 4..][..6].copy_from_slice(&[0x44, 0, 4, 0, 4, 1]);
    assert!(decode(&damaged, Some(1)).0 == all);
}
