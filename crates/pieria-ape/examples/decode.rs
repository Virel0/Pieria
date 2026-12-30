//! Decodes a Monkey's Audio file to raw PCM on standard output, interleaved: integers as `s32le`
//! shifted up to 32 bits, as ffmpeg's `-f s32le` gives them, and floats as `f32le`:
//! `cargo run --release --example decode -- FILE [threads N] [from SAMPLE]`. Frames decode on as
//! many threads as `Threads::default` gives, or `N`, from sample 0 or `SAMPLE` on.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_ape::{Samples, each_block, read};
use pieria_core::{Error, Limits, Threads};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: decode FILE [threads N] [from SAMPLE]";
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or(usage)?;
    let mut threads = Threads::default();
    let mut from = 0;
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("threads", Some(n)) => threads = Threads::new(n.parse()?),
            ("from", Some(n)) => from = n.parse()?,
            _ => return Err(usage.into()),
        }
    }
    let source = std::fs::File::open(&path)?;
    let limits = Limits::default();
    let file = read(&source, &limits)?;
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut bytes = Vec::new();
    let (mut ints, mut floats) = (Vec::new(), Vec::new());
    each_block(&source, &file, &limits, threads, from, |samples| {
        bytes.clear();
        match samples {
            Samples::Int(b) => {
                let shift = 32 - u32::from(b.bits_per_sample);
                ints.clear();
                b.interleave(&mut ints);
                bytes.extend(ints.iter().flat_map(|s| (s << shift).to_le_bytes()));
            }
            Samples::Float(b) => {
                floats.clear();
                b.interleave(&mut floats);
                bytes.extend(floats.iter().flat_map(|s: &f32| s.to_le_bytes()));
            }
        }
        out.write_all(&bytes).map_err(|_| Error::Thread)?;
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(())
}
