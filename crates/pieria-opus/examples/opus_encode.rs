//! Encodes raw 32-bit float PCM at 48 kHz, interleaved, to an Ogg Opus file: for comparing with
//! other encoders and timing.
//!
//! Usage: `cargo run --release -p pieria-opus --example opus_encode -- IN.f32 OUT.opus
//! CHANNELS KBPS`

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a command-line tool for tests"
)]

use std::fs::File;
use std::io::{BufWriter, Read, Write};

use pieria_core::{Error, Limits};
use pieria_opus::encoder::{DELAY, Settings};
use pieria_opus::{Encoder, FloatBlock, ogg};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let channels: u8 = args[3].parse().unwrap();
    let kbps: u32 = args[4].parse().unwrap();
    let mut input = File::open(&args[1]).unwrap();
    let mut out = BufWriter::new(File::create(&args[2]).unwrap());
    let settings = Settings {
        channels,
        bitrate: kbps * 1000,
    };
    let mut encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let mut put = |page: &[u8]| out.write_all(page).map_err(|_| Error::Truncated { at: 0 });
    let head = ogg::opus_head(channels, DELAY as u16, 48_000);
    let tags = ogg::opus_tags("Pieria", &[]);
    let mut writer = ogg::Writer::new(&head, &tags, &mut put).unwrap();
    let c = usize::from(channels);
    let mut bytes = vec![0u8; 4 * c * 4096];
    let mut planar = Vec::new();
    loop {
        let mut got = 0;
        while got < bytes.len() {
            let n = input.read(&mut bytes[got..]).unwrap();
            if n == 0 {
                break;
            }
            got += n;
        }
        let len = got / (4 * c);
        if len == 0 {
            break;
        }
        planar.clear();
        for ch in 0..c {
            for i in 0..len {
                let at = 4 * (i * c + ch);
                planar.push(f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()));
            }
        }
        let block = FloatBlock {
            sample_rate: 48_000,
            channels,
            len,
            samples: &planar,
        };
        encoder
            .push(&block, |p, _| writer.packet(p, 960, &mut put))
            .unwrap();
    }
    let summary = encoder
        .finish(|p, _| writer.packet(p, 960, &mut put))
        .unwrap();
    writer
        .finish(DELAY as u64 + summary.samples, &mut put)
        .unwrap();
    out.flush().unwrap();
}
