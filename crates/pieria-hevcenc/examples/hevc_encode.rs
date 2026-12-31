//! Encodes raw 4:2:0 video to H.265, for checking against decoders and timing:
//! `hevc_encode IN WIDTH HEIGHT FPS QUANTISER OUT [THREADS [EVERY [BETWEEN [BITS [RECON [SPEED]]]]]]`.
//! IN is raw `nv12`, or `p010le` for BITS of 10, as ffmpeg's `-f rawvideo` writes them, or `-`
//! for the standard input, and OUT a byte stream (`.hevc`). FPS is a number or a fraction such
//! as `30000/1001`. QUANTISER is a quantiser, 0 to 51; `TARGET:MOST:BUFFER`, two rates in bits
//! a second and a decoder's buffer in bits; or `cQUALITY`, a constant quality of 0 to 51, or
//! `cQUALITY:MOST:BUFFER`, the same within a cap. THREADS is `default`, as the library chooses, if not
//! given; every count writes the same stream. EVERY asks for a key picture every so many
//! pictures, 0, the default,
//! only at the start. BETWEEN is the most B pictures in a row, 3 if not given. RECON gets the
//! encoder's reconstruction in IN's format, to be compared with a decoder's output byte for
//! byte, unless it is `-`. SPEED is `live` for a stream made as fast as it is played.

use std::fs::File;
use std::io::{BufReader, BufWriter, ErrorKind, Read, Seek, SeekFrom, Write};

use pieria_core::{Limits, Threads};
use pieria_hevcenc::{Cap, Coded, Frame, Rate, Settings, Speed, default_threads, encode};

/// The rate `quality` stands for.
fn rate(quality: &str) -> Result<Rate, Box<dyn std::error::Error>> {
    if let Some(q) = quality.strip_prefix('c') {
        let mut parts = q.split(':');
        let quality = parts.next().unwrap_or("").parse()?;
        let cap = match (parts.next(), parts.next()) {
            (Some(most), Some(buffer)) => Some(Cap {
                most: most.parse()?,
                buffer: buffer.parse()?,
            }),
            _ => None,
        };
        return Ok(Rate::Quality { quality, cap });
    }
    let numbers: Result<Vec<u64>, _> = quality.split(':').map(str::parse).collect();
    match numbers?.as_slice() {
        [qp] => Ok(Rate::Quantiser((*qp).try_into()?)),
        [target, most, buffer] => Ok(Rate::Bits {
            target: *target,
            most: *most,
            buffer: *buffer,
        }),
        _ => Err("QUANTISER is a quantiser or TARGET:MOST:BUFFER".into()),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, width, height, fps, quantiser, output, rest @ ..] = args.as_slice() else {
        let usage = "usage: hevc_encode IN WIDTH HEIGHT FPS QUANTISER OUT \
                     [THREADS [EVERY [BETWEEN [BITS [RECON [SPEED]]]]]]";
        return Err(usage.into());
    };
    let (num, den) = fps.split_once('/').unwrap_or((fps, "1"));
    let recon = rest.get(4).filter(|name| *name != "-");
    let settings = Settings {
        width: width.parse()?,
        height: height.parse()?,
        bit_depth: rest.get(3).map_or(Ok(8), |b| b.parse())?,
        frame_rate: (num.parse()?, den.parse()?),
        rate: rate(quantiser)?,
        between: rest.get(2).map_or(Ok(3), |b| b.parse())?,
        reconstruction: recon.is_some(),
        sample_aspect_ratio: None,
    };
    let threads = match rest.first().map(String::as_str) {
        None | Some("default") => default_threads(),
        Some("free") => Threads::free(),
        Some(n) => Threads::new(n.parse()?),
    };
    let every: u64 = rest.get(1).map_or(Ok(0), |k| k.parse())?;
    let mut input: Box<dyn Read> = match input.as_str() {
        "-" => Box::new(std::io::stdin().lock()),
        name => Box::new(BufReader::new(File::open(name)?)),
    };
    let mut out = BufWriter::new(File::create(output)?);
    let mut recon = recon.map(File::create).transpose()?.map(BufWriter::new);
    let mut write = |coded: Coded| -> std::io::Result<()> {
        out.write_all(&coded.data)?;
        if let (Some(file), Some(picture)) = (&mut recon, &coded.reconstruction) {
            // Pictures come in coding order, and frames go in the order shown.
            file.seek(SeekFrom::Start(coded.number * picture.len() as u64))?;
            file.write_all(picture)?;
        }
        Ok(())
    };
    let bytes = if settings.bit_depth > 8 { 2 } else { 1 };
    let luma = settings.width as usize * settings.height as usize * bytes;
    let mut raw = vec![0; luma * 3 / 2];
    // What went wrong with a file, which isn't the encoder's to report.
    let mut trouble = None;
    encode(settings, threads, &Limits::default(), |encoder| {
        if rest.get(5).is_some_and(|speed| speed == "live") {
            encoder.set_speed(Speed::Live)?;
        }
        for n in 0u64.. {
            match input.read_exact(&mut raw) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
                Err(e) => {
                    trouble = Some(e);
                    break;
                }
            }
            let (y, uv) = raw.split_at(luma);
            encoder.push(&Frame { y, uv }, every > 0 && n % every == 0)?;
            while let Some(coded) = encoder.take() {
                if let Err(e) = write(coded) {
                    trouble = Some(e);
                    return Ok(());
                }
            }
        }
        encoder.finish()?;
        while let Some(coded) = encoder.take() {
            if let Err(e) = write(coded) {
                trouble = Some(e);
                break;
            }
        }
        Ok(())
    })?;
    match trouble {
        Some(e) => Err(e.into()),
        None => Ok(()),
    }
}
