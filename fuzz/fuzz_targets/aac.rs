//! Reads any bytes as AAC: as an ADTS stream, frame after frame, and as raw frames (an MP4
//! sample or a Matroska block each) for a decoder whose sample rate and channel configuration
//! the first byte picks, cut from the rest by a length byte each. Nothing panics, and every
//! frame decoded gives 1024 samples a channel.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_aac::{Decoder, FRAME};
use pieria_headers::aac::{SAMPLE_RATES, parse_adts};

/// Decodes the frames of an ADTS stream, stepping a byte at a time where none starts.
fn adts(data: &[u8]) {
    let Some(mut decoder) = parse_adts(data)
        .ok()
        .and_then(|h| Decoder::from_adts(&h).ok())
    else {
        return;
    };
    let mut at = 0;
    while let Some(rest) = data.get(at..).filter(|r| r.len() >= 7) {
        match decoder.decode_adts(rest) {
            Ok((block, used)) => {
                assert_eq!(block.len, FRAME);
                assert_eq!(block.samples.len(), FRAME * usize::from(block.channels));
                at += used.max(1);
            }
            Err(_) => at += 1,
        }
    }
}

/// Decodes raw frames cut from `data` by a length byte each, up to 64.
fn raw(data: &[u8]) {
    let Some((&pick, mut data)) = data.split_first() else {
        return;
    };
    let rate = SAMPLE_RATES[usize::from(pick >> 4) % SAMPLE_RATES.len()];
    let Ok(mut decoder) = Decoder::new(rate, (pick & 7).max(1)) else {
        return;
    };
    for _ in 0..64 {
        let Some((&len, rest)) = data.split_first() else {
            break;
        };
        let (frame, rest) = rest.split_at(usize::from(len).min(rest.len()));
        if let Ok(block) = decoder.decode(frame) {
            assert_eq!(block.samples.len(), FRAME * usize::from(block.channels));
        }
        data = rest;
    }
}

fuzz_target!(|data: &[u8]| {
    adts(data);
    raw(data);
});
