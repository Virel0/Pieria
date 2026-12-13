//! Encodes any bytes as a picture with `pieria-jpeg`, at a size, a scale of the tables and a
//! layout (4:2:0 or greyscale) the first bytes choose, and reads the file back with the crate's
//! checking reader: nothing panics, the file reads back at its size with every plane, and with
//! steps of 1 every sample comes back within two levels of what went in.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_jpeg::check::decode;
use pieria_jpeg::{Picture, Settings, encode};

fuzz_target!(|data: &[u8]| {
    let Some((&[w0, w1, h, s0, s1], pixels)) = data.split_first_chunk::<5>() else {
        return;
    };
    // Widths to 511 and heights to 255, so wide and tall shapes and every edge are reached.
    let width = 1 + (u16::from_le_bytes([w0, w1]) % 511);
    let height = 1 + u16::from(h);
    let scale = u16::from_le_bytes([s0, s1]) % 2001;
    let grey = s1 & 0x80 != 0;
    let (w, hh) = (usize::from(width), usize::from(height));
    let (cw, ch) = Picture::chroma_size(width, height);
    let total = w * hh + if grey { 0 } else { 2 * cw * ch };
    // The pixels given, repeated to fill the picture; a flat grey where none are.
    let samples: Vec<u8> = if pixels.is_empty() {
        vec![128; total]
    } else {
        pixels.iter().copied().cycle().take(total).collect()
    };
    let (luma, rest) = samples.split_at(w * hh);
    let (cb, cr) = rest.split_at(rest.len() / 2);
    let picture = Picture {
        width,
        height,
        luma,
        chroma: (!grey).then_some([cb, cr]),
    };
    let encoded = encode(&picture, &Settings { scale }, &Limits::default());
    if scale == 0 {
        assert!(encoded.is_err());
        return;
    }
    let file = encoded.unwrap();
    let back = decode(&file).unwrap();
    assert_eq!((back.width, back.height), (width, height));
    assert_eq!(back.planes.len(), if grey { 1 } else { 3 });
    if scale == 1 {
        let planes: Vec<&[u8]> = if grey { vec![luma] } else { vec![luma, cb, cr] };
        for (got, want) in back.planes.iter().zip(planes) {
            assert_eq!(got.len(), want.len());
            assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(*b) <= 2));
        }
    }
});
