//! Encodes raw little-endian PCM, interleaved, to ALAC in a fragmented MP4 file, a fragment
//! every 64 frames: `cargo run --release --example alac_encode -- RATE CHANNELS BITS IN.raw
//! OUT.mp4 [THREADS]`. BITS is 16, 20, 24 or 32; 16- and 24-bit samples take 2 and 3 bytes,
//! 20- and 32-bit ones 4, the 20-bit ones in their low bits. THREADS is 1 by default.

use std::io::{Read, Write};

use pieria_alac::{Encoder, Settings};
use pieria_core::audio::Block;
use pieria_core::{Limits, Threads};
use pieria_fmp4::{AudioCodec, Sample, SampleEntry, TrackRun, TrackSetup};

/// Frames per fragment.
const RUN: usize = 64;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (threads, args) = match args.as_slice() {
        [rest @ .., threads] if rest.len() == 5 => (threads.parse()?, rest),
        rest => (1, rest),
    };
    let [rate, channels, bits, input, output] = args else {
        return Err("usage: alac_encode RATE CHANNELS BITS IN.raw OUT.mp4 [THREADS]".into());
    };
    let settings = Settings::new(rate.parse()?, channels.parse()?, bits.parse()?);
    let width = match settings.bit_depth {
        16 => 2,
        24 => 3,
        _ => 4,
    };
    let channels = usize::from(settings.channels);
    let mut encoder = Encoder::with_threads(settings, Threads::new(threads), &Limits::default())?;
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(output)?);
    let track = TrackSetup {
        id: 1,
        timescale: settings.sample_rate,
        language: None,
        entry: SampleEntry::Audio {
            sample_rate: settings.sample_rate,
            channels: u16::from(settings.channels),
            sample_size: u16::from(settings.bit_depth),
            codec: AudioCodec::Alac {
                config: encoder.config().atom().to_vec(),
            },
        },
        extra: Vec::new(),
    };
    out.write_all(&pieria_fmp4::init_segment(&[track])?)?;
    let mut input = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(input)?);
    let mut raw = vec![0u8; 4096 * channels * width];
    let mut planar = vec![0i32; 4096 * channels];
    let mut pending: Vec<(Vec<u8>, u32)> = Vec::new();
    let (mut sequence, mut time) = (1u32, 0u64);
    let mut flush = |pending: &mut Vec<(Vec<u8>, u32)>, out: &mut dyn Write| {
        let samples: Vec<Sample<'_>> = pending
            .iter()
            .map(|(data, n)| Sample {
                data,
                duration: *n,
                composition_offset: 0,
                sync: true,
            })
            .collect();
        let run = TrackRun {
            track_id: 1,
            base_decode_time: time,
            samples: &samples,
        };
        let bytes = pieria_fmp4::fragment(sequence, &[run]).map_err(|e| e.to_string())?;
        out.write_all(&bytes).map_err(|e| e.to_string())?;
        sequence += 1;
        time += pending.iter().map(|(_, n)| u64::from(*n)).sum::<u64>();
        pending.clear();
        Ok::<(), String>(())
    };
    loop {
        let got = read_full(&mut input, &mut raw)?;
        let len = got / (channels * width);
        if len == 0 {
            break;
        }
        let samples = raw.get(..len * channels * width).unwrap_or_default();
        to_planar(samples, width, channels, len, &mut planar);
        let block = Block {
            sample_rate: settings.sample_rate,
            bits_per_sample: settings.bit_depth,
            channels: settings.channels,
            len,
            samples: planar.get(..len * channels).unwrap_or_default(),
        };
        encoder.push(&block, |f| {
            pending.push((f.data.to_vec(), f.samples));
            Ok(())
        })?;
        if pending.len() >= RUN {
            flush(&mut pending, &mut out)?;
        }
    }
    encoder.finish(|f| {
        pending.push((f.data.to_vec(), f.samples));
        Ok(())
    })?;
    if !pending.is_empty() {
        flush(&mut pending, &mut out)?;
    }
    out.flush()?;
    Ok(())
}

/// Turns `len` interleaved samples per channel of `width` bytes each into planar `i32`s.
fn to_planar(samples: &[u8], width: usize, channels: usize, len: usize, planar: &mut [i32]) {
    let unused = 8 * (4 - width) as u32;
    for (c, to) in planar.chunks_mut(len).take(channels).enumerate() {
        let from = samples.chunks_exact(width).skip(c).step_by(channels);
        for (slot, sample) in to.iter_mut().zip(from) {
            // The sample in the top bytes, then shifted down with its sign.
            let mut word = [0u8; 4];
            if let Some(top) = word.get_mut(4 - width..) {
                top.copy_from_slice(sample);
            }
            *slot = i32::from_le_bytes(word) >> unused;
        }
    }
}

/// Reads until `buf` is full or the input ends; gives the bytes read.
fn read_full(input: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match input.read(buf.get_mut(got..).unwrap_or_default())? {
            0 => break,
            n => got += n,
        }
    }
    Ok(got)
}
