//! Encodes raw 4:2:0 video to H.264, for checking against decoders and timing:
//! `h264_encode IN WIDTH HEIGHT FPS QUALITY OUT [THREADS [SECONDS [BETWEEN [RECON]]]]`.
//! IN is raw `nv12` as ffmpeg's `-f rawvideo` writes it, or `-` for the standard input, and OUT
//! a byte stream (`.h264`). FPS is a number or a fraction such as `30000/1001`. QUALITY is a
//! quantiser, 0 to 51, or `TARGET:MOST:BUFFER`, two rates in bits a second and a decoder's
//! buffer in bits. THREADS is `default`, as the library chooses, if not given; every count
//! writes the same stream. SECONDS asks for a key picture every so many, 0, the default, only
//! at the start. BETWEEN is the most B pictures in a row, 3 if not given. RECON gets the
//! encoder's reconstruction as `nv12`, to be compared with a decoder's output byte for byte.

use std::fs::File;
use std::io::{BufReader, BufWriter, ErrorKind, Read, Seek, SeekFrom, Write};

use pieria_core::{Limits, Threads};
use pieria_h264enc::{Coded, Frame, Rate, Settings, default_threads, encode};

/// The rate `quality` stands for.
fn rate(quality: &str) -> Result<Rate, Box<dyn std::error::Error>> {
    let numbers: Result<Vec<u64>, _> = quality.split(':').map(str::parse).collect();
    match numbers?[..] {
        [qp] => Ok(Rate::Quantiser(qp.try_into()?)),
        [target, most, buffer] => Ok(Rate::Bits {
            target,
            most,
            buffer,
        }),
        _ => Err("QUALITY is a quantiser or TARGET:MOST:BUFFER".into()),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, width, height, fps, quality, output, rest @ ..] = args.as_slice() else {
        let usage = "usage: h264_encode IN WIDTH HEIGHT FPS QUALITY OUT \
                     [THREADS [SECONDS [BETWEEN [RECON]]]]";
        return Err(usage.into());
    };
    let (num, den) = fps.split_once('/').unwrap_or((fps, "1"));
    let recon = rest.get(3);
    let settings = Settings {
        width: width.parse()?,
        height: height.parse()?,
        frame_rate: (num.parse()?, den.parse()?),
        rate: rate(quality)?,
        between: rest.get(2).map_or(Ok(3), |b| b.parse())?,
        reconstruction: recon.is_some(),
        sample_aspect_ratio: None,
    };
    let threads = match rest.first().map(String::as_str) {
        None | Some("default") => default_threads(),
        Some("free") => Threads::free(),
        Some(n) => Threads::new(n.parse()?),
    };
    let seconds: u64 = rest.get(1).map_or(Ok(0), |k| k.parse())?;
    let (num, den) = settings.frame_rate;
    let key = |n: u64| {
        // The first picture shown at or after each multiple of `seconds`.
        let past = |n: u64| n * u64::from(den) / (seconds * u64::from(num));
        seconds > 0 && n > 0 && past(n) > past(n - 1)
    };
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
    let luma = settings.width as usize * settings.height as usize;
    let mut raw = vec![0; luma * 3 / 2];
    // What went wrong with a file, which isn't the encoder's to report.
    let mut trouble = None;
    encode(settings, threads, &Limits::default(), |encoder| {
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
            encoder.push(&Frame { y, uv }, key(n))?;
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
