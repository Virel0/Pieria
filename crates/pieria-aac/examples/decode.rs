//! Decodes a raw AAC (ADTS) file to PCM on standard output, for comparing with ffmpeg and
//! timing: `decode FILE` writes interleaved 32-bit float little-endian samples in the order
//! the frames code their channels, as `ffmpeg -channel_order coded -i FILE -f f32le -` does.
//! Frames that don't decode are skipped and counted. Writing runs on a second thread.

use std::io::{Read, Write};

use pieria_aac::{Decoder, FloatBlock};
use pieria_headers::aac::parse_adts;

/// Appends `block` to `buffer`, interleaved as little-endian 32-bit floats.
fn interleave(block: &FloatBlock<'_>, buffer: &mut Vec<u8>) {
    let channels = usize::from(block.channels);
    let start = buffer.len();
    buffer.resize(start + block.len * channels * 4, 0);
    let (slots, _) = buffer
        .get_mut(start..)
        .unwrap_or_default()
        .as_chunks_mut::<4>();
    for c in 0..channels {
        let from = block.channel(c).unwrap_or_default();
        for (to, &s) in slots.iter_mut().skip(c).step_by(channels).zip(from) {
            *to = s.to_le_bytes();
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: decode FILE")?;
    let mut file = std::fs::File::open(path)?;
    // Writing runs on a thread of its own, pipelined with decoding, as `docs/decisions/threads.md`
    // allows; buffers go back and forth so none is allocated past the first few.
    let (full, to_write) = std::sync::mpsc::sync_channel::<Vec<u8>>(8);
    let (empty, to_fill) = std::sync::mpsc::channel::<Vec<u8>>();
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        let stdout = std::io::stdout();
        let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
        for buffer in to_write {
            out.write_all(&buffer)?;
            let _ = empty.send(buffer);
        }
        out.flush()
    });
    let (mut frames, mut failed) = (0u64, 0u64);
    let (mut data, mut at, mut end) = (Vec::new(), 0, false);
    let mut decoder: Option<Decoder> = None;
    let mut pending = Vec::new();
    loop {
        // Keep at least one whole frame (at most 8191 bytes) ahead, reading 64 KiB at a time.
        if !end && data.len() - at < 8192 {
            data.drain(..at);
            at = 0;
            let mut chunk = vec![0u8; 1 << 16];
            let got = file.read(&mut chunk)?;
            end = got == 0;
            data.extend_from_slice(chunk.get(..got).unwrap_or_default());
            continue;
        }
        let rest = data.get(at..).unwrap_or_default();
        if rest.len() < 7 {
            break;
        }
        let Ok(header) = parse_adts(rest) else {
            at += 1;
            continue;
        };
        if decoder.is_none() {
            decoder = Some(Decoder::from_adts(&header)?);
        }
        let Some(d) = decoder.as_mut() else { break };
        match d.decode_adts(rest) {
            Ok((block, _)) => {
                interleave(&block, &mut pending);
                // Sent a quarter of a megabyte at a time, so the threads seldom wait on each other.
                if pending.len() >= 1 << 18 {
                    let next = to_fill.try_recv().map(|mut b| {
                        b.clear();
                        b
                    });
                    if full
                        .send(std::mem::replace(&mut pending, next.unwrap_or_default()))
                        .is_err()
                    {
                        break;
                    }
                }
                frames += 1;
            }
            Err(_) => failed += 1,
        }
        at += header.frame_length.min(rest.len());
    }
    let _ = full.send(pending);
    drop(full);
    writer.join().map_err(|_| "the writing thread stopped")??;
    writeln!(std::io::stderr(), "{frames} frames, {failed} failed")?;
    Ok(())
}
