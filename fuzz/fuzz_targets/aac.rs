//! Reads any bytes as AAC: as an ADTS stream, frame after frame, whose first frame decides
//! whether SBR is decoded; and as raw frames (an MP4 sample or a Matroska block each) cut from
//! the rest by a length byte each, for a decoder that an AudioSpecificConfig at the start makes
//! (signalling SBR or not, in any form, or carrying a program configuration), or else one whose
//! sample rate and channel configuration (0, for program configurations in the frames, to 7, 11
//! or 12) the first byte picks. Nothing panics, every frame decoded gives 1024 samples a
//! channel, or 2048 at twice the core's rate with SBR, as many channels as the program
//! configuration in force lists (or two for its one single channel, with SBR), every sample
//! finite, and what `extensions` finds in a frame agrees with what the first frame made of SBR.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_aac::{Decoder, FRAME, FloatBlock, Program, extensions};
use pieria_headers::aac::{SAMPLE_RATES, parse_adts, parse_audio_specific_config};

/// A block as the decoder must give it: `core`'s rate and 1024 samples a channel, or twice
/// both with SBR, every one finite.
fn check(block: &FloatBlock<'_>, core: u32) {
    let sbr = block.sample_rate != core;
    assert!(!sbr || block.sample_rate == 2 * core);
    let len = if sbr { 2 * FRAME } else { FRAME };
    assert_eq!(block.len, len);
    assert_eq!(block.samples.len(), len * usize::from(block.channels));
    assert!(block.samples.iter().all(|x| x.is_finite()));
}

/// Decodes the frames of an ADTS stream, stepping a byte at a time where none starts.
fn adts(data: &[u8]) {
    let Some((header, mut decoder)) = parse_adts(data)
        .ok()
        .and_then(|h| Some((h, Decoder::from_adts(&h).ok()?)))
    else {
        return;
    };
    let mut at = 0;
    let mut decided = false;
    while let Some(rest) = data.get(at..).filter(|r| r.len() >= 7) {
        let Ok((block, used)) = decoder.decode_adts(rest) else {
            at += 1;
            continue;
        };
        check(&block, header.sample_rate);
        // The first frame decoded is the one that decided whether SBR is decoded.
        if !decided {
            decided = true;
            let sbr = block.sample_rate != header.sample_rate;
            let raw = parse_adts(rest)
                .ok()
                .and_then(|h| rest.get(h.header_size..h.frame_length));
            let found =
                raw.and_then(|r| extensions(header.sample_rate, header.channel_configuration, r));
            // With configuration 0, a frame reads on its own only by a program of its own before
            // its channels, after any data elements and fill elements without SBR data: what
            // `Program::from_frame` reads. One laid out by an earlier frame's program doesn't.
            let alone =
                header.channel_configuration != 0 || raw.and_then(Program::from_frame).is_some();
            if alone {
                assert_eq!(found.map(|f| f.sbr), Some(sbr));
            }
        }
        at += used.max(1);
    }
}

/// Decodes raw frames cut from `data` by a length byte each, up to 64.
fn raw(data: &[u8]) {
    let Some((&pick, mut data)) = data.split_first() else {
        return;
    };
    // With the top bit set, the low 5 bits give the length of an AudioSpecificConfig next.
    let decoder = if pick & 0x80 != 0 {
        let (config, rest) = data.split_at(usize::from(pick & 0x1F).min(data.len()));
        data = rest;
        parse_audio_specific_config(config).ok().and_then(|c| {
            Some((
                c.sample_rate,
                Decoder::from_audio_specific_config(config).ok()?,
            ))
        })
    } else {
        let rate = SAMPLE_RATES[usize::from(pick >> 4) % SAMPLE_RATES.len()];
        let configuration = match pick & 0x0F {
            c @ 0..=7 => c,
            c => 11 + (c & 1),
        };
        Decoder::new(rate, configuration).ok().map(|d| (rate, d))
    };
    let Some((core, mut decoder)) = decoder else {
        return;
    };
    for _ in 0..64 {
        let Some((&len, rest)) = data.split_first() else {
            break;
        };
        let (frame, rest) = rest.split_at(usize::from(len).min(rest.len()));
        let _ = extensions(core, decoder.configuration(), frame);
        let _ = Program::from_frame(frame);
        if let Ok(block) = decoder.decode(frame) {
            check(&block, core);
            let channels = usize::from(block.channels);
            let sbr = block.sample_rate != core;
            // A program's channels; with SBR, a single channel's may come as two.
            if let Some(program) = decoder.program() {
                let two = sbr && program.channels() == 1 && channels == 2;
                assert!(channels == program.channels() || two);
            }
        }
        data = rest;
    }
}

fuzz_target!(|data: &[u8]| {
    adts(data);
    raw(data);
});
