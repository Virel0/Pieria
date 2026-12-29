//! Decodes a WavPack file, or the first WavPack track of a Matroska file, to raw PCM on
//! standard output, interleaved: integers as `s32le` shifted up to 32 bits, as ffmpeg's
//! `-f s32le` gives them, and floats as `f32le`:
//! `cargo run --release --example wavpack_decode -- FILE [threads N] [correction WVC]`. A
//! WavPack file's frames decode on as many threads as `Threads::default` gives, or `N`; a
//! Matroska track's on one. A hybrid file decodes with the correction file `WVC` where given, and
//! a hybrid Matroska track with the correction blocks its blocks carry.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Threads};
use pieria_wavpack::{
    Decoder, Frame, MatroskaCorrections, Samples, each_frame_threaded_corrected, matroska_blocks,
};

fn write(out: &mut impl Write, frame: &Frame<'_>, bytes: &mut Vec<u8>) -> std::io::Result<()> {
    let (channels, len) = match frame.samples {
        Samples::Int(b) => (usize::from(b.channels), b.len),
        Samples::Float(b) => (usize::from(b.channels), b.len),
    };
    bytes.resize(len * channels * 4, 0);
    let (slots, _) = bytes.as_chunks_mut::<4>();
    for i in 0..len {
        for c in 0..channels {
            let value = match frame.samples {
                Samples::Int(b) => {
                    let s = b.samples.get(c * len + i).copied().unwrap_or(0);
                    (s << (32 - u32::from(b.bits_per_sample))).to_le_bytes()
                }
                Samples::Float(b) => b
                    .samples
                    .get(c * len + i)
                    .copied()
                    .unwrap_or(0.0)
                    .to_le_bytes(),
            };
            if let Some(slot) = slots.get_mut(i * channels + c) {
                *slot = value;
            }
        }
    }
    out.write_all(bytes)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: decode FILE [threads N] [correction WVC]";
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or(usage)?;
    let mut threads = Threads::default();
    let mut correction = None;
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("threads", Some(n)) => threads = Threads::new(n.parse()?),
            ("correction", Some(c)) => correction = Some(std::fs::File::open(c)?),
            _ => return Err(usage.into()),
        }
    }
    let file = std::fs::File::open(&path)?;
    let limits = Limits::default();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut bytes = Vec::new();
    if let Ok(mkv) = pieria_mkv::read(&file, &limits) {
        let track = mkv
            .tracks
            .iter()
            .find(|t| t.codec_id == "A_WAVPACK4")
            .ok_or("no WavPack track")?;
        let version = match track.codec_private.as_slice() {
            [a, b, ..] => u16::from_le_bytes([*a, *b]),
            _ => 0x410,
        };
        let mut decoder = Decoder::new(limits);
        pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |f| {
            let addition = f.additions.iter().find(|m| m.id == 1);
            let mut corrections = MatroskaCorrections::new(addition.map_or(&[], |m| &m.data));
            for block in matroska_blocks(&f.data, version) {
                let Ok((header, body)) = block else { break };
                let paired = corrections.paired(&header);
                if let Ok(Some(frame)) = decoder.block_corrected(&header, body, paired) {
                    write(&mut out, &frame, &mut bytes).map_err(|_| Error::Thread)?;
                }
            }
            Ok(ControlFlow::Continue(()))
        })?;
        return Ok(());
    }
    let correction = correction
        .as_ref()
        .map(|c| c as &(dyn pieria_core::Source + Sync));
    each_frame_threaded_corrected(&file, correction, &limits, threads, |frame| {
        write(&mut out, frame, &mut bytes).map_err(|_| Error::Thread)?;
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(())
}
