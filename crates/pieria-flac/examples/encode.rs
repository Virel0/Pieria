//! Encodes raw PCM to a FLAC file, for comparing with ffmpeg and timing:
//! `encode IN OUT RATE CHANNELS BITS [LEVEL [BLOCK_SIZE]]` reads interleaved little-endian
//! samples, 16-bit for depths up to 16 and 32-bit above, each shifted up to fill its width as
//! `ffmpeg -f s16le` and `-f s32le` write them, and writes a FLAC file at level LEVEL (the
//! settings' default if not given) with blocks of BLOCK_SIZE (4096) samples.

use std::io::{BufWriter, Read, Seek, SeekFrom, Write};

use pieria_core::audio::Block;
use pieria_core::{Error, Limits};
use pieria_flac::{Encoder, STREAMINFO_AT, Settings, file_header, stream_info_block};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, rate, channels, bits, rest @ ..] = args.as_slice() else {
        return Err("usage: encode IN OUT RATE CHANNELS BITS [LEVEL [BLOCK_SIZE]]".into());
    };
    let mut settings = Settings::new(rate.parse()?, channels.parse()?, bits.parse()?);
    if let Some(level) = rest.first() {
        settings.level = level.parse()?;
    }
    if let Some(size) = rest.get(1) {
        settings.block_size = size.parse()?;
    }
    let mut encoder = Encoder::new(settings, &Limits::default())?;
    let mut out = BufWriter::with_capacity(1 << 20, std::fs::File::create(output)?);
    out.write_all(&file_header(&encoder.stream_info(), &[], 0)?)?;
    let width = if settings.bits_per_sample <= 16 { 2 } else { 4 };
    let shift = width as u32 * 8 - u32::from(settings.bits_per_sample);
    let channels = usize::from(settings.channels);
    let mut input = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(input)?);
    let mut bytes = vec![0u8; 4096 * channels * width];
    let mut planar = Vec::new();
    let write = |out: &mut BufWriter<std::fs::File>, data: &[u8]| {
        out.write_all(data).map_err(|e| Error::Read {
            at: 0,
            kind: e.kind(),
        })
    };
    loop {
        let got = fill(&mut input, &mut bytes)?;
        let len = got / (channels * width);
        if len == 0 {
            break;
        }
        planar.clear();
        planar.resize(len * channels, 0);
        for (i, frame) in bytes.chunks_exact(channels * width).take(len).enumerate() {
            for (c, sample) in frame.chunks_exact(width).enumerate() {
                let value = match *sample {
                    [a, b] => i32::from(i16::from_le_bytes([a, b])),
                    [a, b, c, d] => i32::from_le_bytes([a, b, c, d]),
                    _ => 0,
                };
                if let Some(slot) = planar.get_mut(c * len + i) {
                    *slot = value >> shift;
                }
            }
        }
        let block = Block {
            sample_rate: settings.sample_rate,
            bits_per_sample: settings.bits_per_sample,
            channels: settings.channels,
            len,
            samples: &planar,
        };
        encoder.push(&block, |frame| write(&mut out, frame.data))?;
    }
    let info = encoder.finish(|frame| write(&mut out, frame.data))?;
    let mut file = out.into_inner()?;
    file.seek(SeekFrom::Start(STREAMINFO_AT))?;
    file.write_all(&stream_info_block(&info))?;
    Ok(())
}

/// Reads until `buf` is full or the input ends, giving how many bytes were read.
fn fill(input: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match input.read(buf.get_mut(got..).unwrap_or_default())? {
            0 => break,
            n => got += n,
        }
    }
    Ok(got)
}
