//! Reads any bytes as Vorbis: as Matroska's codec private data, three Xiph-laced headers, then
//! audio packets; as a setup header for a real stream's identification header, then packets;
//! and as audio packets for a real stream's headers. Packets are cut from the data by a length
//! byte each. Nothing panics, and no packet gives more than two long blocks' quarters (8192
//! samples at most for blocks of 8192).

#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_vorbis::{Decoder, split_xiph};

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

/// Decodes packets cut from `data`, each a length byte then that many bytes.
fn packets(decoder: &mut Decoder, mut data: &[u8]) {
    let long = usize::from(decoder.identification().blocksize_1);
    for _ in 0..64 {
        let Some((&len, rest)) = data.split_first() else {
            return;
        };
        let (packet, rest) = rest.split_at(usize::from(len).min(rest.len()));
        data = rest;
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
    packets(&mut d, data);
});
