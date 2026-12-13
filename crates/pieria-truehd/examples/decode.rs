//! Decodes a raw TrueHD file to PCM on standard output, for comparing with ffmpeg and timing:
//! `decode FILE` writes interleaved 24-bit little-endian samples in the decoder's channel order
//! (the frame's speakers, printed on standard error), as `ffmpeg -i FILE -f s24le -` does in its
//! own order. Access units that don't decode are skipped, and counted.

use std::io::{Read, Write};

use pieria_core::Error;
use pieria_truehd::Decoder;

/// How much of the file is read at a time.
const WINDOW: usize = 1 << 16;
/// The longest access unit: a 12-bit length in 16-bit words.
const UNIT: usize = 8192;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: decode FILE")?;
    let mut file = std::fs::File::open(path)?;
    let mut decoder = Decoder::new();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let (mut units, mut skipped) = (0u64, 0u64);
    let mut data = Vec::with_capacity(2 * WINDOW);
    let (mut at, mut ended) = (0, false);
    let mut bytes = Vec::new();
    let mut first_error = None;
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
        let Some(rest) = data.get(at..).filter(|r| r.len() >= 4) else {
            break;
        };
        match decoder.decode(rest) {
            Ok((frame, len)) => {
                let block = frame.block;
                let channels = usize::from(block.channels);
                bytes.resize(block.len * channels * 3, 0);
                // Interleaved a sample at a time, each channel's plane read in order.
                let mut planes: [&[i32]; 8] = [&[]; 8];
                let all = block.samples.chunks_exact(block.len.max(1));
                for (plane, from) in planes.iter_mut().zip(all) {
                    *plane = from;
                }
                let planes = planes.get(..channels).unwrap_or_default();
                let frames = bytes
                    .as_chunks_mut::<3>()
                    .0
                    .chunks_exact_mut(channels.max(1));
                for (i, frame) in frames.enumerate() {
                    for (to, plane) in frame.iter_mut().zip(planes) {
                        let s = plane.get(i).copied().unwrap_or(0);
                        if let Some(low) = s.to_le_bytes().first_chunk::<3>() {
                            *to = *low;
                        }
                    }
                }
                out.write_all(&bytes)?;
                units += 1;
                at += len;
            }
            Err(Error::Truncated { .. }) if ended => break,
            Err(e) => {
                first_error.get_or_insert(e);
                skipped += 1;
                at += 2;
            }
        }
    }
    out.flush()?;
    let mut err = std::io::stderr();
    writeln!(
        err,
        "{units} units, {skipped} skipped; speakers {:?}",
        decoder.speakers()
    )?;
    if let Some(e) = first_error {
        writeln!(err, "first skipped: {e}")?;
    }
    Ok(())
}
