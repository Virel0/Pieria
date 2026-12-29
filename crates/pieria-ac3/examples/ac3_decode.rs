//! Decodes a raw AC-3 or E-AC-3 file to PCM on standard output, for comparing with ffmpeg and
//! timing: `decode FILE [drc SCALE] [heavy] [nodither] [threads N]` writes interleaved 32-bit
//! float little-endian samples in the decoder's channel order (by location, LFE last), as
//! `ffmpeg -i FILE -f f32le -` does in its own order. Frames that don't decode are skipped, from
//! the next sync word on, and counted. Frames decode on as many threads as `Threads::default`
//! gives, or `N`: a reading thread splits the file into frames as the calling thread will walk
//! it, and workers decode them ahead.

use std::io::{Read, Write};
use std::ops::ControlFlow;

use pieria_ac3::{Decoder, Options, decode_threaded, frame_len};
use pieria_core::{Error, Threads};

/// How much of the file is read at a time.
const WINDOW: usize = 1 << 16;
/// The most bytes one call can take: an E-AC-3 frame is at most 4096 bytes, and a stretch of
/// eight programmes of nine substreams each is 72 of them.
const UNIT: usize = 72 * 4096;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: decode FILE [drc SCALE] [heavy] [nodither] [threads N]";
    let path = args.next().ok_or(usage)?;
    let mut options = Options::default();
    let mut threads = Threads::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "drc" => options.dynamic_range = args.next().ok_or("drc needs a scale")?.parse()?,
            "heavy" => options.heavy_compression = true,
            "nodither" => options.dither = false,
            "threads" => threads = Threads::new(args.next().ok_or(usage)?.parse()?),
            _ => return Err(format!("unknown argument {arg}").into()),
        }
    }
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let mut frames = 0u64;
    let mut bytes = Vec::new();
    let mut write = |frame: pieria_ac3::Frame<'_>| -> std::io::Result<()> {
        let audio = frame.audio;
        let channels = usize::from(audio.channels);
        bytes.resize(audio.len * channels * 4, 0);
        match channels {
            1 => interleave::<1>(&audio, &mut bytes),
            2 => interleave::<2>(&audio, &mut bytes),
            3 => interleave::<3>(&audio, &mut bytes),
            4 => interleave::<4>(&audio, &mut bytes),
            5 => interleave::<5>(&audio, &mut bytes),
            6 => interleave::<6>(&audio, &mut bytes),
            7 => interleave::<7>(&audio, &mut bytes),
            8 => interleave::<8>(&audio, &mut bytes),
            _ => {
                let (slots, _) = bytes.as_chunks_mut::<4>();
                for c in 0..channels {
                    let from = audio.channel(c).unwrap_or_default();
                    for (to, &s) in slots.iter_mut().skip(c).step_by(channels).zip(from) {
                        *to = s.to_le_bytes();
                    }
                }
            }
        }
        frames += 1;
        out.write_all(&bytes)
    };
    let skipped = if threads.get() == 1 {
        let mut decoder = Decoder::new(options);
        walk(&path, |_, data| {
            let (frame, len) = decoder.decode(data)?;
            write(frame).map_err(io)?;
            Ok(ControlFlow::Continue(len))
        })?
    } else {
        let reader = |send: &mut dyn FnMut(u64, Vec<u8>) -> bool| {
            walk(&path, |at, data| {
                let len = frame_len(data)?;
                let bytes = data.get(..len).unwrap_or_default().to_vec();
                Ok(if send(at, bytes) {
                    ControlFlow::Continue(len)
                } else {
                    ControlFlow::Break(())
                })
            })
            .map(|_| ())
            .map_err(|_| Error::Thread)
        };
        decode_threaded(threads, options, reader, |threaded| {
            walk(&path, |at, data| {
                let (frame, len) = threaded.decode(at, data)?;
                write(frame).map_err(io)?;
                Ok(ControlFlow::Continue(len))
            })
        })??
    };
    out.flush()?;
    writeln!(std::io::stderr(), "{frames} frames, {skipped} skipped")?;
    Ok(())
}

/// Writes `audio`'s `C` channels into `bytes` interleaved as little-endian 32-bit floats: each
/// sample's place in a frame of `C` fixed when the code is compiled, rather than a strided walk.
fn interleave<const C: usize>(audio: &pieria_core::audio::FloatBlock<'_>, bytes: &mut [u8]) {
    let (frames, _) = bytes.as_chunks_mut::<4>().0.as_chunks_mut::<C>();
    for c in 0..C {
        let from = audio.channel(c).unwrap_or_default();
        for (frame, &s) in frames.iter_mut().zip(from) {
            if let Some(to) = frame.get_mut(c) {
                *to = s.to_le_bytes();
            }
        }
    }
}

fn io(e: std::io::Error) -> Error {
    Error::Read {
        at: 0,
        kind: e.kind(),
    }
}

/// Walks the file at `path` frame by frame: `step` gets each place and the bytes from there on,
/// and says how many bytes the frame there took, or why none did. Where none did, the walk goes
/// on from the next sync word, and counts it as skipped. Returns how many were skipped.
fn walk(
    path: &str,
    mut step: impl FnMut(u64, &[u8]) -> Result<ControlFlow<(), usize>, Error>,
) -> Result<u64, Box<dyn std::error::Error>> {
    let mut file = std::fs::File::open(path)?;
    let mut data = Vec::with_capacity(2 * WINDOW);
    let (mut at, mut start, mut ended, mut skipped) = (0usize, 0u64, false, 0u64);
    let mut fill = |data: &mut Vec<u8>, at: &mut usize, start: &mut u64| {
        data.drain(..*at);
        *start += *at as u64;
        *at = 0;
        let from = data.len();
        data.resize(from + WINDOW, 0);
        let got = file.read(data.get_mut(from..).unwrap_or_default())?;
        data.truncate(from + got);
        Ok::<bool, std::io::Error>(got == 0)
    };
    loop {
        if !ended && data.len() - at < 2 * 4096 {
            ended = fill(&mut data, &mut at, &mut start)?;
            continue;
        }
        let Some(rest) = data.get(at..).filter(|r| r.len() > 1) else {
            break;
        };
        match step(start + at as u64, rest) {
            Ok(ControlFlow::Continue(len)) => at += len,
            Ok(ControlFlow::Break(())) => break,
            Err(Error::Truncated { .. }) if ended => break,
            Err(Error::Truncated { .. }) if rest.len() < UNIT => {
                // The frame's end hasn't been read yet.
                ended = fill(&mut data, &mut at, &mut start)?;
            }
            Err(Error::Read { .. }) => return Err("can't write the output".into()),
            Err(_) => {
                skipped += 1;
                at += 1;
                while data.get(at..at + 2).is_some_and(|s| s != [0x0b, 0x77]) {
                    at += 1;
                }
            }
        }
    }
    Ok(skipped)
}
