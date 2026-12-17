//! Tests for the second time samples chunk.

use super::*;
use crate::lbr::residual::samples::{CODES_GRID_3, quantizer};
use crate::lbr::tests::samples::TELLING;

/// Under the overall levels and steepnesses of the crafted stream `lbr-second.dtshd`, whose
/// decode is checked against ffmpeg's, one subband alone from 0 to 7 gives each `maxSB`'s
/// positions 6 and 7 their quantizers: so a wrong source would give a quantizer the stream's
/// frames would show.
#[test]
fn the_second_stream_tells_positions_6_and_7_apart() {
    for max in 0..8u8 {
        for position in [6, 7] {
            let fits = (0..8u32).filter(|&k| {
                TELLING.iter().all(|&(st, ol)| {
                    let profile = (st << 6) | (ol << 3) | max;
                    quantizer_of(profile, position) == quantizer(k, st.into(), ol.into())
                })
            });
            assert_eq!(fits.count(), 1, "maxSB {max}, position {position}");
        }
    }
}

/// Writes bits least significant first.
#[derive(Default)]
struct Writer(Vec<bool>);

impl Writer {
    fn put(&mut self, value: u32, n: u32) -> &mut Self {
        self.0.extend((0..n).map(|i| value >> i & 1 == 1));
        self
    }

    fn code(&mut self, bits: &str) -> &mut Self {
        self.0.extend(bits.bytes().map(|b| b == b'1'));
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.0.len().div_ceil(8)];
        for (i, &b) in self.0.iter().enumerate() {
            out[i / 8] |= u8::from(b) << (i % 8);
        }
        out
    }
}

/// Grid 3's code for 18, two levels down.
fn eighteen() -> &'static str {
    CODES_GRID_3.iter().find(|c| c.1 == 18).unwrap().0
}

/// An entry of 16-level samples (profile 0x38 at positions 6 and 7) all at `v`.
fn entry(w: &mut Writer, index: u32, grid_3: bool, v: u32) {
    w.put(index, 5);
    if grid_3 {
        for _ in 0..8 {
            w.code(eighteen());
        }
    }
    w.put(0, 8).put(0, 1);
    for _ in 0..128 {
        w.put(v, 4);
    }
}

/// An index below 6 is subband 6; its grid 3 values are read the first time only, and the later
/// entry's samples replace the earlier one's.
#[test]
fn indices_below_6_and_repeats() {
    let mut w = Writer::default();
    w.put(0, 16);
    entry(&mut w, 2, true, 3);
    entry(&mut w, 6, false, 9);
    let mut t = TimeSamples::none();
    t.read_second(0x3f, &w.bytes(), 24);
    assert_eq!(t.count[6], 128);
    assert_eq!(t.values[6][0], 9.0 * 0.175 - 1.3125);
    assert_eq!(t.grid_3[6], [2; 8]);
    assert!(t.grid_3_read[6] && !t.grid_3_read[7]);
    assert_eq!(t.cut, [None, None]);
}

/// Grid 3 values are read only while 20 bits or more are left, the rest left at no change, and
/// the reading stops there.
#[test]
fn grid_3_values_need_20_bits_left() {
    let fifteen = CODES_GRID_3.iter().find(|c| c.1 == 15).unwrap().0;
    let mut w = Writer::default();
    w.put(0, 16).put(7, 5).code(eighteen()).code(eighteen());
    for _ in 0..3 {
        w.code(fifteen);
    }
    // 19 bits left: `000`, 17, isn't read.
    w.put(0, 19);
    assert_eq!(w.0.len() % 8, 0);
    let mut t = TimeSamples::none();
    t.read_second(0x3f, &w.bytes(), 24);
    assert_eq!(t.grid_3[7], [2, 2, 255, 255, 255, 0, 0, 0]);
    assert_eq!(t.count[7], 0);
}
