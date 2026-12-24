//! Decodes an AV1 stream to raw planar samples, to compare with another decoder's output:
//! `yuv IN OUT` reads IN, an IVF file or a stream of OBUs in the low overhead format, and
//! writes each frame shown to OUT as its Y, U and V planes (Y alone for monochrome), a byte a
//! sample at 8 bits and two bytes, little endian, at 10.

#![allow(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a tool the tests' scripts run on files they have just made, which may stop at the first surprise"
)]

use std::io::Write;

use pieria_av1dec::{Decoder, Frame};
use pieria_core::Limits;
use pieria_headers::av1::temporal_units;

type Failure = Box<dyn std::error::Error>;

/// The temporal units of an IVF file, or of a bare OBU stream.
fn units<'a>(data: &'a [u8], limits: &Limits) -> Result<Vec<&'a [u8]>, Failure> {
    if !data.starts_with(b"DKIF") {
        return Ok(temporal_units(data, limits)?);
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

/// A frame's samples as planes: NV12 or P010 taken apart.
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
    if frame.monochrome {
        return out;
    }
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
    let mut out = std::io::BufWriter::new(std::fs::File::create(&args[2])?);
    let limits = Limits::default();
    let mut decoder = Decoder::new(&limits);
    if let Some(point) = std::env::var("AV1_OPPOINT")
        .ok()
        .and_then(|p| p.parse().ok())
    {
        decoder.set_operating_point(point);
    }
    if std::env::var_os("AV1_NO_GRAIN").is_some() {
        decoder.set_film_grain(false);
    }
    let mut sink = |frame: &Frame<'_>| out.write_all(&planar(frame));
    for unit in units(&data, &limits)? {
        decoder.push(unit, &mut sink)?;
    }
    decoder.finish(&mut sink)?;
    let stats = decoder.stats();
    std::io::stderr().write_all(format!("{stats:?}\n").as_bytes())?;
    #[cfg(debug_assertions)]
    if std::env::var_os("AV1_TOOLS").is_some() {
        for &tool in pieria_av1dec::Tool::ALL {
            let line = format!("TOOL {tool:?} {}\n", decoder.tool_count(tool));
            std::io::stderr().write_all(line.as_bytes())?;
        }
    }
    Ok(())
}
