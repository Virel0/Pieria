use super::*;
use crate::header::Level;

fn info(channels: u8, bits_per_sample: u8) -> Info {
    Info {
        version: 3990,
        level: Level::Normal,
        sample_rate: 48_000,
        channels,
        bits_per_sample,
        float: false,
        frame_samples: 100,
        last_frame_samples: 100,
        frames: 1,
        mask: 0,
    }
}

/// A frame of nothing but its checksum, of `silence`, and `codes`.
fn silent(silence: &[u8], codes: u32) -> Vec<u8> {
    let checksum = pieria_bits::crc32_ieee(silence) >> 1 | 1 << 31;
    [checksum.to_be_bytes(), codes.to_be_bytes()].concat()
}

#[test]
fn silent_frames_hold_no_numbers() {
    let mut out = Vec::new();
    let data = silent(&[0; 400], 3);
    let frame = Decoder::new(&info(2, 16)).frame(&data, 100, &mut out);
    assert_eq!((frame, out.as_slice()), (Ok(()), [0; 400].as_slice()));
    let data = silent(&[128; 100], 1);
    let frame = Decoder::new(&info(1, 8)).frame(&data, 100, &mut out);
    assert_eq!((frame, out.as_slice()), (Ok(()), [128; 100].as_slice()));
}

#[test]
fn a_frame_too_short_for_its_checksum_and_codes_is_damaged() {
    let data = silent(&[0; 400], 3);
    for len in 0..8 {
        let frame = Decoder::new(&info(2, 16)).frame(&data[..len], 100, &mut Vec::new());
        assert_eq!(frame, Err(DAMAGED), "{len}");
    }
}

#[test]
fn a_24_bit_frame_is_tried_both_ways_and_the_one_that_worked_first_next_time() {
    // The files are frames of one file each, of the same sound: `mixed-2.ape` with 64-bit sums,
    // and `loud24-2.ape` with 32-bit ones.
    let load = |name: &str| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files/");
        let mut data = std::fs::read(format!("{path}{name}")).unwrap();
        let at = u32::from_le_bytes(data[76..80].try_into().unwrap()) as usize;
        let samples = u32::from_le_bytes(data[60..64].try_into().unwrap()) as usize;
        data.drain(..at);
        for word in data.as_chunks_mut::<4>().0 {
            word.reverse();
        }
        (data, samples)
    };
    let mut decoder = Decoder::new(&info(2, 24));
    let mut out = Vec::new();
    for (name, now_mixed) in [
        ("loud24-2.ape", false),
        ("mixed-2.ape", true),
        ("mixed-2.ape", true),
        ("loud24-2.ape", false),
    ] {
        let (data, samples) = load(name);
        assert_eq!(decoder.frame(&data, samples, &mut out), Ok(()), "{name}");
        let Channels::Either { is_mixed, .. } = decoder.channels else {
            panic!("24-bit files take either");
        };
        assert_eq!(is_mixed, now_mixed, "{name}");
    }
}
