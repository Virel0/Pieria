//! Decodes the Opus track of a Matroska or MP4 file to raw 32-bit float PCM at 48 kHz,
//! interleaved, with the header's channel mapping, pre-skip and gain: for comparing with other
//! decoders and timing.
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

use pieria_opus::{FloatBlock, StreamDecoder};

/// Packets handed from thread to thread at once: waking a waiting thread costs about as much
/// as decoding a packet, so they go in batches.
const BATCH: usize = 32;

/// Decoded packets on their way to be written: their planar samples one after another, and
/// each one's samples per channel.
#[derive(Default)]
struct Decoded {
    samples: Vec<f32>,
    lens: Vec<usize>,
}

/// Sends the track's packets to `send` in batches of [`BATCH`], after giving its header.
fn packets(data: &[u8], header: SyncSender<OpusConfig>, send: &SyncSender<Vec<Vec<u8>>>) {
    let limits = Limits::default();
    let mut batch = Vec::with_capacity(BATCH);
    let mut add = |packet: Vec<u8>| {
        batch.push(packet);
        if batch.len() == BATCH {
            send.send(std::mem::replace(&mut batch, Vec::with_capacity(BATCH)))
                .unwrap();
        }
        Ok(ControlFlow::Continue(()))
    };
    if data.get(4..8) == Some(b"ftyp") {
        let movie = pieria_mp4::read(data, &limits).unwrap();
        let track = &movie.tracks[0];
        let config = parse_dops(track.entries[0].atom(b"dOps").unwrap()).unwrap();
        header.send(config).unwrap();
        pieria_mp4::each_sample(data, &movie, &[track.id], None, &limits, |s| add(s.data))
            .unwrap();
    } else {
        let mkv = pieria_mkv::read(data, &limits).unwrap();
        let track = &mkv.tracks[0];
        header
            .send(parse_opus_head(&track.codec_private).unwrap())
            .unwrap();
        pieria_mkv::each_frame(data, &mkv, &[track.number], None, &limits, |f| add(f.data))
            .unwrap();
    }
    if !batch.is_empty() {
        send.send(batch).unwrap();
    }
}

/// Interleaves each decoded batch and writes it, handing the emptied batch back to `spare`.
fn write(
    mut out: std::fs::File,
    channels: u8,
    batches: std::sync::mpsc::Receiver<Decoded>,
    spare: &SyncSender<Decoded>,
) {
    let (mut interleaved, mut bytes) = (Vec::new(), Vec::new());
    for decoded in batches {
        let mut at = 0;
        bytes.clear();
        for &len in &decoded.lens {
            let size = len * usize::from(channels);
            let block = FloatBlock {
                sample_rate: 48_000,
                channels,
                len,
                samples: &decoded.samples[at..at + size],
            };
            at += size;
            interleaved.clear();
            block.interleave(&mut interleaved);
            bytes.extend(interleaved.iter().flat_map(|s| s.to_le_bytes()));
        }
        out.write_all(&bytes).unwrap();
        // The decoding thread may have stopped taking them back; then the batch is dropped.
        let _ = spare.try_send(decoded);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args[1].clone();
    let out = std::fs::File::create(&args[2]).unwrap();
    // Reading, decoding and writing run side by side: one thread reads the packets, this one
    // decodes them, and another interleaves the samples and writes them. Emptied batches go
    // back to be filled again, so decoding doesn't take fresh memory for every packet.
    let (header, config) = sync_channel(1);
    let (send_packets, packets_in) = sync_channel::<Vec<Vec<u8>>>(4);
    let reader = std::thread::spawn(move || {
        let data = std::fs::read(path).unwrap();
        packets(&data, header, &send_packets);
    });
    let config: OpusConfig = config.recv().unwrap();
    let mut decoder = StreamDecoder::new(&config).unwrap();
    let channels = u8::try_from(decoder.channels()).unwrap();
    let (send_decoded, decoded_in) = sync_channel::<Decoded>(4);
    let (send_spare, spares) = sync_channel::<Decoded>(4);
    let writer = std::thread::spawn(move || write(out, channels, decoded_in, &send_spare));
    for batch in packets_in {
        let mut decoded = spares.try_recv().unwrap_or_default();
        decoded.samples.clear();
        decoded.lens.clear();
        for packet in &batch {
            let block = decoder.decode(packet).unwrap();
            decoded.samples.extend_from_slice(block.samples);
            decoded.lens.push(block.len);
        }
        send_decoded.send(decoded).unwrap();
    }
    drop(send_decoded);
    reader.join().unwrap();
    writer.join().unwrap();
}
