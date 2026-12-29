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

use std::io::{Read, Write};

use pieria_core::{Limits, Threads};
use pieria_vp9::{Frame, decode_threaded, default_threads};

type Failure = Box<dyn std::error::Error>;

/// The next chunk of an IVF file, into `chunk`: false at the file's end.
fn next_chunk(file: &mut impl Read, chunk: &mut Vec<u8>) -> Result<bool, Failure> {
    let mut header = [0; 12];
    if file.read_exact(&mut header).is_err() {
        return Ok(false);
    }
    let size = u32::from_le_bytes(header[..4].try_into()?) as usize;
    chunk.resize(size, 0);
    file.read_exact(chunk)?;
    Ok(true)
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
    let mut file = std::io::BufReader::new(std::fs::File::open(&args[1])?);
    let mut header = [0; 32];
    file.read_exact(&mut header)?;
    if !header.starts_with(b"DKIF") {
        return Err("not an IVF file".into());
    }
    let to = if args[2] == "none" {
        "/dev/null"
    } else {
        &args[2]
    };
    let mut out = std::io::BufWriter::new(std::fs::File::create(to)?);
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
    let limits = Limits {
        max_allocation: 1 << 30,
        ..Limits::default()
    };
    // The threads to decode on: PIERIA_THREADS, or as many as the decoder would choose.
    let threads = std::env::var("PIERIA_THREADS")
        .map_or(default_threads(), |n| Threads::new(n.parse().unwrap()));
    let mut chunk = Vec::new();
    decode_threaded(threads, limits, |decoder| {
        while next_chunk(&mut file, &mut chunk).unwrap() {
            if let Err(e) = decoder.push(&chunk, &mut sink) {
                eprintln!("refused: {e}");
                break;
            }
        }
        let _ = decoder.finish(&mut sink);
        eprintln!("{:?}", decoder.stats());
        if args.len() > 3 && !sizes {
            for &tool in pieria_vp9::Tool::ALL {
                eprintln!("tool {tool:?} {}", decoder.tool_count(tool));
            }
        }
    })?;
    Ok(())
}
