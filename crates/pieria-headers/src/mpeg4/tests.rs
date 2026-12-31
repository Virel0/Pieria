//! The headers here start ffmpeg's encodes (`-c:v mpeg4 -f m4v`), of which ffprobe says what the
//! tests expect; the others are written field by field.

use super::*;
use crate::test_bits::pack;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn reads_size_shape_clock_and_interlacing() {
    // 720x576 at 25 frames a second, of 16:11 pixels.
    let wide = find_layer(&hex(
        "000001b001000001b58913000001000000012000c4a58800cd1684481443000001b24c617663",
    ))
    .unwrap();
    assert_eq!((wide.width, wide.height, wide.ticks), (720, 576, 25));
    assert_eq!(wide.sample_aspect_ratio, Some((16, 11)));
    assert_eq!(
        (wide.interlaced, wide.colour, wide.full_range),
        (false, None, None)
    );
    // 352x288 at 30000/1001, of 7:5 pixels, coded in fields.
    let odd = find_layer(&hex(
        "000001b0f1000001b5a913000001000000012008d4f8382d0ba9850b04241c103f000001b24c61",
    ))
    .unwrap();
    assert_eq!((odd.width, odd.height, odd.ticks), (352, 288, 30_000));
    assert_eq!(
        (odd.sample_aspect_ratio, odd.interlaced),
        (Some((7, 5)), true)
    );
}

#[test]
fn reads_the_decoders_buffer_fixed_rates_and_colours() {
    let mut data = vec![0, 0, 1, 0xB5];
    // Video in no format named, of the full range, in BT.709's colours.
    data.extend(pack(&[
        (0, 1),
        (1, 4),
        (1, 1),
        (5, 3),
        (1, 1),
        (1, 1),
        (1, 8),
        (6, 8),
        (5, 8),
    ]));
    data.extend([0, 0, 1, 0x20]);
    data.extend(pack(&[
        (1, 9),
        (0, 1),
        (0, 4),
        (1, 1),
        (1, 2),
        (0, 1),
        (1, 1),
        (0, 64),
        (0, 15),
        (0, 2),
        (1, 1),
        (24, 16),
        (1, 1),
        (1, 1),
        (1, 5),
        (1, 1),
        (640, 13),
        (1, 1),
        (272, 13),
        (1, 1),
        (0, 1),
    ]));
    let read = find_layer(&data).unwrap();
    assert_eq!((read.width, read.height, read.ticks), (640, 272, 24));
    assert_eq!(read.sample_aspect_ratio, None);
    assert_eq!(
        (read.full_range, read.colour),
        (Some(true), Some((1, 6, 5)))
    );
    assert_eq!(read.low_delay, Some(false));
    // Cut short anywhere in the layer, there is none.
    for n in 0..data.len() - 1 {
        assert_eq!(find_layer(&data[..n]), None);
    }
}

#[test]
fn reads_whether_pictures_are_shown_out_of_order() {
    let layer = |bits: &str| {
        let data = format!("00000120{bits}00cd1684481443");
        find_layer(&hex(&data)).unwrap().low_delay
    };
    // Encodes without B-frames and with them: the bit after the chroma format.
    assert_eq!(layer("00c4a588"), Some(true));
    assert_eq!(layer("00c4a508"), Some(false));
}

#[test]
fn finds_pictures_and_tells_the_ones_left_out() {
    let layer = find_layer(&hex(
        "000001b001000001b58913000001000000012000c4a58800cd1684481443",
    ))
    .unwrap();
    // A picture's header: its type, a second gone by, its tick in 5 bits, and whether it's coded.
    let picture = |kind, coded| {
        let mut p = vec![0, 0, 1, 0xB6];
        p.extend(pack(&[
            (kind, 2),
            (2, 2),
            (1, 1),
            (7, 5),
            (1, 1),
            (coded, 1),
            (0x7F, 7),
        ]));
        p
    };
    let data = [picture(0, 1), picture(1, 0), picture(2, 1), picture(3, 1)].concat();
    let found: Vec<_> = pictures(&data).collect();
    assert_eq!(
        found,
        [
            (0, PictureType::I),
            (7, PictureType::P),
            (14, PictureType::B),
            (21, PictureType::S)
        ]
    );
    let coded: Vec<bool> = found.iter().map(|p| layer.coded(&data[p.0..])).collect();
    assert_eq!(coded, [true, false, true, true]);
    assert!(layer.coded(&[0, 0, 1, 0xB6]));
}
