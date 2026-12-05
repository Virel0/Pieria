//! Decodes the first Vorbis track of a Matroska or WebM file to PCM on standard output, for
//! comparing with ffmpeg and timing: `decode FILE` writes interleaved 32-bit float
//! little-endian samples in Vorbis's channel order, as `ffmpeg -i FILE -f f32le -` does in its
//! own order. Packets that don't decode are skipped and counted.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_vorbis::Decoder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: decode FILE")?;
    let file = std::fs::File::open(path)?;
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&file, &limits)?;
    let track = mkv
        .tracks
        .iter()
        .find(|t| t.codec_id == "A_VORBIS")
        .ok_or("no Vorbis track")?;
    let mut decoder = Decoder::from_codec_private(&track.codec_private, &limits)?;
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let (mut packets, mut skipped) = (0u64, 0u64);
    let mut bytes = Vec::new();
    let mut interleaved = Vec::new();
    pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |frame| {
        match decoder.decode(&frame.data) {
            Ok(block) => {
                interleaved.clear();
                block.interleave(&mut interleaved);
                bytes.resize(interleaved.len() * 4, 0);
                for (to, s) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(&interleaved) {
                    *to = s.to_le_bytes();
                }
                out.write_all(&bytes)
                    .map_err(|e| pieria_core::Error::Read {
                        at: 0,
                        kind: e.kind(),
                    })?;
                packets += 1;
            }
            Err(_) => skipped += 1,
        }
        Ok(ControlFlow::Continue(()))
    })?;
    out.flush()?;
    writeln!(std::io::stderr(), "{packets} packets, {skipped} skipped")?;
    Ok(())
}
