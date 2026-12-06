//! Decodes the Opus track of a Matroska or MP4 file to raw 32-bit float PCM at 48 kHz,
//! interleaved, with the header's channel mapping, pre-skip and gain: for comparing with other
//! decoders and timing.
//!
//! Usage: `cargo run --release -p pieria-opus --example opus_decode -- IN.mkv|IN.mp4 OUT.f32
//! [THREADS]`

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a command-line tool for tests"
)]

use std::fs::File;
use std::io::Write;
use std::ops::ControlFlow;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use pieria_core::{Error, Limits, Threads};
use pieria_headers::opus::{OpusConfig, parse_dops, parse_opus_head};
use pieria_opus::{FloatBlock, StreamDecoder};

/// Decoded packets handed to the writing thread at once: waking a waiting thread costs about
/// as much as decoding a packet, so they go in batches.
const BATCH: usize = 32;

/// Decoded packets on their way to be written: their planar samples one after another, and
/// each one's samples per channel.
#[derive(Default)]
struct Decoded {
    samples: Vec<f32>,
    lens: Vec<usize>,
}

/// The track: its header, and a way to hand its packets over in order.
enum Track {
    Mp4(pieria_mp4::Movie),
    Mkv(pieria_mkv::Matroska),
}

fn open(data: &File) -> (OpusConfig, Track) {
    let limits = Limits::default();
    let mut head = [0; 8];
    pieria_core::read_exact_at(data, 0, &mut head).unwrap();
    if &head[4..] == b"ftyp" {
        let movie = pieria_mp4::read(data, &limits).unwrap();
        let config = parse_dops(movie.tracks[0].entries[0].atom(b"dOps").unwrap()).unwrap();
        (config, Track::Mp4(movie))
    } else {
        let mkv = pieria_mkv::read(data, &limits).unwrap();
        let config = parse_opus_head(&mkv.tracks[0].codec_private).unwrap();
        (config, Track::Mkv(mkv))
    }
}

/// Hands each packet of `track` to `put`, until it says to stop.
fn read(data: &File, track: &Track, put: &mut dyn FnMut(Vec<u8>) -> bool) -> Result<(), Error> {
    let limits = Limits::default();
    let mut give = |packet| {
        Ok(if put(packet) {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    };
    match track {
        Track::Mp4(movie) => {
            let id = movie.tracks[0].id;
            pieria_mp4::each_sample(data, movie, &[id], None, &limits, |s| give(s.data))
        }
        Track::Mkv(mkv) => {
            let number = mkv.tracks[0].number;
            pieria_mkv::each_frame(data, mkv, &[number], None, &limits, |f| give(f.data))
        }
    }
    .map(|_| ())
}

/// Interleaves each decoded batch and writes it, handing the emptied batch back to `spare`.
fn write(
    mut out: std::fs::File,
    channels: u8,
    batches: Receiver<Decoded>,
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
    // Read from the file as the container readers ask, as a host would.
    let data = File::open(&args[1]).unwrap();
    let out = std::fs::File::create(&args[2]).unwrap();
    let threads = args
        .get(3)
        .map_or_else(Threads::default, |n| Threads::new(n.parse().unwrap()));
    let (config, track) = open(&data);
    let mut decoder = StreamDecoder::new(&config).unwrap();
    let channels = u8::try_from(decoder.channels()).unwrap();
    // Reading, decoding and writing run side by side: the decoder reads the packets on a
    // thread of its own, and another thread interleaves the samples and writes them. Emptied
    // batches come back to be filled again, so decoding doesn't take fresh memory each time.
    let (send_decoded, decoded_in) = sync_channel::<Decoded>(4);
    let (send_spare, spares) = sync_channel::<Decoded>(4);
    let writer = std::thread::spawn(move || write(out, channels, decoded_in, &send_spare));
    let mut decoded = Decoded::default();
    decoder
        .decode_threaded(
            threads,
            |put| read(&data, &track, put),
            |block| {
                let block = block.unwrap();
                decoded.samples.extend_from_slice(block.samples);
                decoded.lens.push(block.len);
                if decoded.lens.len() == BATCH {
                    let mut next = spares.try_recv().unwrap_or_default();
                    next.samples.clear();
                    next.lens.clear();
                    send_decoded
                        .send(std::mem::replace(&mut decoded, next))
                        .unwrap();
                }
                ControlFlow::Continue(())
            },
        )
        .unwrap();
    send_decoded.send(decoded).unwrap();
    drop(send_decoded);
    writer.join().unwrap();
}
