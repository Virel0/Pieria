//! Encodes PCM to a raw AC-3 or E-AC-3 stream, for comparing with ffmpeg and timing:
//! `encode ac3|eac3 RATE ACMOD LFE BITRATE` reads interleaved 32-bit float little-endian samples
//! from standard input, in the encoder's channel order (table 4.3's, LFE last), and writes the
//! frames to standard output.

use std::io::{Read, Write};

use pieria_ac3::{Encoder, Kind, Layout, Settings};
use pieria_core::Limits;
use pieria_core::audio::FloatBlock;

/// Samples per channel read at a time.
const CHUNK: usize = 4096;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [kind, rate, acmod, lfe, bit_rate] = args.as_slice() else {
        return Err("usage: encode ac3|eac3 RATE ACMOD LFE BITRATE".into());
    };
    let kind = match kind.as_str() {
        "ac3" => Kind::Ac3,
        "eac3" => Kind::Eac3,
        _ => return Err("the kind is ac3 or eac3".into()),
    };
    let layout = Layout {
        acmod: acmod.parse()?,
        lfe: lfe == "1",
    };
    let mut settings = Settings::new(kind, rate.parse()?, layout);
    settings.bit_rate = bit_rate.parse()?;
    let channels = layout.channels();
    let mut encoder = Encoder::new(settings, &Limits::default())?;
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
            let value = f32::from_le_bytes(*sample);
            if let Some(slot) = planar.get_mut(i % channels * len + i / channels) {
                *slot = value;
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
