//! Tests for the first time samples chunk.

use super::*;

/// The quantizers ffmpeg's decoder gives subbands 2 to 5 under each of the 256 profiles, 16
/// profiles to a row, 4 characters to a profile: the levels, `g` standing for 16.
#[rustfmt::skip]
const MEASURED: [&str; 16] = [
    "3332333253323532235332353223322353335333853338333383533853335333",
    "5553555385535853358553585335533585558555g8555g5555g5855g85558555",
    "88858885g8858g8558g8858g85588558g888g888gg888g8888g8g88gg888g888",
    "gg88gg88gg88gg888gg8g8ggg88gg888ggggggggggggggggggggggggg8ggg8gg",
    "3222322233222322223232233222322233333333533335333353333532333233",
    "5333533355333533335353355333533355535553855358533585535853355335",
    "8555855588555855558585588555855588858885888588855888858885588558",
    "88888888g8888g8888g8888g88888888gg88gg88gg88gg888gg8g8ggg88gg888",
    "2222222232222322223222232222222233223322332233222332323332233222",
    "3333333333333333333333333333333353335333553335333353533553335333",
    "5555555555555555555555555555555585558555885558555585855885558555",
    "8888888888888888888888888888888888888888g8888g8888g8888g88888888",
    "2222222222222222222222222222222222222222322223222232222322222222",
    "3333333333333333333333333233323333333333533335333353333533333333",
    "5553555355535553355553555335533555555555855558555585555855555555",
    "8885888588858885588885888558855888888888888888888888888888888888",
];

#[test]
fn quantizers_match_every_profile_measured() {
    for (row, text) in MEASURED.iter().enumerate() {
        for (i, want) in text.chars().enumerate() {
            let profile = (16 * row + i / 4) as u8;
            let got = match quantizer_of(profile, 2 + i % 4) {
                Quantizer::Two => '2',
                Quantizer::Three => '3',
                Quantizer::Five => '5',
                Quantizer::Eight => '8',
                Quantizer::Sixteen => 'g',
            };
            assert_eq!(got, want, "profile {profile:#04x}, subband {}", 2 + i % 4);
        }
    }
}

/// Each code table is a complete prefix code: no code starts another, and their lengths' Kraft
/// sum is 1.
#[test]
fn code_tables_are_complete_prefix_codes() {
    for table in [&CODES_8[..], &CODES_GRID_2[..], &CODES_GRID_3[..]] {
        let kraft: f64 = table.iter().map(|c| 0.5f64.powi(c.0.len() as i32)).sum();
        assert_eq!(kraft, 1.0);
        for a in table {
            for b in table {
                assert!(a == b || !b.0.starts_with(a.0), "{a:?} starts {b:?}");
            }
        }
    }
}

/// Writes bits least significant first.
#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn put(&mut self, value: u32, n: u32) -> &mut Self {
        self.0
            .extend((0..n).map(|i| (value.checked_shr(i).unwrap_or(0) & 1) as u8));
        self
    }

    fn code(&mut self, bits: &str) -> &mut Self {
        self.0.extend(bits.bytes().map(|b| b - b'0'));
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.0.len().div_ceil(8)];
        for (i, &b) in self.0.iter().enumerate() {
            out[i / 8] |= b << (i % 8);
        }
        out
    }
}

/// The LPC codes and subband 2's stereo byte, which the chunk starts with.
fn start() -> Writer {
    let mut w = Writer::default();
    w.put(0, 64).put(0, 8);
    w
}

#[test]
fn sixteen_levels_take_4_bits_while_4_are_left() {
    // Profile 0x38 gives subbands 2 to 5 16 levels. Subband 2: its method bit, then 10 samples
    // and 3 bits, which pad to the byte's end.
    let mut w = start();
    w.put(0, 1);
    for v in 0..10 {
        w.put(v + 3, 4);
    }
    let t = TimeSamples::read(0x38, &w.bytes());
    assert_eq!(t.count[2], 11, "the padding's 4 zero bits are a sample");
    assert_eq!(t.values[2][0], 3.0 * 0.175 - 1.3125);
    assert_eq!(t.values[2][10], -1.3125);
    assert_eq!(t.count[3], 0);
}

#[test]
fn codes_of_eight_levels_take_6_bits_left() {
    // Profile 0x20 gives subband 2 8 levels: codes `001111` (level 4), `10` (level 2), three
    // `11` (level 3) and `000` (level 1), then 6 bits of padding: one more `000`, and too few
    // bits for another.
    let mut w = start();
    w.put(0, 1).code("001111").code("10").code("111111000");
    let t = TimeSamples::read(0x20, &w.bytes());
    assert_eq!(t.count[2], 7);
    assert_eq!(&t.values[2][..3], &[0.25, -0.291_666_67, 0.0]);
    assert_eq!(&t.values[2][5..7], &[-0.625, -0.625]);
    // Five `11` in place of the three and `000`: 5 bits of padding, too few for a code.
    let mut w = start();
    w.put(0, 1).code("001111").code("10").put(0x3ff, 10);
    let t = TimeSamples::read(0x20, &w.bytes());
    assert_eq!(t.count[2], 7);
}

#[test]
fn three_levels_coded_take_2_bits_left_and_packs_past_the_last_are_0() {
    // Profile 0x00: 3 levels. Coded: `11`, `0`, `10`, fourteen `0`, then 4 padding bits: `0`
    // codes while 2 bits are left, three of them.
    let mut w = start();
    w.put(1, 1).code("11").code("0").code("10").put(0, 14);
    let t = TimeSamples::read(0x00, &w.bytes());
    assert_eq!(t.count[2], 20);
    assert_eq!(&t.values[2][..4], &[0.645, 0.0, -0.645, 0.0]);
    // Packed: 5 samples to the byte, the first the most significant; 243 is past the last.
    let mut w = start();
    w.put(0, 1).put(2 * 81 + 27 + 2 * 3 + 1, 8).put(243, 8);
    let t = TimeSamples::read(0x00, &w.bytes());
    assert_eq!(t.count[2], 10);
    assert_eq!(&t.values[2][..5], &[0.645, 0.0, -0.645, 0.645, 0.0]);
    assert!(t.values[2][5..10].iter().all(|&v| v == 0.0));
}

#[test]
fn five_levels_pack_3_to_7_bits_and_packs_past_the_last_are_0() {
    // Profile 0x10: 5 levels, the first sample the most significant; 125 is past the last.
    let mut w = start();
    w.put(0, 1).put(4 * 25 + 3, 7).put(125, 7).put(0, 7);
    let t = TimeSamples::read(0x10, &w.bytes());
    assert_eq!(t.count[2], 9);
    assert_eq!(&t.values[2][..6], &[0.875, -0.875, 0.375, 0.0, 0.0, 0.0]);
}

#[test]
fn a_subband_starts_only_with_20_bits_after_its_stereo_byte() {
    // Profile 0x00, subband 2 coded: `long` codes `10` and the rest `0`, so that subband 3
    // starts `left` bits before the chunk's last byte ends; then its stereo byte, its method
    // bit and `11` codes (+0.645) to the end.
    for (left, long, want) in [(20u32, 3, 0), (27, 4, 0), (28, 3, 9)] {
        let mut w = start();
        w.put(1, 1);
        for _ in 0..long {
            w.code("10");
        }
        w.put(0, 128 - long);
        assert_eq!((w.0.len() + left as usize) % 8, 0);
        w.put(0xff, 8).put(1, 1).put(u32::MAX, left - 9);
        let t = TimeSamples::read(0x00, &w.bytes());
        assert_eq!(t.count[3], want, "{left} bits left");
    }
}

#[test]
fn grids_2_and_3_and_two_levels() {
    // Profile 0x80: 2 levels throughout. Subbands 2 and 3 whole; grid 2 with group 1 set to
    // 0, 1, 2, 3, 4, 5, the escape's 6 and a rare 40; grid 3 for subband 4 at 15 and the
    // escape's 13, then 16s; subband 4's first 8 samples.
    let mut w = start();
    w.put(0, 1).put(0x0f, 8).put(0, 120);
    w.put(0, 8).put(0, 1).put(0xf0, 8).put(0, 120);
    w.put(0, 1).put(1, 1);
    for code in [
        "11",
        "01",
        "00",
        "100",
        "1010",
        "10110",
        "101111",
        "10111000010111",
    ] {
        w.code(code);
    }
    w.put(5, 3).put(40, 6);
    w.put(0, 6);
    w.code("01").code("001110");
    for _ in 0..6 {
        w.put(1, 1);
    }
    w.put(0, 8).put(0, 1).put(0x55, 8).put(0, 64);
    let t = TimeSamples::read(0x80, &w.bytes());
    assert_eq!(t.count[2..5], [128, 128, 72]);
    assert_eq!(&t.values[2][..5], &[0.47, 0.47, 0.47, 0.47, -0.47]);
    assert_eq!(&t.values[3][..5], &[-0.47, -0.47, -0.47, -0.47, 0.47]);
    assert_eq!(
        &t.grid_2[..16],
        &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 40]
    );
    assert_eq!(t.grid_3[4][..3], [255, 253, 0]);
    assert_eq!(&t.values[4][..2], &[0.47, -0.47]);
}
