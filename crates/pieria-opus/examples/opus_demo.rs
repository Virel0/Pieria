//! Decodes a bit stream in the format of RFC 6716's `opus_demo` (each packet's length and the
//! encoder's final range, big-endian, then the packet) to raw 16-bit little-endian PCM at
//! 48 kHz, and reports the packets whose final range differs from the encoder's: the tool the
//! test vectors are checked with by hand.
//!
//! Usage: `cargo run --release -p pieria-opus --example opus_demo -- CHANNELS IN.bit OUT.pcm`

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::print_stderr,
    reason = "a command-line tool for tests"
)]

use pieria_opus::Decoder;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let channels: u8 = args[1].parse().unwrap();
    let data = std::fs::read(&args[2]).unwrap();
    let mut decoder = Decoder::new(channels).unwrap();
    let mut pcm = Vec::new();
    let mut interleaved = Vec::new();
    let (mut at, mut index, mut wrong) = (0, 0, 0);
    while at + 8 <= data.len() {
        let len = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let range = u32::from_be_bytes(data[at + 4..at + 8].try_into().unwrap());
        at += 8;
        let packet = &data[at..at + len];
        at += len;
        let block = if packet.is_empty() {
            decoder.conceal(960)
        } else {
            match decoder.decode(packet) {
                Ok(block) => block,
                Err(e) => {
                    eprintln!("packet {index}: {e}");
                    index += 1;
                    continue;
                }
            }
        };
        block.interleave(&mut interleaved);
        if !packet.is_empty() && decoder.final_range() != range {
            if wrong < 5 {
                eprintln!(
                    "packet {index} (toc {:#04x}, {len} bytes): final range {:#010x}, expected {range:#010x}",
                    packet[0],
                    decoder.final_range()
                );
            }
            wrong += 1;
        }
        for s in interleaved.drain(..) {
            let v = (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
            pcm.extend_from_slice(&v.to_le_bytes());
        }
        index += 1;
    }
    eprintln!("{index} packets, {wrong} with a different final range");
    std::fs::write(&args[3], pcm).unwrap();
}
