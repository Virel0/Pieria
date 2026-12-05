//! Decodes the Opus track of a Matroska or MP4 file to raw 32-bit float PCM at 48 kHz,
//! interleaved, with the header's pre-skip dropped: for comparing with other decoders and
//! timing.
//!
//! Usage: `cargo run --release -p pieria-opus --example opus_decode -- IN.mkv|IN.mp4 OUT.f32`

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a command-line tool for tests"
)]

use std::io::Write;
use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_headers::opus::{OpusConfig, parse_dops, parse_opus_head};
use std::sync::mpsc::{SyncSender, sync_channel};

use pieria_opus::{Decoder, FloatBlock};

/// Sends the track's packets to `send`, after giving its header.
fn packets(data: &[u8], header: SyncSender<OpusConfig>, send: &SyncSender<Vec<u8>>) {
    let limits = Limits::default();
    if data.get(4..8) == Some(b"ftyp") {
        let movie = pieria_mp4::read(data, &limits).unwrap();
        let track = &movie.tracks[0];
        let config = parse_dops(track.entries[0].atom(b"dOps").unwrap()).unwrap();
        header.send(config).unwrap();
        pieria_mp4::each_sample(data, &movie, &[track.id], None, &limits, |s| {
            send.send(s.data).unwrap();
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    } else {
        let mkv = pieria_mkv::read(data, &limits).unwrap();
        let track = &mkv.tracks[0];
        header
            .send(parse_opus_head(&track.codec_private).unwrap())
            .unwrap();
        pieria_mkv::each_frame(data, &mkv, &[track.number], None, &limits, |f| {
            send.send(f.data).unwrap();
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args[1].clone();
    let mut out = std::fs::File::create(&args[2]).unwrap();
    // Reading, decoding and writing run side by side: one thread reads the packets, this one
    // decodes them, and another interleaves the samples and writes them.
    let (header, config) = sync_channel(1);
    let (send_packet, packets_in) = sync_channel::<Vec<u8>>(64);
    let reader = std::thread::spawn(move || {
        let data = std::fs::read(path).unwrap();
        packets(&data, header, &send_packet);
    });
    let config: OpusConfig = config.recv().unwrap();
    let channels = config.channels;
    let (send_block, blocks_in) = sync_channel::<Vec<f32>>(64);
    let writer = std::thread::spawn(move || {
        let mut skip = usize::from(config.pre_skip);
        let (mut interleaved, mut bytes) = (Vec::new(), Vec::new());
        for planar in blocks_in {
            let len = planar.len() / usize::from(channels);
            let block = FloatBlock {
                sample_rate: 48_000,
                channels,
                len,
                samples: &planar,
            };
            interleaved.clear();
            block.interleave(&mut interleaved);
            let from = (skip * usize::from(channels)).min(interleaved.len());
            skip -= from / usize::from(channels);
            bytes.clear();
            bytes.extend(interleaved[from..].iter().flat_map(|s| s.to_le_bytes()));
            out.write_all(&bytes).unwrap();
        }
    });
    let mut decoder = Decoder::new(channels).unwrap();
    for packet in packets_in {
        let block = decoder.decode(&packet).unwrap();
        send_block.send(block.samples.to_vec()).unwrap();
    }
    drop(send_block);
    reader.join().unwrap();
    writer.join().unwrap();
}
