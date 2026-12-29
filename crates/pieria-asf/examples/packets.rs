//! Lists an ASF file's frames, one a line, for comparing with `ffprobe -show_packets`:
//! `packets FILE` prints each frame's stream, time in milliseconds, size in bytes, the place of
//! the data packet it starts in and `K` for a keyframe or `_`, as `tests/files/make.sh` lists
//! ffprobe's packets.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_core::Limits;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: packets FILE")?;
    let file = std::fs::File::open(path)?;
    let limits = Limits::default();
    let asf = pieria_asf::read(&file, &limits)?;
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let all: Vec<usize> = (0..asf.streams.len()).collect();
    let mut failed = None;
    pieria_asf::each_frame(&file, &asf, &all, 0, &limits, |f| {
        let key = if f.keyframe { "K" } else { "_" };
        let (stream, time, size, at) = (f.stream, f.time, f.data.len(), f.offset);
        if let Err(e) = writeln!(out, "{stream} {time} {size} {at} {key}") {
            failed = Some(e);
            return Ok(ControlFlow::Break(()));
        }
        Ok(ControlFlow::Continue(()))
    })?;
    if let Some(e) = failed {
        return Err(e.into());
    }
    out.flush()?;
    Ok(())
}
