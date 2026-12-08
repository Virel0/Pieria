//! Reads any bytes as AAC in LATM: as a run of LOAS frames, each element read with its config
//! in it, and as a config given apart (its length the first byte) followed by elements cut by
//! a length byte each, as Matroska's `A_MS/ACM` private data would give a config; each payload
//! is decoded by a decoder the first config makes. Nothing panics, a payload is never longer
//! than its element, an element read gives the config in force, and every frame decoded gives
//! 1024 samples a channel, or 2048 with SBR.
//!
//! Then the input damages a valid LATM stream (`pieria-audio`'s `aac-latm.ts`, its LOAS
//! frames): its first two bytes say where, its third how (bytes flipped, written over, put in
//! or taken out), the rest with what. The damaged frames go into a transport stream, which the
//! audio jobs decode: a decode that ends well gives at least as many blocks as there were
//! whole frames before the damage.

#![no_main]

use std::ops::ControlFlow;
use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_ts::{Codec, Frame, StreamSetup, Writer};
use pieria_aac::{Decoder, FRAME};
use pieria_headers::latm::{
    Demuxer, loas_elements, stream_config, parse_stream_mux_config, wave_format_config,
};

/// Reads `elements` with `demuxer`, decoding each payload with a decoder its first config
/// makes.
fn read<'a>(mut demuxer: Demuxer, in_band: bool, elements: impl Iterator<Item = &'a [u8]>) {
    let mut decoder: Option<Decoder> = None;
    for element in elements {
        let Ok(payload) = demuxer.element(element, in_band) else {
            continue;
        };
        assert!(payload.data.len() <= element.len());
        let (data, config) = (payload.data.to_vec(), payload.config);
        assert_eq!(demuxer.config().copied(), Some(config));
        if decoder.is_none() {
            decoder = Decoder::from_config(&config.audio).ok();
        }
        let Some(d) = decoder.as_mut() else {
            continue;
        };
        if let Ok(block) = d.decode(&data) {
            assert!(block.len == FRAME || block.len == 2 * FRAME);
            assert_eq!(block.samples.len(), block.len * usize::from(block.channels));
        }
    }
}

/// The LOAS frames of the valid stream.
fn clean() -> &'static [Vec<u8>] {
    static FRAMES: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    FRAMES.get_or_init(|| {
        let ts: &[u8] = include_bytes!("../../crates/pieria-audio/tests/files/aac-latm.ts");
        let limits = Limits::default();
        let Ok(read) = pieria_ts::read(ts, &limits) else {
            return Vec::new();
        };
        let mut data = Vec::new();
        let _ = pieria_ts::each_payload(ts, &read, 0x100, &limits, |p| {
            data.extend_from_slice(&p.data);
            Ok(ControlFlow::Continue(()))
        });
        let mut rest = data.as_slice();
        let mut frames = Vec::new();
        while let Ok(f) = pieria_headers::latm::parse_loas(rest) {
            frames.push(rest.get(..f.len).unwrap_or_default().to_vec());
            rest = rest.get(f.len..).unwrap_or_default();
        }
        frames
    })
}

/// Damages the valid stream as `data` says, decodes it from a transport stream, and checks
/// what a decode that ends well gives.
fn damaged(data: &[u8]) {
    let frames = clean();
    let [a, b, how, with @ ..] = data else {
        return;
    };
    let mut stream: Vec<u8> = frames.concat();
    let at = usize::from(u16::from_be_bytes([*a, *b])) % stream.len().max(1);
    match how % 4 {
        0 => stream.iter_mut().skip(at).zip(with).for_each(|(s, w)| *s ^= w),
        1 => stream.iter_mut().skip(at).zip(with).for_each(|(s, w)| *s = *w),
        2 => {
            stream.splice(at..at, with.iter().copied());
        }
        _ => {
            let end = at.saturating_add(usize::from(with.first().copied().unwrap_or(1)));
            stream.drain(at..end.min(stream.len()));
        }
    }
    // Whole frames before the damage.
    let mut end = 0;
    let before = frames
        .iter()
        .take_while(|f| {
            end += f.len();
            end <= at
        })
        .count();
    // The damaged bytes, cut where the valid frames were, into a transport stream.
    let Ok(mut writer) = Writer::new(&[StreamSetup {
        pid: 0x100,
        codec: Codec::AacLatm,
        language: None,
    }]) else {
        return;
    };
    let mut ts = Vec::new();
    writer.start_chunk(&mut ts);
    let mut rest = stream.as_slice();
    for (i, f) in frames.iter().enumerate() {
        let last = i + 1 == frames.len();
        let take = if last { rest.len() } else { f.len().min(rest.len()) };
        let (chunk, after) = rest.split_at(take);
        rest = after;
        let time = i64::try_from(i).unwrap_or(0) * 1024 * 90_000 / 44_100;
        let frame = Frame {
            stream: 0,
            pts: time,
            dts: time,
            keyframe: true,
            data: chunk,
        };
        if chunk.is_empty() || writer.write_frame(&frame, &mut ts).is_err() {
            return;
        }
    }
    writer.end_chunk(&mut ts);
    let mut blocks = 0;
    let done = pieria_audio::each_block(ts.as_slice(), None, &Limits::default(), |_, _| {
        blocks += 1;
        Ok(ControlFlow::Continue(()))
    });
    if done.is_ok() {
        assert!(blocks >= before, "{blocks} blocks, {before} frames before the damage");
    }
}

fuzz_target!(|data: &[u8]| {
    damaged(data);
    let found = stream_config(loas_elements(data));
    read(Demuxer::new(), true, loas_elements(data));
    if let Some(config) = found {
        read(Demuxer::with_config(config), true, loas_elements(data));
    }
    let _ = wave_format_config(data);
    let Some((&n, rest)) = data.split_first() else {
        return;
    };
    let Some((config, mut rest)) = rest.split_at_checked(usize::from(n)) else {
        return;
    };
    let Ok(config) = parse_stream_mux_config(config) else {
        return;
    };
    let elements = std::iter::from_fn(move || {
        let (&len, after) = rest.split_first()?;
        let (element, after) = after.split_at_checked(usize::from(len))?;
        rest = after;
        Some(element)
    });
    read(Demuxer::with_config(config), false, elements);
});
