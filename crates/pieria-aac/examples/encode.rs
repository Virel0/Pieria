//! Encodes PCM to an ADTS stream (a raw `.aac` file), for comparing with other encoders and
//! timing: `encode RATE CHANNELS cbr KBPS|abr KBPS|q QUALITY|default [threads N]` reads
//! interleaved 32-bit float little-endian samples, in the order the frames code their channels,
//! from standard input and writes the frames to standard output; `threads` codes on N threads
//! (one by default).

use std::io::{Read, Write};

use pieria_aac::encoder::{Encoder, Rate, Settings};
use pieria_core::audio::FloatBlock;
use pieria_core::{Limits, Threads};

/// Samples per channel read at a time.
const CHUNK: usize = 4096;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = "usage: encode RATE CHANNELS cbr KBPS|abr KBPS|q QUALITY|default [threads N]";
    let [rate, channels, kind, rest @ ..] = args.as_slice() else {
        return Err(usage.into());
    };
    let channels: u8 = channels.parse()?;
    let mut settings = Settings::new(rate.parse()?, channels);
    let mut rest = rest.iter();
    let mut value =
        || -> Result<u32, Box<dyn std::error::Error>> { Ok(rest.next().ok_or(usage)?.parse()?) };
    settings.rate = match kind.as_str() {
        "cbr" => Rate::Constant(value()? * 1000),
        "abr" => Rate::Average(value()? * 1000),
        "q" => Rate::Quality(u8::try_from(value()?)?),
        "default" => settings.rate,
        _ => return Err(usage.into()),
    };
    let mut threads = Threads::ONE;
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "threads" => threads = Threads::new(rest.next().ok_or(usage)?.parse()?),
            _ => return Err(usage.into()),
        }
    }
    let channels = usize::from(channels);
    let mut encoder = Encoder::with_threads(settings, &Limits::default(), threads)?.adts();
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::with_capacity(1 << 20, stdout.lock());
    let mut input = std::io::stdin().lock();
    let mut bytes = vec![0u8; CHUNK * channels * 4];
    let mut planar = vec![0f32; CHUNK * channels];
    let mut write = |frame: &[u8]| {
        out.write_all(frame).map_err(|e| pieria_core::Error::Read {
            at: 0,
            kind: e.kind(),
        })
    };
    loop {
        let mut filled = 0;
        while filled < bytes.len() {
            let n = input.read(bytes.get_mut(filled..).unwrap_or_default())?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        let len = filled / 4 / channels;
        if len == 0 {
            break;
        }
        for (i, sample) in bytes
            .as_chunks::<4>()
            .0
            .iter()
            .take(len * channels)
            .enumerate()
        {
            if let Some(slot) = planar.get_mut(i % channels * len + i / channels) {
                *slot = f32::from_le_bytes(*sample);
            }
        }
        let block = FloatBlock {
            sample_rate: settings.sample_rate,
            channels: channels as u8,
            len,
            samples: planar.get(..len * channels).unwrap_or_default(),
        };
        encoder.push(&block, &mut write)?;
        if filled < bytes.len() {
            break;
        }
    }
    encoder.finish(&mut write)?;
    out.flush()?;
    Ok(())
}
