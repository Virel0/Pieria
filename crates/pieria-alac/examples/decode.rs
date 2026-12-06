//! Decodes the first ALAC track of an MP4 or Matroska file to `s32le` on standard output,
//! interleaved, each sample shifted up to 32 bits as ffmpeg's `-f s32le` gives it, without
//! cutting to an edit list: `cargo run --release --example decode -- FILE > out.raw`.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_alac::{Config, Decoder};
use pieria_core::Limits;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: decode FILE")?;
    let file = std::fs::File::open(&path)?;
    let limits = Limits::default();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut bytes = Vec::new();
    let mut write = |decoder: &mut Decoder, frame: &[u8]| -> Result<(), std::io::Error> {
        let Ok(block) = decoder.decode(frame) else {
            return Ok(());
        };
        let channels = usize::from(block.channels);
        let up = 32 - u32::from(block.bits_per_sample);
        bytes.resize(block.len * channels * 4, 0);
        let (slots, _) = bytes.as_chunks_mut::<4>();
        for (c, from) in block.samples.chunks(block.len.max(1)).enumerate() {
            for (to, s) in slots.iter_mut().skip(c).step_by(channels).zip(from) {
                *to = (s << up).to_le_bytes();
            }
        }
        out.write_all(&bytes)
    };
    if let Ok(mkv) = pieria_mkv::read(&file, &limits) {
        let track = mkv
            .tracks
            .iter()
            .find(|t| t.codec_id == "A_ALAC")
            .ok_or("no ALAC track")?;
        let mut decoder = Decoder::new(Config::parse(&track.codec_private)?, limits);
        pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |frame| {
            write(&mut decoder, &frame.data).map_err(|_| pieria_core::Error::Thread)?;
            Ok(ControlFlow::Continue(()))
        })?;
        return Ok(());
    }
    let movie = pieria_mp4::read(&file, &limits)?;
    let (track, atom) = movie
        .tracks
        .iter()
        .find_map(|t| Some((t, t.entries.first()?.atom(b"alac")?)))
        .ok_or("no ALAC track")?;
    let mut decoder = Decoder::new(Config::from_atom(atom)?, limits);
    pieria_mp4::each_sample(&file, &movie, &[track.id], None, &limits, |s| {
        write(&mut decoder, &s.data).map_err(|_| pieria_core::Error::Thread)?;
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(())
}
