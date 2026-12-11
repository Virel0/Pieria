//! Lists an AVI file's data chunks, one a line, for comparing with `ffprobe -show_packets`:
//! `packets FILE` prints each chunk's stream, time in its stream's ticks, size in bytes and `K`
//! for a keyframe or `-`, as `tests/files/make.sh` lists ffprobe's packets, then where the index
//! came from.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_core::Limits;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: packets FILE")?;
    let file = std::fs::File::open(path)?;
    let limits = Limits::default();
    let avi = pieria_avi::read(&file, &limits)?;
    let index = pieria_avi::read_index(&file, &avi, &limits)?;
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let all: Vec<usize> = (0..avi.streams.len()).collect();
    let mut failed = None;
    pieria_avi::each_chunk(&file, &avi, &index, &all, 0, &limits, |c| {
        let key = if c.keyframe { "K" } else { "-" };
        if let Err(e) = writeln!(out, "{} {} {} {key}", c.stream, c.time, c.data.len()) {
            failed = Some(e);
            return Ok(ControlFlow::Break(()));
        }
        Ok(ControlFlow::Continue(()))
    })?;
    if let Some(e) = failed {
        return Err(e.into());
    }
    writeln!(out, "index {:?}", index.kind)?;
    Ok(())
}
