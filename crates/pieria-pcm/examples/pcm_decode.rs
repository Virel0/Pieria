//! Decodes a WAV or AIFF file to raw PCM on standard output, for comparing with ffmpeg and
//! timing: `decode FILE` writes interleaved little-endian samples, integers as signed 32-bit
//! shifted up to fill 32 bits, as `ffmpeg -i FILE -f s32le -` does, and floats as 32-bit floats,
//! as `-f f32le` does.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits};
use pieria_pcm::{Audio, each_block, read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(path) = std::env::args_os().nth(1) else {
        return Err("usage: decode FILE".into());
    };
    let source = std::fs::File::open(path)?;
    let limits = Limits::default();
    let file = read(&source, &limits)?;
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let mut bytes = Vec::new();
    let frames = each_block(&source, &file, &limits, |block| {
        let channels = usize::from(file.channels);
        bytes.resize(block.len() * channels * 4, 0);
        let (slots, _) = bytes.as_chunks_mut::<4>();
        for c in 0..channels {
            let slots = slots
                .chunks_exact_mut(channels)
                .filter_map(|frame| frame.get_mut(c));
            match block {
                Audio::Int(block) => {
                    let shift = 32 - u32::from(block.bits_per_sample);
                    let from = block.channel(c).unwrap_or_default();
                    for (to, &s) in slots.zip(from) {
                        *to = (s << shift).to_le_bytes();
                    }
                }
                Audio::Float(block) => {
                    let from = block.channel(c).unwrap_or_default();
                    for (to, &s) in slots.zip(from) {
                        *to = s.to_le_bytes();
                    }
                }
            }
        }
        out.write_all(&bytes).map_err(|e| Error::Read {
            at: 0,
            kind: e.kind(),
        })?;
        Ok(ControlFlow::Continue(()))
    })?;
    out.flush()?;
    writeln!(std::io::stderr(), "{frames} samples per channel")?;
    Ok(())
}
