//! Decodes the first Vorbis stream of an Ogg file, or the first Vorbis track of a Matroska or
//! WebM file, to PCM on standard output, for comparing with ffmpeg and timing: `decode FILE
//! [THREADS]` writes interleaved 32-bit float little-endian samples in Vorbis's channel order,
//! as `ffmpeg -i FILE -f f32le -` does in its own order. Packets that don't decode are skipped
//! and counted; Matroska's are decoded on one thread, Ogg's on THREADS (by default as many as
//! `pieria_core::Threads` offers).

use std::io::Write;
use std::ops::ControlFlow;

use pieria_core::audio::FloatBlock;
use pieria_core::{Error, Limits, Threads, read_exact_at};
use pieria_vorbis::{Decoder, ogg};

/// Writes `block` interleaved as little-endian 32-bit floats.
fn write(out: &mut impl Write, block: &FloatBlock<'_>, buffer: &mut Vec<u8>) -> Result<(), Error> {
    let channels = usize::from(block.channels);
    buffer.resize(block.len * channels * 4, 0);
    let (slots, _) = buffer.as_chunks_mut::<4>();
    for c in 0..channels {
        let from = block.channel(c).unwrap_or_default();
        for (to, &s) in slots.iter_mut().skip(c).step_by(channels).zip(from) {
            *to = s.to_le_bytes();
        }
    }
    out.write_all(buffer).map_err(|e| Error::Read {
        at: 0,
        kind: e.kind(),
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("usage: decode FILE [THREADS]")?;
    let threads = match args.next() {
        Some(t) => Threads::new(t.parse()?),
        None => Threads::default(),
    };
    let file = std::fs::File::open(path)?;
    let limits = Limits::default();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let mut buffer = Vec::new();
    let mut magic = [0; 4];
    read_exact_at(&file, 0, &mut magic)?;
    if magic == *b"OggS" {
        let done = ogg::each_block(&file, &limits, threads, |block| {
            write(&mut out, block, &mut buffer)?;
            Ok(ControlFlow::Continue(()))
        })?;
        out.flush()?;
        let (samples, links, refused) = (done.samples, done.links, done.refused);
        writeln!(
            std::io::stderr(),
            "{samples} samples, {links} links, {refused} refused"
        )?;
        return Ok(());
    }
    let mkv = pieria_mkv::read(&file, &limits)?;
    let track = mkv
        .tracks
        .iter()
        .find(|t| t.codec_id == "A_VORBIS")
        .ok_or("no Vorbis track")?;
    let mut decoder = Decoder::from_codec_private(&track.codec_private, &limits)?;
    let (mut packets, mut skipped) = (0u64, 0u64);
    pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |frame| {
        match decoder.decode(&frame.data) {
            Ok(block) => {
                write(&mut out, &block, &mut buffer)?;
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
