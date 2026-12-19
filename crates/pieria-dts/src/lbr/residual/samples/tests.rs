//! Tests for the first time samples chunk.

use super::*;

/// Under the overall levels and steepnesses of `lbr-edges.dtshd`, whose decode is checked against
/// ffmpeg's, any two subbands from 0 to 7 have other quantizers: so every entry of [`SOURCE`] is
/// checked against ffmpeg, a wrong one giving a quantizer the stream's frames would show.
#[test]
fn the_edges_stream_tells_every_source_apart() {
    for a in 0..8u32 {
        for b in a + 1..8 {
            let differ = crate::lbr::tests::samples::TELLING.iter().any(|&(st, ol)| {
                quantizer(a, st.into(), ol.into()) != quantizer(b, st.into(), ol.into())
            });
            assert!(differ, "subbands {a} and {b}");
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

/// The packed tables hold their strings: each code's length, its bits with the first read lowest,
/// and its value, in the table's order; a string that isn't a code of 16 bits or fewer has
/// length 0, so that no bits read match it.
#[test]
fn packed_codes_are_the_tables_strings() {
    fn check<const N: usize>(table: &[(&str, u8); N], packed: &[Packed; N]) {
        for (&(code, value), &(len, bits, v)) in table.iter().zip(packed) {
            assert_eq!((usize::from(len), v), (code.len(), value), "{code}");
            let want = code
                .bytes()
                .rev()
                .fold(0u16, |b, c| b << 1 | u16::from(c == b'1'));
            assert_eq!(bits, want, "{code}");
        }
    }
    check(&CODES_8, &PACKED_8.packed);
    check(&CODES_GRID_2, &PACKED_GRID_2.packed);
    check(&CODES_GRID_3, &PACKED_GRID_3.packed);
    assert_eq!(
        packed(&[("0120", 1), ("10101010101010101", 2)]),
        [(0, 0, 1), (0, 0, 2)]
    );
}

/// Prefix codes read as first written: each prefix of the bits read compared with the table's
/// strings in turn, the escape followed by 3 bits n and n + 1 bits.
fn code_by_strings(r: &mut Bits<'_>, table: &[(&str, u8)]) -> Option<u8> {
    let mut code = [0u8; 16];
    for len in 1..=code.len() {
        let bit = r.bits(1)?;
        code[len - 1] = b'0' + bit as u8;
        if let Some(&(_, value)) = table.iter().find(|c| c.0.as_bytes() == &code[..len]) {
            if value != ESCAPE {
                return Some(value);
            }
            let n = r.bits(3)?;
            return Some(r.bits(n + 1)? as u8);
        }
    }
    None
}

/// Reading with the packed tables gives what reading with the strings gave, value and bits left,
/// over random chunks of 1 to 6 bytes read to their end, and chunks that start with a table's
/// escape: cut codes and escapes included.
#[test]
fn packed_codes_read_as_the_strings_did() {
    let mut state = 1u32;
    let mut next = || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (state >> 16) as u8
    };
    fn read(r: &mut Bits<'_>, table: usize) -> Option<u8> {
        match table {
            0 => r.code(&PACKED_8),
            1 => r.code(&PACKED_GRID_2),
            _ => r.code(&PACKED_GRID_3),
        }
    }
    let tables: [&[(&str, u8)]; 3] = [&CODES_8, &CODES_GRID_2, &CODES_GRID_3];
    let mut escapes = 0;
    for round in 0..20_000 {
        let random: Vec<u8> = (0..1 + round % 6).map(|_| next()).collect();
        for (t, strings) in tables.into_iter().enumerate() {
            let mut data = random.clone();
            if let Some(&(escape, _)) = strings.iter().find(|c| c.1 == ESCAPE)
                && round % 3 == 0
            {
                // The escape's bits first, the first read lowest, then the random bytes.
                let bits = escape.bytes().map(|c| c == b'1');
                let bits: Vec<bool> = bits
                    .chain(
                        random
                            .iter()
                            .flat_map(|b| (0..8).map(move |i| b >> i & 1 == 1)),
                    )
                    .collect();
                data = bits
                    .chunks(8)
                    .map(|c| c.iter().rev().fold(0u8, |b, &x| b << 1 | u8::from(x)))
                    .collect();
                let mut r = Bits::new(&data);
                escapes += usize::from(code_by_strings(&mut r, strings).is_some());
            }
            let (mut a, mut b) = (Bits::new(&data), Bits::new(&data));
            loop {
                let (x, y) = (code_by_strings(&mut a, strings), read(&mut b, t));
                assert_eq!((x, a.left), (y, b.left), "{data:?}");
                if x.is_none() {
                    break;
                }
            }
        }
    }
    assert!(escapes > 5_000, "{escapes}");
}
