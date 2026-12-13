//! Encodes raw 4:2:0 video to AV1 key frames, for checking against decoders and timing:
//! `av1_encode IN WIDTH HEIGHT BITS QUANTIZER OUT [RECON]`. IN is raw `yuv420p` (8 bits) or
//! `yuv420p10le` (10 bits), as ffmpeg's `-f rawvideo` writes it. OUT is written as IVF if its
//! name ends in `.ivf`, else as a plain OBU stream (the low overhead format, `.obu`). RECON, if
//! given, gets the encoder's reconstruction in IN's format, for comparing with a decoder's
//! output byte for byte.

use std::io::{Read, Write};

use pieria_av1enc::{Encoder, Picture, Settings, ivf_frame_header, ivf_header};
use pieria_core::Limits;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, width, height, bits, quantizer, output, rest @ ..] = args.as_slice() else {
        return Err("usage: av1_encode IN WIDTH HEIGHT BITS QUANTIZER OUT [RECON]".into());
    };
    let settings = Settings {
        width: width.parse()?,
        height: height.parse()?,
        bit_depth: bits.parse()?,
        quantizer: quantizer.parse()?,
    };
    let encoder = Encoder::new(settings, &Limits::default())?;
    let (w, h) = (settings.width as usize, settings.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let wide = settings.bit_depth > 8;
    let frame_bytes = (w * h + 2 * cw * ch) * if wide { 2 } else { 1 };
    let mut data = Vec::new();
    std::fs::File::open(input)?.read_to_end(&mut data)?;
    let frames: Vec<&[u8]> = data.chunks_exact(frame_bytes).collect();
    let ivf = output.ends_with(".ivf");
    let header = if ivf {
        let count = u32::try_from(frames.len())?;
        let header = ivf_header(settings.width, settings.height, 25, 1, count);
        Some(header.ok_or("IVF holds sizes up to 65535 x 65535: write an .obu file instead")?)
    } else {
        None
    };
    let mut out = std::io::BufWriter::new(std::fs::File::create(output)?);
    let mut recon = rest
        .first()
        .map(std::fs::File::create)
        .transpose()?
        .map(std::io::BufWriter::new);
    if let Some(header) = header {
        out.write_all(&header)?;
    }
    for (n, raw) in frames.iter().enumerate() {
        let samples: Vec<u16> = if wide {
            raw.as_chunks::<2>()
                .0
                .iter()
                .map(|&b| u16::from_le_bytes(b))
                .collect()
        } else {
            raw.iter().map(|&b| u16::from(b)).collect()
        };
        let (y, chroma) = samples.split_at(w * h);
        let (u, v) = chroma.split_at(cw * ch);
        let coded = encoder.encode(&Picture { y, u, v })?;
        if ivf {
            out.write_all(&ivf_frame_header(
                u32::try_from(coded.data.len())?,
                n as u64,
            ))?;
        }
        out.write_all(&coded.data)?;
        if let Some(recon) = recon.as_mut() {
            for plane in &coded.reconstruction {
                for &s in plane {
                    if wide {
                        recon.write_all(&s.to_le_bytes())?;
                    } else {
                        recon.write_all(&[s as u8])?;
                    }
                }
            }
        }
    }
    out.flush()?;
    if let Some(mut recon) = recon {
        recon.flush()?;
    }
    Ok(())
}
