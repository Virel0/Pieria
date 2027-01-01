//! Times the deinterlacer on raw interlaced pictures with each instruction set the processor has:
//!
//!     cargo run --release --features twins --example speed -- woven.nv12 720x576 8 tff [made.nv12]
//!
//! prints the milliseconds a picture takes, the twins' first, and writes what was made of them.

#![allow(clippy::print_stdout, clippy::unwrap_used, reason = "a benchmark")]

use std::time::Instant;

use pieria_core::Limits;
use pieria_deinterlace::{First, Near, Shape, twins};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, size, depth, first, rest @ ..] = args.as_slice() else {
        println!("speed FILE WxH 8|10 tff|bff [OUT]");
        return;
    };
    let (w, h) = size.split_once('x').unwrap();
    let size = [w, h].map(|side| side.parse::<u32>().unwrap());
    let depth = depth.parse().unwrap();
    let first = match first.as_str() {
        "tff" => First::Top,
        _ => First::Bottom,
    };
    let [w, h] = size.map(|side| side as usize);
    let bytes = (w * h + 2 * w.div_ceil(2) * h.div_ceil(2)) * if depth == 8 { 1 } else { 2 };
    let all = std::fs::read(file).unwrap();
    let pictures: Vec<&[u8]> = all.chunks_exact(bytes).collect();
    for mut made in twins::deinterlacers(&Limits::default()) {
        let (mut out, mut whole, mut written) = (Vec::new(), 0, Vec::new());
        let started = Instant::now();
        for (n, now) in pictures.iter().enumerate() {
            let near = match n.checked_sub(1).and_then(|before| pictures.get(before)) {
                Some(before) => Near::Before(*before),
                None => pictures
                    .get(1)
                    .map_or(Near::Alone, |next| Near::After(*next)),
            };
            let shape = Shape { size, depth };
            let changed = made.picture(shape, (now, first), near, &mut out).unwrap();
            whole += usize::from(!changed);
            if !rest.is_empty() {
                written.extend_from_slice(if changed { &out } else { now });
            }
        }
        let each = started.elapsed().as_secs_f64() * 1000.0 / pictures.len() as f64;
        println!(
            "{each:.3} ms a picture, {whole} of {} whole",
            pictures.len()
        );
        if let Some(file) = rest.first() {
            std::fs::write(file, &written).unwrap();
        }
    }
}
