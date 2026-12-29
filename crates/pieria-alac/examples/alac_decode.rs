//! Decodes the first ALAC track of an MP4 or Matroska file to `s32le` on standard output,
//! interleaved, each sample shifted up to 32 bits as ffmpeg's `-f s32le` gives it, without
//! cutting to an edit list:
//! `cargo run --release --example alac_decode -- FILE [threads N] > out.raw`. Frames decode on as
//! many threads as `Threads::default` gives, or `N`, while a thread of its own reads them.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_alac::{Block, Config, decode_threaded};
use pieria_core::{Error, Limits, Threads};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: decode FILE [threads N]";
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or(usage)?;
    let threads = match (args.next().as_deref(), args.next()) {
        (None, _) => Threads::default(),
        (Some("threads"), Some(n)) => Threads::new(n.parse()?),
        _ => return Err(usage.into()),
    };
    let file = std::fs::File::open(&path)?;
    let limits = Limits::default();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut bytes = Vec::new();
    let write = |decoded: Result<Block<'_>, Error>| -> Result<ControlFlow<()>, Error> {
        // Frames that don't decode are skipped.
        let Ok(block) = decoded else {
            return Ok(ControlFlow::Continue(()));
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
        out.write_all(&bytes).map_err(|_| Error::Thread)?;
        Ok(ControlFlow::Continue(()))
    };
    let go_on = |more: bool| {
        if more {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    };
    if let Ok(mkv) = pieria_mkv::read(&file, &limits) {
        let track = mkv
            .tracks
            .iter()
            .find(|t| t.codec_id == "A_ALAC")
            .ok_or("no ALAC track")?;
        let config = Config::parse(&track.codec_private)?;
        let read = |send: &mut dyn FnMut(Vec<u8>) -> bool| {
            pieria_mkv::each_frame(&file, &mkv, &[track.number], None, &limits, |frame| {
                Ok(go_on(send(frame.data)))
            })
            .map(|_| ())
        };
        decode_threaded(threads, config, limits, read, write)?;
        return Ok(());
    }
    let movie = pieria_mp4::read(&file, &limits)?;
    let (track, atom) = movie
        .tracks
        .iter()
        .find_map(|t| Some((t, t.entries.first()?.atom(b"alac")?)))
        .ok_or("no ALAC track")?;
    let config = Config::from_atom(atom)?;
    let read = |send: &mut dyn FnMut(Vec<u8>) -> bool| {
        pieria_mp4::each_sample(&file, &movie, &[track.id], None, &limits, |s| {
            Ok(go_on(send(s.data)))
        })
        .map(|_| ())
    };
    decode_threaded(threads, config, limits, read, write)?;
    Ok(())
}
