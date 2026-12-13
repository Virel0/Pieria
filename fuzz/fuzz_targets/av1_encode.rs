//! Encodes any bytes as a small picture with `pieria-av1enc`, at a size, bit depth and
//! quantizer the first bytes choose, and reads the temporal unit back with Pieria's own AV1
//! header parser: nothing panics, the unit holds one shown key frame of the size asked for, at
//! the quantizer asked for or a coarser one, within Annex A's least compression ratio, its one
//! tile runs to the end of the frame OBU, and the reconstruction has the picture's shape.
//! Whether the tile decodes is checked against a real decoder in the crate's tests, not here.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_av1enc::{Encoder, Picture, Settings};
use pieria_core::Limits;
use pieria_headers::av1::{FrameType, Stream};

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d], samples)) = data.split_first_chunk::<4>() else {
        return;
    };
    let settings = Settings {
        width: 1 + u32::from(a % 80),
        height: 1 + u32::from(b % 80),
        bit_depth: if c & 1 == 1 { 10 } else { 8 },
        quantizer: 1 + d % 255,
    };
    let (w, h) = (settings.width as usize, settings.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let max = (1u16 << settings.bit_depth) - 1;
    // The bytes, repeated as needed, as samples of the bit depth; a flat grey without any.
    let mut source = samples.iter().cycle();
    let mut plane = |n: usize| -> Vec<u16> {
        (0..n)
            .map(|i| match source.next() {
                Some(&s) if settings.bit_depth > 8 => (u16::from(s) << 2 | (i as u16 & 3)) & max,
                Some(&s) => u16::from(s),
                None => 1 << (settings.bit_depth - 1),
            })
            .collect()
    };
    let (y, u, v) = (plane(w * h), plane(cw * ch), plane(cw * ch));
    let encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let coded = encoder
        .encode(&Picture {
            y: &y,
            u: &u,
            v: &v,
        })
        .unwrap();
    let frames = Stream::new()
        .temporal_unit(&coded.data, &Limits::default())
        .unwrap();
    assert_eq!(frames.len(), 1);
    let header = &frames[0].header;
    assert_eq!(header.frame_type, FrameType::Key);
    assert!(header.show_frame);
    assert_eq!(
        (header.size.frame_width, header.size.frame_height),
        (settings.width, settings.height)
    );
    // A frame past its byte bound is coded again coarser, never finer.
    assert!(header.quantization.base_q_idx >= settings.quantizer);
    // Annex A's least compression ratio: the frame OBU within 128 bytes plus 1.25 times the
    // uncompressed size.
    let frame_obu = (coded.data.len() - 2 - encoder.sequence_header().len()) as u64;
    let uncompressed = (u64::from(settings.width) * u64::from(settings.height) * 15) >> 3;
    assert!(frame_obu <= 128 + uncompressed * 5 / 4);
    let tiles = &frames[0].tiles;
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].offset + tiles[0].size, coded.data.len());
    // The tile ends in its trailing bit: the last byte isn't zero.
    assert_ne!(coded.data.last(), Some(&0));
    let sizes: Vec<usize> = coded.reconstruction.iter().map(Vec::len).collect();
    assert_eq!(sizes, [w * h, cw * ch, cw * ch]);
    assert!(coded.reconstruction.iter().flatten().all(|&s| s <= max));
});
