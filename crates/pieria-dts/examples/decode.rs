//! Decodes a raw DTS file to PCM on standard output, for comparing with ffmpeg and timing:
//! `decode FILE [drc SCALE]` writes interleaved 32-bit float little-endian samples in the
//! decoder's channel order (by location, LFE last), as `ffmpeg -i FILE -f f32le -` does in its
//! own order. Frames that don't decode are skipped, from the next sync word on, and counted.

use std::io::{Read, Write};

use pieria_core::Error;
use pieria_dts::{Decoder, Options};

/// How much of the file is read at a time.
const WINDOW: usize = 1 << 16;
/// The most bytes one call can take: a core frame of 16384 bytes and an extension substream of
/// 65536.
const UNIT: usize = 16384 + 65536;
/// The core frame's sync word.
const SYNC: [u8; 4] = [0x7f, 0xfe, 0x80, 0x01];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        return Err("usage: decode FILE [drc SCALE]".into());
    };
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "drc" => options.dynamic_range = args.next().ok_or("drc needs a scale")?.parse()?,
            _ => return Err(format!("unknown argument {arg}").into()),
        }
    }
    let mut file = std::fs::File::open(path)?;
    let mut decoder = Decoder::new(options);
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let (mut frames, mut skipped) = (0u64, 0u64);
    let mut data = Vec::with_capacity(2 * WINDOW);
    let (mut at, mut ended) = (0, false);
    let mut bytes = Vec::new();
    let mut refill = |data: &mut Vec<u8>, at: &mut usize| -> std::io::Result<bool> {
        data.drain(..*at);
        *at = 0;
        let start = data.len();
        data.resize(start + WINDOW, 0);
        let got = file.read(data.get_mut(start..).unwrap_or_default())?;
        data.truncate(start + got);
        Ok(got == 0)
    };
    loop {
        if !ended && data.len() - at < UNIT {
            ended = refill(&mut data, &mut at)?;
            continue;
        }
        let Some(rest) = data.get(at..).filter(|r| r.len() > 3) else {
            break;
        };
        match decoder.decode(rest) {
            Ok((frame, len)) => {
                let audio = frame.audio;
                let channels = usize::from(audio.channels);
                bytes.resize(audio.len * channels * 4, 0);
                let (slots, _) = bytes.as_chunks_mut::<4>();
                for c in 0..channels {
                    let from = audio.channel(c).unwrap_or_default();
                    for (to, &s) in slots.iter_mut().skip(c).step_by(channels).zip(from) {
                        *to = s.to_le_bytes();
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
                while data.get(at..at + 4).is_some_and(|s| s != SYNC) {
                    at += 1;
                }
            }
        }
    }
    out.flush()?;
    writeln!(std::io::stderr(), "{frames} frames, {skipped} skipped")?;
    Ok(())
}
