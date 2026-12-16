//! What the decoder makes of damaged extension data, of extensions whose channels would feed
//! the same speaker, of dynamic range control on extended frames, and of extended cores in fixed
//! point.

use super::extended::crafted;
use super::{Decoder, Error, Options};
use crate::FixedDecoder;

/// The committed crafted stream `name`.
fn file(name: &str) -> Vec<u8> {
    crafted().into_iter().find(|(n, _)| *n == name).unwrap().1
}

/// Where each core frame of `data` starts.
fn starts(data: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        out.push(at);
        at += crate::Decoder::default().decode(&data[at..]).unwrap().1;
    }
    out
}

/// `data` with the first byte of the first `sync` from byte `from` on turned over.
fn break_sync(data: &mut [u8], from: usize, sync: u32) {
    let at = (from..data.len())
        .find(|&i| data[i..].starts_with(&sync.to_be_bytes()))
        .unwrap();
    data[at] ^= 0xff;
}

/// Each frame of `data`: its channels, planar, its speakers and rate, and whether it was
/// damaged and complete.
#[allow(clippy::type_complexity, reason = "a test's tuple")]
fn frames(data: &[u8], options: Options) -> Vec<(Vec<Vec<f32>>, Vec<u32>, u32, bool, bool)> {
    let mut decoder = Decoder::new(options);
    let (mut at, mut out) = (0, Vec::new());
    while at < data.len() {
        let (frame, len) = decoder.decode(&data[at..]).unwrap();
        let channels = (0..usize::from(frame.audio.channels))
            .map(|c| frame.audio.channel(c).unwrap().to_vec())
            .collect();
        out.push((
            channels,
            frame.speakers.to_vec(),
            frame.audio.sample_rate,
            frame.damaged,
            frame.complete,
        ));
        at += len;
    }
    out
}

#[test]
fn damaged_xch_leaves_the_core_and_a_silent_channel() {
    let clean = file("ext-xch.dts");
    let at = starts(&clean);
    let good = frames(&clean, Options::default());
    // The second frame's XCH sync word, then every frame's: the stream keeps its 6.1, the centre
    // surround silent and the core as coded, the centre surround still in its surrounds.
    let mut one = clean.clone();
    break_sync(&mut one, at[1], 0x5a5a_5a5a);
    let mut all = clean.clone();
    for &a in &at {
        break_sync(&mut all, a, 0x5a5a_5a5a);
    }
    for (data, damaged) in [(one, vec![false, true]), (all, vec![true, true])] {
        let got = frames(&data, Options::default());
        for (k, (frame, damaged)) in got.iter().zip(damaged).enumerate() {
            assert_eq!((&frame.1, frame.3, frame.4), (&good[k].1, damaged, true));
            if damaged {
                assert!(frame.0[6].iter().all(|&x| x == 0.0));
                let cs = &good[k].0[6];
                for ch in [3, 4] {
                    for ((&x, &y), &c) in frame.0[ch].iter().zip(&good[k].0[ch]).zip(cs) {
                        let mixed = y + std::f32::consts::FRAC_1_SQRT_2 * c;
                        assert!((x - mixed).abs() < 1e-6, "{x} against {mixed}");
                    }
                }
            }
            assert_eq!(frame.0[0], good[k].0[0]);
        }
    }
}

#[test]
fn damaged_xxch_and_x96_keep_the_layout_and_rate() {
    for (name, sync) in [
        ("ext-xxch.dts", 0x4700_4a03u32),
        ("ext-hra.dtshd", 0x4700_4a03),
        ("ext-x96.dts", 0x1d95_f262),
        ("ext-hra.dtshd", 0x1d95_f262),
    ] {
        let clean = file(name);
        let good = frames(&clean, Options::default());
        let mut data = clean.clone();
        break_sync(&mut data, starts(&clean)[1], sync);
        let got = frames(&data, Options::default());
        assert_eq!((got[0].3, got[1].3), (false, true), "{name}");
        assert_eq!(
            (&got[1].1, got[1].2, got[1].4),
            (&good[1].1, good[1].2, true)
        );
        // A damaged XXCH set's channels are silent; damaged X96 leaves the core's band.
        if sync == 0x4700_4a03 {
            assert!(got[1].0[6..].iter().flatten().all(|&x| x == 0.0), "{name}");
        } else {
            assert!(got[1].0.iter().flatten().any(|&x| x != 0.0), "{name}");
        }
    }
}

#[test]
fn speakers_that_collide_leave_the_extension_out() {
    // XXCH's header naming the rear surrounds for the core (0x1A7) that its set feeds too.
    let mut data = file("ext-xxch.dts");
    for at in starts(&data) {
        let sync = (at..data.len())
            .find(|&i| data[i..].starts_with(&[0x47, 0, 0x4a, 3]))
            .unwrap();
        // One set: 28 bits of fields before the 16-bit core mask, which ends 44 bits in; the
        // header's 12 bytes end in its CRC.
        let mut fields = u64::from_be_bytes(data[sync + 4..sync + 12].try_into().unwrap());
        fields = fields & !(0xffff << 20) | 0x1a7 << 20;
        data[sync + 4..sync + 12].copy_from_slice(&fields.to_be_bytes());
        let crc = crate::xll::crc16(&data[sync + 4..sync + 10]);
        data[sync + 10..sync + 12].copy_from_slice(&crc.to_be_bytes());
    }
    for frame in frames(&data, Options::default()) {
        assert_eq!(frame.1, [0x2, 0x1, 0x4, 0x8, 0x10, 0x20]);
        assert!(!frame.4);
    }
}

#[test]
fn dynamic_range_reaches_every_channel() {
    // With dynamic range words in the core, each sample's gain is the same on every channel but
    // LFE: the extensions' channels, those a downmix was undone on, and at 96 kHz.
    for (name, mut spec, seed) in super::extended::specs().into_iter().skip(1) {
        spec.dynamic_range = true;
        let data = super::stream(&spec, 2, seed);
        let plain = frames(&data, Options::default());
        let full = frames(&data, Options { dynamic_range: 1.0 });
        let mut gained = false;
        for (p, f) in plain.iter().zip(&full) {
            for t in 0..p.0[0].len() {
                let mut gain = None;
                for ((pc, fc), &speaker) in p.0.iter().zip(&f.0).zip(&p.1) {
                    let ratio = f64::from(fc[t]) / f64::from(pc[t]);
                    if speaker == 0x20 || pc[t].abs() < 1e-3 {
                        continue;
                    }
                    let g = *gain.get_or_insert(ratio);
                    assert!((ratio - g).abs() < 1e-3 * g, "{name}: {ratio} against {g}");
                    gained |= (g - 1.0).abs() > 1e-3;
                }
            }
        }
        assert!(gained, "{name}: no gain applied");
    }
}

#[test]
fn the_fixed_point_core_refuses_substream_extensions() {
    // The core frame of a stream with XXCH and X96 in its substream has no extension of its
    // own; its substream's are what the fixed-point core refuses.
    let data = file("ext-hra.dtshd");
    assert!(matches!(
        FixedDecoder::default().decode(&data),
        Err(Error::Unsupported { .. })
    ));
}
