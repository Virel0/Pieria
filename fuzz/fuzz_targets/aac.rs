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

/// A fingerprint of a block's samples: every 61st one's bits, mixed, so that checking it after
/// each of the many frames that don't decode stays cheap.
fn sampled(samples: &[f32]) -> u64 {
    samples
        .iter()
        .step_by(61)
        .fold(samples.len() as u64, |h, x| {
            (h ^ u64::from(x.to_bits())).wrapping_mul(0x100_0000_01B3)
        })
}

/// What a decoder shows between frames: its block's rate, channels, length and a fingerprint
/// of its samples, its output rate, and its program configuration.
#[derive(Debug, PartialEq)]
struct Shown {
    block: (u32, u8, usize, u64),
    output_rate: Option<u32>,
    program: Option<Program>,
}

impl Shown {
    fn of(decoder: &Decoder) -> Self {
        let b = decoder.block();
        Self {
            block: (b.sample_rate, b.channels, b.len, sampled(b.samples)),
            output_rate: decoder.output_rate(),
            program: decoder.program().cloned(),
        }
    }

    /// Checks a decode against what the decoder showed after the last one (`self`, after
    /// `given` blocks), then keeps what it shows now: a frame that doesn't decode leaves
    /// everything as it was (but the output rate of a stream refused before any block), and a
    /// block keeps the last block's channels unless the program changed.
    fn check(&mut self, decoder: &Decoder, decoded: bool, given: usize) {
        let b = decoder.block();
        let program = decoder.program();
        if !decoded {
            assert_eq!(
                (
                    self.block.0,
                    self.block.1,
                    self.block.2,
                    self.program.as_ref()
                ),
                (b.sample_rate, b.channels, b.len, program)
            );
            assert_eq!(self.block.3, sampled(b.samples));
            // A stream refused before any block has no output rate.
            let rate = decoder.output_rate();
            let refused = given == 0 && decoder.refusal().is_some() && rate.is_none();
            assert!(rate == self.output_rate || refused);
            self.output_rate = rate;
            return;
        }
        if given > 0 && self.program.as_ref() == program {
            assert_eq!(self.block.1, b.channels);
        }
        *self = Self::of(decoder);
    }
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
    let mut given = 0;
    let mut shown = Shown::of(&decoder);
    while let Some(rest) = data.get(at..).filter(|r| r.len() >= 7) {
        let decoded = decoder.decode_adts(rest).map(|(_, used)| used);
        shown.check(&decoder, decoded.is_ok(), given);
        let Ok(used) = decoded else {
            at += 1;
            continue;
        };
        given += 1;
        let block = decoder.block();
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
    let mut no_ps = false;
    let decoder = if pick & 0x80 != 0 {
        let (config, rest) = data.split_at(usize::from(pick & 0x1F).min(data.len()));
        data = rest;
        parse_audio_specific_config(config).ok().and_then(|c| {
            no_ps = c.ps_extension && !c.ps;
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
    let mut given = 0;
    let mut shown = Shown::of(&decoder);
    for _ in 0..64 {
        let Some((&len, rest)) = data.split_first() else {
            break;
        };
        let (frame, rest) = rest.split_at(usize::from(len).min(rest.len()));
        let _ = extensions(core, decoder.configuration(), frame);
        let _ = Program::from_frame(frame);
        let decoded = decoder.decode(frame).is_ok();
        shown.check(&decoder, decoded, given);
        if decoded {
            given += 1;
            let block = decoder.block();
            check(&block, core);
            let channels = usize::from(block.channels);
            let sbr = block.sample_rate != core;
            // A program's channels; with SBR, a single channel's may come as two, unless the
            // config says there's no parametric stereo.
            if let Some(program) = decoder.program() {
                let two = sbr && !no_ps && program.channels() == 1 && channels == 2;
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
