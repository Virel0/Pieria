//! Decodes the lossless audio of a raw DTS-HD stream to PCM on standard output, for comparing
//! with ffmpeg and timing: `lossless FILE` writes interleaved 32-bit little-endian integers, each
//! sample in the top bits, in the decoder's channel order (by speaker bit), as
//! `ffmpeg -f dts -i FILE -f s32le -` does in its own order. Frames without lossless audio, or
//! that don't decode, are skipped from the next sync word on and counted; audio over the lossy
//! core is refused, as `pieria_dts::Lossless` says.

use std::io::{Read, Write};

use pieria_core::Error;
use pieria_dts::{Lossless, lossless_data};

/// How much of the file is read at a time.
const WINDOW: usize = 1 << 21;
/// The most bytes one frame can take: a core frame and an extension substream.
const UNIT: usize = 16384 + (1 << 20);

/// Whether `s` starts with a core frame's or an extension substream's sync word.
fn sync(s: &[u8]) -> bool {
    matches!(
        s,
        [0x7F, 0xFE, 0x80, 0x01, ..] | [0x64, 0x58, 0x20, 0x25, ..]
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: lossless FILE")?;
    let mut file = std::fs::File::open(path)?;
    let mut decoder = Lossless::default();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let (mut frames, mut skipped) = (0u64, 0u64);
    let (mut data, mut bytes) = (Vec::with_capacity(2 * WINDOW), Vec::new());
    let (mut at, mut ended) = (0, false);
    loop {
        if !ended && data.len() - at < UNIT {
            data.drain(..at);
            at = 0;
            let start = data.len();
            data.resize(start + WINDOW, 0);
            let got = file.read(data.get_mut(start..).unwrap_or_default())?;
            data.truncate(start + got);
            ended = got == 0;
            continue;
        }
        let Some(rest) = data.get(at..).filter(|r| r.len() > 3) else {
            break;
        };
        let decoded = lossless_data(rest).and_then(|found| {
            let found = found.ok_or(Error::Unsupported {
                at: 0,
                what: "a frame without lossless audio",
            })?;
            let frame = decoder.decode(found.xll, found.one_to_one.unwrap_or(true), None)?;
            Ok((frame, found.size))
        });
        match decoded {
            Ok((frame, len)) => {
                let audio = frame.audio;
                let channels = usize::from(audio.channels);
                let shift = 32 - u32::from(audio.bits_per_sample);
                bytes.resize(audio.len * channels * 4, 0);
                let (slots, _) = bytes.as_chunks_mut::<4>();
                for c in 0..channels {
                    let from = audio.channel(c).unwrap_or_default();
                    for (to, &s) in slots.iter_mut().skip(c).step_by(channels).zip(from) {
                        *to = (s << shift).to_le_bytes();
                    }
                }
                out.write_all(&bytes)?;
                frames += 1;
                at += len;
            }
            Err(Error::Truncated { .. }) if ended => break,
            Err(e) => {
                if skipped == 0 {
                    writeln!(std::io::stderr(), "first skipped frame: {e}")?;
                }
                skipped += 1;
                at += 1;
                while data.get(at..).is_some_and(|s| s.len() > 3 && !sync(s)) {
                    at += 1;
                }
            }
        }
    }
    out.flush()?;
    writeln!(std::io::stderr(), "{frames} frames, {skipped} skipped")?;
    Ok(())
}
