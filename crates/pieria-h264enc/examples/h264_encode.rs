//! Encodes raw 4:2:0 video to H.264, for checking against decoders and timing:
//! `h264_encode IN WIDTH HEIGHT FPS QP OUT [THREADS [KEY_INTERVAL [RECON]]]`.
//! IN is raw `nv12` as ffmpeg's `-f rawvideo` writes it, OUT a byte stream (`.h264`). FPS is a
//! number or a fraction such as `30000/1001`. THREADS is `default`, as the library chooses, if
//! not given; every count writes the same stream. KEY_INTERVAL puts a key picture every so many,
//! 0, the default, only at the start. RECON gets the encoder's reconstruction as `nv12`, to be
//! compared with a decoder's output byte for byte.

use std::fs::File;
use std::io::{BufReader, BufWriter, ErrorKind, Read, Write};

use pieria_core::{Limits, Threads};
use pieria_h264enc::{Coded, Frame, Settings, encode};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, width, height, fps, qp, output, rest @ ..] = args.as_slice() else {
        let usage =
            "usage: h264_encode IN WIDTH HEIGHT FPS QP OUT [THREADS [KEY_INTERVAL [RECON]]]";
        return Err(usage.into());
    };
    let (num, den) = fps.split_once('/').unwrap_or((fps, "1"));
    let recon = rest.get(2);
    let settings = Settings {
        width: width.parse()?,
        height: height.parse()?,
        frame_rate: (num.parse()?, den.parse()?),
        qp: qp.parse()?,
        reconstruction: recon.is_some(),
    };
    let threads = match rest.first().map(String::as_str) {
        None | Some("default") => Threads::default(),
        Some("free") => Threads::free(),
        Some(n) => Threads::new(n.parse()?),
    };
    let interval: u64 = rest.get(1).map_or(Ok(0), |k| k.parse())?;
    let mut input = BufReader::new(File::open(input)?);
    let mut out = BufWriter::new(File::create(output)?);
    let mut recon = recon.map(File::create).transpose()?.map(BufWriter::new);
    let mut write = |coded: Coded| -> std::io::Result<()> {
        out.write_all(&coded.data)?;
        if let (Some(file), Some(picture)) = (&mut recon, &coded.reconstruction) {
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
            encoder.push(&Frame { y, uv }, interval > 0 && n % interval == 0)?;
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
