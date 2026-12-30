use pieria_headers::hevc::parse_sps;
use pieria_headers::nal::annex_b;

use super::*;
use crate::Rate;
use crate::tone::Weight;

fn shape(size: [u32; 2], depth: u8, rate: [u32; 2], between: usize) -> Result<Shape, Error> {
    Shape::new(size, depth, rate, between, &Limits::default())
}

#[test]
fn parameter_sets_read_back() {
    for (size, depth, between) in [([1920, 1080], 8, 3), ([176, 144], 10, 0), ([18, 16], 8, 1)] {
        let mut shape = shape(size, depth, [30_000, 1_001], between).unwrap();
        shape.aspect = Some([4, 3]);
        let sets = shape.parameter_sets();
        let units = annex_b(&sets);
        let kinds: Vec<u8> = units.iter().map(|u| u[0] >> 1).collect();
        assert_eq!(kinds, [32, 33, 34]);
        let sps = parse_sps(units[1]).unwrap();
        assert_eq!([sps.width, sps.height], size);
        assert_eq!(
            (sps.bit_depth_luma, sps.bit_depth_chroma),
            (u32::from(depth), u32::from(depth))
        );
        assert_eq!(sps.profile_idc, if depth == 8 { 1 } else { 2 });
        assert_eq!(sps.chroma_format_idc, 1);
        assert_eq!(sps.sample_aspect_ratio, Some((4, 3)));
        assert_eq!(sps.timing, Some((1_001, 30_000)));
        assert_eq!(sps.max_num_reorder_pics, [0, 1, 1, 2][between]);
        assert!(sps.progressive_source && !sps.interlaced_source && !sps.high_tier);
    }
}

#[test]
fn levels_hold_the_usual_sizes() {
    let level = |size, rate| shape(size, 8, [rate, 1], 3).unwrap().level;
    assert_eq!(level([176, 144], 15), 30);
    assert_eq!(level([640, 360], 30), 63);
    assert_eq!(level([1280, 720], 30), 93);
    assert_eq!(level([1920, 1080], 30), 120);
    assert_eq!(level([1920, 1080], 60), 123);
    assert_eq!(level([3840, 2160], 30), 150);
    assert_eq!(level([3840, 2160], 60), 153);
    assert_eq!(level([7680, 4320], 60), 183);
    // A picture too wide for the level its samples fit in takes a higher one.
    assert_eq!(level([4096, 16], 1), 120);
}

#[test]
fn levels_hold_the_bits_a_decoder_takes() {
    let level = |size, most, buffer| {
        let mut shape = shape(size, 10, [24, 1], 3).unwrap();
        shape.hold(most, buffer).map(|()| shape.level)
    };
    assert_eq!(level([1280, 544], 1_000_000, 2_000_000).unwrap(), 93);
    assert_eq!(level([1280, 544], 5_000_000, 10_000_000).unwrap(), 93);
    assert_eq!(level([1280, 544], 5_000_000, 10_000_001).unwrap(), 120);
    assert_eq!(level([1920, 1080], 20_000_000, 1).unwrap(), 123);
    assert_eq!(level([1920, 1080], 240_000_000, 240_000_000).unwrap(), 186);
    assert!(level([1920, 1080], 240_000_001, 1).is_err());
    assert!(level([64, 64], 1, 240_000_001).is_err());
}

#[test]
fn a_slice_header_counts_its_rows_bytes_as_they_are_stored() {
    let header = Header {
        kind: Kind::B,
        key: false,
        reference: false,
        order: 259,
        kept: vec![
            Kept {
                delta: -1,
                used: true,
            },
            Kept {
                delta: 1,
                used: true,
            },
            Kept {
                delta: 3,
                used: false,
            },
        ],
        qp: 31,
        thorough: false,
        weights: None,
    };
    // The second row needs an emulation prevention byte, which its entry point counts.
    let rows = [vec![0x80; 3], vec![0, 0, 1, 0x80], vec![0x80]];
    let mut out = Vec::new();
    header.slice(&rows, &mut out);
    assert_eq!(out[..6], [0, 0, 0, 1, 0, 1]);
    let data = [&[0x80; 3][..], &[0, 0, 3, 1, 0x80], &[0x80]].concat();
    assert!(out.ends_with(&data));
    // first_slice_segment_in_pic_flag, pps 0, a B slice, order count 3, the picture set in
    // the header: one before and two after, each a distance less 1 and whether it is used.
    let bits: String = out[6..].iter().map(|b| format!("{b:08b}")).collect();
    let expected = [
        "1", "1", "1", "00000011", "0", "010", "011", "11", "11", "0100",
    ]
    .concat();
    assert!(bits.starts_with(&expected), "{bits}");
}

#[test]
fn only_a_constant_quantiser_goes_without_care() {
    let of = |rate: Rate| {
        let mut shape = shape([64, 64], 8, [25, 1], 3).unwrap();
        shape.steer(rate);
        (shape.careful, shape.thorough)
    };
    assert_eq!(of(Rate::Quantiser(30)), (false, false));
    let bits = Rate::Bits {
        target: 1_000_000,
        most: 1_000_000,
        buffer: 2_000_000,
    };
    assert_eq!(of(bits), (true, false));
    let quality = Rate::Quality {
        quality: 24,
        cap: None,
    };
    assert_eq!(of(quality), (true, true));
}

#[test]
fn a_rate_is_dense_by_its_bits_a_sample() {
    let of = |rate: [u32; 2], target| {
        let mut shape = shape([1280, 544], 8, rate, 3).unwrap();
        shape.steer(Rate::Bits {
            target,
            most: target,
            buffer: target,
        });
        shape.dense
    };
    // An eighth of 1280x544x24.
    assert!(!of([24, 1], 2_088_959));
    assert!(of([24, 1], 2_088_960));
    assert!(!of([48, 1], 2_088_960));
    assert!(of([24_000, 1_001], 2_088_960));
    assert!(of([24, 1], u64::MAX));
}

#[test]
fn a_p_pictures_header_has_a_table_of_weights_where_the_stream_has_them() {
    let bits = |weights: Option<Weights>| -> String {
        let header = Header {
            kind: Kind::P,
            key: false,
            reference: true,
            order: 1,
            kept: Vec::new(),
            qp: 26,
            thorough: false,
            weights,
        };
        let mut out = Vec::new();
        header.slice(&[vec![0x80]], &mut out);
        out[6..].iter().map(|b| format!("{b:08b}")).collect()
    };
    // Up to it: the first slice, pps 0, a P slice, order count 1, no pictures kept, vectors in
    // time, both offsets, and the sequence's number of references.
    let before = [
        "1", "1", "010", "00000001", "0", "1", "1", "1", "1", "1", "0",
    ]
    .concat();
    // After it: three merge candidates, quantiser 26, no entry points, and the end.
    let after = "0111";
    let of = |table: &str| [&before, table, after].concat();
    assert!(bits(None).starts_with(&of("")), "{}", bits(None));
    // Of 1, as chroma's, and for neither.
    let plain = bits(Some(Weights::Plain));
    assert!(plain.starts_with(&of("1100")), "{plain}");
    let weight = Weight {
        by: 65,
        down: 6,
        add: 0,
    };
    // Of 64ths, as chroma's, for both; a 64th more for luma; and for each chroma plane too, the
    // middle grey's share taken off (7-56).
    let fade = bits(Some(Weights::Fade([weight; 3])));
    let one = ["010", "1"].concat();
    let chroma = ["010", "00100"].concat();
    let table = ["00111", "1", "11", &one, &chroma, &chroma].concat();
    assert!(fade.starts_with(&of(&table)), "{fade}");
}

#[test]
fn a_live_stream_is_in_more_haste_the_larger_it_is_and_the_more_bits_it_has() {
    let haste = |size, rate, target| {
        let mut shape = Shape::new(size, 8, rate, 3, &Limits::default()).unwrap();
        let bits = Rate::Bits {
            target,
            most: target,
            buffer: target,
        };
        shape.live(true, bits);
        assert!(shape.live);
        shape.haste
    };
    let film = [24, 1];
    let of = [2_000_000, 4_000_000, 6_100_000, 1 << 40].map(|b| haste([1920, 1080], film, b));
    assert_eq!(of, [28, 34, 40, 40]);
    assert_eq!(haste([1280, 720], film, 4_000_000), 18);
    assert_eq!(haste([640, 360], film, 500_000), 0);
    assert_eq!(haste([1920, 1080], [60, 1], 1), 40);
}
