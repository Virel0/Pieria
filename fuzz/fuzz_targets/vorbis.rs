//! Reads any bytes as Vorbis: as Matroska's codec private data, three Xiph-laced headers, then
//! audio packets; as a setup header for a real stream's identification header, then packets;
//! as audio packets for a real stream's headers, one at a time and as a batch on two threads;
//! and as an Ogg file. Packets are cut from the data by a length byte each. Nothing panics, no
//! packet gives more than two long blocks' quarters, a batch gives what its packets would one
//! at a time, and an Ogg file's blocks hold what they say.

#![no_main]

use std::sync::OnceLock;

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_vorbis::{Decoder, ogg, split_xiph};

/// A real stream's codec private data, libvorbis's headers for 44.1 kHz stereo at quality 5,
/// and a decoder of them.
fn real() -> &'static (Vec<u8>, Decoder) {
    static REAL: OnceLock<(Vec<u8>, Decoder)> = OnceLock::new();
    REAL.get_or_init(|| {
        let file: &[u8] = include_bytes!("../../crates/pieria-vorbis/tests/files/stereo-q5.mka");
        let limits = Limits::default();
        let mkv = pieria_mkv::read(file, &limits).unwrap();
        let private = mkv.tracks[0].codec_private.clone();
        let decoder = Decoder::from_codec_private(&private, &limits).unwrap();
        (private, decoder)
    })
}

/// Packets cut from `data`, each a length byte then that many bytes, up to 64.
fn cut(mut data: &[u8]) -> Vec<&[u8]> {
    let mut packets = Vec::new();
    while let Some((&len, rest)) = data.split_first().filter(|_| packets.len() < 64) {
        let (packet, rest) = rest.split_at(usize::from(len).min(rest.len()));
        packets.push(packet);
        data = rest;
    }
    packets
}

/// Decodes packets cut from `data` one at a time.
fn packets(decoder: &mut Decoder, data: &[u8]) {
    let long = usize::from(decoder.identification().blocksize_1);
    for packet in cut(data) {
        if let Ok(block) = decoder.decode(packet) {
            assert!(block.len <= long);
            assert_eq!(block.samples.len(), block.len * usize::from(block.channels));
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 16 << 20,
        max_elements: 1 << 20,
        ..Limits::default()
    };
    if let Ok(mut d) = Decoder::from_codec_private(data, &limits) {
        let used = split_xiph(data).map_or(0, |[a, b, c]| 3 + a.len() + b.len() + c.len());
        packets(&mut d, data.get(used.min(data.len())..).unwrap_or_default());
    }
    let [id, comment, _] = split_xiph(&real().0).unwrap();
    let (setup, rest) = data.split_at(data.len() / 2);
    let mut header = b"\x05vorbis".to_vec();
    header.extend_from_slice(setup);
    if let Ok(mut d) = Decoder::new(id, comment, &header, &limits) {
        packets(&mut d, rest);
    }
    let mut d = real().1.clone();
    let mut one = Vec::new();
    for packet in cut(data) {
        if let Ok(block) = d.decode(packet) {
            one.extend(block.channel(0).unwrap().iter().map(|s| s.to_bits()));
        }
    }
    let mut d = real().1.clone();
    d.set_threads(2);
    let batch = d.decode_batch(&cut(data)).unwrap();
    // Bit for bit, as a damaged stream's samples may not be numbers.
    let bits: Vec<u32> = batch.channel(0).unwrap().iter().map(|s| s.to_bits()).collect();
    assert_eq!(bits, one);
    let _ = ogg::each_block(data, &limits, Some(2), |block| {
        assert_eq!(block.samples.len(), block.len * usize::from(block.channels));
        Ok(ControlFlow::Continue(()))
    });
});
