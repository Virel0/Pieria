//! Decodes a VP9 stream to raw planar samples, to compare with another decoder's output:
//! `yuv IN OUT` reads IN, an IVF file, and writes each frame shown to OUT (nowhere for `none`) as its Y, U and V
//! planes, a byte a sample at 8 bits and two bytes, little endian, above. A third argument
//! `sizes` makes it list each frame's size, and any other makes it list how often each coding tool was used, which a debug build counts.

#![allow(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::print_stderr,
    reason = "a tool the tests' scripts run on files they have just made, which may stop at the first surprise"
)]

use std::io::Write;

use pieria_core::Limits;
use pieria_vp9::{Decoder, Frame};

type Failure = Box<dyn std::error::Error>;

/// The chunks of an IVF file.
fn chunks(data: &[u8]) -> Result<Vec<&[u8]>, Failure> {
    if !data.starts_with(b"DKIF") {
        return Err("not an IVF file".into());
    }
    let mut at = usize::from(u16::from_le_bytes([data[6], data[7]]));
    let mut out = Vec::new();
    while at + 12 <= data.len() {
        let size = u32::from_le_bytes(data[at..at + 4].try_into()?) as usize;
        out.push(&data[at + 12..at + 12 + size]);
        at += 12 + size;
    }
    Ok(out)
}

/// A frame's samples as planes: NV12 or its 16-bit kind taken apart.
fn planar(frame: &Frame<'_>) -> Vec<u8> {
    let bytes = if frame.bit_depth > 8 { 2 } else { 1 };
    let (w, h) = (frame.size[0] as usize, frame.size[1] as usize);
    let luma = w * h * bytes;
    let mut out = Vec::with_capacity(frame.data.len());
    let down = 16 - u32::from(frame.bit_depth);
    let mut put = |s: &[u8]| {
        if bytes == 1 {
            out.push(s[0]);
        } else {
            out.extend_from_slice(&(u16::from_le_bytes([s[0], s[1]]) >> down).to_le_bytes());
        }
    };
    frame.data[..luma].chunks_exact(bytes).for_each(&mut put);
    for plane in 0..2 {
        for pair in frame.data[luma..].chunks_exact(2 * bytes) {
            put(&pair[plane * bytes..(plane + 1) * bytes]);
        }
    }
    out
}

fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&args[1])?;
    let to = if args[2] == "none" {
        "/dev/null"
    } else {
        &args[2]
    };
    let mut out = std::io::BufWriter::new(std::fs::File::create(to)?);
    let mut decoder = Decoder::new(&Limits {
        max_allocation: 1 << 30,
        ..Limits::default()
    });
    let sizes = args.get(3).is_some_and(|a| a == "sizes");
    let mut sink = |frame: &Frame<'_>| {
        if sizes {
            eprintln!(
                "frame {} {} {}",
                frame.size[0], frame.size[1], frame.bit_depth
            );
        }
        // Nothing to write to: the decoder alone, for timing it.
        if args[2] == "none" {
            return Ok(());
        }
        out.write_all(&planar(frame))
    };
    for chunk in chunks(&data)? {
        if let Err(e) = decoder.push(chunk, &mut sink) {
            eprintln!("refused: {e}");
            break;
        }
    }
    drop(sink);
    eprintln!("{:?}", decoder.stats());
    if args.len() > 3 && !sizes {
        for &tool in pieria_vp9::Tool::ALL {
            eprintln!("tool {tool:?} {}", decoder.tool_count(tool));
        }
    }
    Ok(())
}
