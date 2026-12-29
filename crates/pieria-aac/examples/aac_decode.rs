//! Decodes a raw AAC (ADTS) file to PCM on standard output, for comparing with ffmpeg and
//! timing: `decode FILE` writes interleaved 32-bit float little-endian samples in the order
//! the frames code their channels, as `ffmpeg -channel_order coded -i FILE -f f32le -` does.
//! Frames that don't decode are skipped and counted. Writing runs on a second thread.

use std::io::{Read, Write};

use pieria_aac::{Decoder, FloatBlock};
use pieria_headers::aac::parse_adts;

/// Writes `block` into `buffer` from byte `used` on, interleaved as little-endian 32-bit
/// floats, and moves `used` past it. The buffer grows only where it is shorter: a buffer back
/// from the writing thread is written over rather than cleared and zeroed again.
fn interleave(block: &FloatBlock<'_>, buffer: &mut Vec<u8>, used: &mut usize) {
    let channels = usize::from(block.channels);
    let start = *used;
    *used += block.len * channels * 4;
    if buffer.len() < *used {
        buffer.resize(*used, 0);
    }
    let out = buffer.get_mut(start..*used).unwrap_or_default();
    // Stereo, the common case, writes each pair of samples whole, in one pass the compiler
    // can run on vectors, rather than a strided pass per channel.
    if let (2, Some(left), Some(right)) = (channels, block.channel(0), block.channel(1)) {
        let (pairs, _) = out.as_chunks_mut::<8>();
        for ((to, &l), &r) in pairs.iter_mut().zip(left).zip(right) {
            let ([l0, l1, l2, l3], [r0, r1, r2, r3]) = (l.to_le_bytes(), r.to_le_bytes());
            *to = [l0, l1, l2, l3, r0, r1, r2, r3];
        }
        return;
    }
    let (slots, _) = out.as_chunks_mut::<4>();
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
    let (mut pending, mut used) = (Vec::new(), 0);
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
                interleave(&block, &mut pending, &mut used);
                // Sent a quarter of a megabyte at a time, so the threads seldom wait on each other.
                if used >= 1 << 18 {
                    pending.truncate(used);
                    let next = to_fill.try_recv().unwrap_or_default();
                    used = 0;
                    if full.send(std::mem::replace(&mut pending, next)).is_err() {
                        break;
                    }
                }
                frames += 1;
            }
            Err(_) => failed += 1,
        }
        at += header.frame_length.min(rest.len());
    }
    pending.truncate(used);
    let _ = full.send(pending);
    drop(full);
    writer.join().map_err(|_| "the writing thread stopped")??;
    writeln!(std::io::stderr(), "{frames} frames, {failed} failed")?;
    Ok(())
}
