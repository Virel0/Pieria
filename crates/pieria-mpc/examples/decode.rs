//! Decodes a Musepack file to raw PCM on standard output, `f32le`, interleaved:
//! `cargo run --release --example decode -- FILE [SAMPLE]`, from sample 0 or `SAMPLE` on.

use std::io::Write;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits};
use pieria_mpc::{each_block, read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("usage: decode FILE [SAMPLE]")?;
    let from = args.next().map_or(Ok(0), |n| n.parse())?;
    let source = std::fs::File::open(&path)?;
    let limits = Limits::default();
    let file = read(&source, &limits)?;
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut samples = Vec::new();
    each_block(&source, &file, &limits, from, |block| {
        samples.clear();
        block.interleave(&mut samples);
        for sample in &samples {
            out.write_all(&sample.to_le_bytes())
                .map_err(|_| Error::Thread)?;
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(())
}
