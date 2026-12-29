//! A writer of MPEG-2 test streams that ffmpeg's encoder can't make: field pictures, dual-prime
//! and 16 × 8 prediction, skipped macroblocks and concealment motion vectors, chosen at random
//! from a seed. Its pictures hold only DC coefficients chosen so every conforming inverse DCT
//! gives the same samples, so any decoder's output can be compared bit for bit; the tests
//! compare this crate's with ffmpeg's, recorded by `tests/files/make.sh`.

use crate::headers::Structure;
use crate::tables::{self, INTRA, MbType};

mod blocks;
mod mb;
mod mpeg1;

/// Bits written most significant first.
#[derive(Default)]
pub(crate) struct Writer {
    pub(crate) data: Vec<u8>,
    bits: usize,
}

impl Writer {
    pub(crate) fn put(&mut self, n: u32, v: u32) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.data.push(0);
            }
            if (v >> i) & 1 == 1 {
                *self.data.last_mut().unwrap() |= 0x80 >> (self.bits % 8);
            }
            self.bits += 1;
        }
    }

    /// A code as Annex B prints it.
    pub(crate) fn code(&mut self, code: &str) {
        for b in code.bytes().filter(|b| *b != b' ') {
            self.put(1, u32::from(b == b'1'));
        }
    }

    pub(crate) fn start(&mut self, value: u8) {
        while !self.bits.is_multiple_of(8) {
            self.put(1, 0);
        }
        self.put(32, 0x100 | u32::from(value));
    }
}

/// The code of `value` in `table`.
pub(crate) fn code_of<T: PartialEq + Copy>(table: &[(&'static str, T)], value: T) -> &'static str {
    table.iter().find(|c| c.1 == value).map(|c| c.0).unwrap()
}

/// A small linear congruential generator.
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % u64::from(n)) as u32
    }

    pub(crate) fn range(&mut self, low: i32, high: i32) -> i32 {
        low + self.below((high - low + 1) as u32) as i32
    }
}

/// What a stream is made of.
pub(crate) struct Stream {
    pub(crate) w: Writer,
    pub(crate) rng: Rng,
    pub(crate) mb_width: usize,
    /// Macroblock rows in a frame.
    pub(crate) mb_rows: usize,
    pub(crate) four22: bool,
}

/// The f_code every picture uses: vectors within ±32 samples.
pub(crate) const F_CODE: u32 = 4;
/// The quantiser_scale_code every slice uses: a quantiser scale of 16, so a non-intra DC
/// coefficient of level q comes out as (2q ± 1) * 8.
const SCALE_CODE: u32 = 8;

/// The kind of picture to write.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    I,
    P,
    B,
}

/// One picture of a stream.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pic {
    pub(crate) kind: Kind,
    pub(crate) structure: Structure,
    pub(crate) temporal_reference: u32,
    pub(crate) top_field_first: bool,
    /// A P field picture that is the second field of an I-frame: it may predict only from
    /// that frame's first field (7.6.3.5).
    pub(crate) after_i: bool,
    pub(crate) concealment: bool,
}

impl Stream {
    pub(crate) fn new(seed: u64, mb_width: usize, mb_rows: usize, four22: bool) -> Self {
        Self {
            w: Writer::default(),
            rng: Rng(seed),
            mb_width,
            mb_rows,
            four22,
        }
    }

    /// The sequence header, its extension and a group of pictures header.
    pub(crate) fn sequence(&mut self) {
        let w = &mut self.w;
        w.start(0xB3);
        w.put(12, (self.mb_width * 16) as u32);
        w.put(12, (self.mb_rows * 16) as u32);
        w.put(4, 1);
        w.put(4, 3);
        w.put(18, 0x3FFFF);
        w.put(1, 1);
        w.put(10, 100);
        w.put(3, 0); // constrained parameters, no matrices
        w.start(0xB5);
        w.put(4, 1);
        w.put(8, if self.four22 { 0x85 } else { 0x48 });
        w.put(1, 0); // interlaced
        w.put(2, if self.four22 { 2 } else { 1 });
        w.put(4, 0);
        w.put(12, 0);
        w.put(1, 1);
        w.put(8, 0);
        w.put(1, 0);
        w.put(7, 0);
        w.start(0xB8);
        w.put(25, 1 << 12 | 1 << 6); // 00:00:00:00 with its marker bit
        w.put(2, 0b10); // closed, no broken link
    }

    /// A picture header, its coding extension and its slices.
    pub(crate) fn picture(&mut self, pic: Pic) {
        let w = &mut self.w;
        w.start(0x00);
        w.put(10, pic.temporal_reference);
        w.put(3, pic.kind as u32 + 1);
        w.put(16, 0xFFFF);
        if pic.kind != Kind::I {
            w.put(4, 0b0111);
        }
        if pic.kind == Kind::B {
            w.put(4, 0b0111);
        }
        w.put(1, 0);
        w.start(0xB5);
        w.put(4, 8);
        let (f0, f1) = match pic.kind {
            Kind::I if pic.concealment => (F_CODE, 15),
            Kind::I => (15, 15),
            Kind::P => (F_CODE, 15),
            Kind::B => (F_CODE, F_CODE),
        };
        w.put(8, f0 << 4 | f0);
        w.put(8, f1 << 4 | f1);
        w.put(2, 0);
        w.put(
            2,
            match pic.structure {
                Structure::Top => 1,
                Structure::Bottom => 2,
                Structure::Frame => 3,
            },
        );
        w.put(
            1,
            u32::from(pic.top_field_first && pic.structure == Structure::Frame),
        );
        w.put(1, 0); // frame_pred_frame_dct
        w.put(1, u32::from(pic.concealment));
        w.put(5, 0); // q_scale_type, intra_vlc_format, alternate_scan, rff, chroma_420_type
        w.put(2, 0); // progressive_frame, composite_display_flag
        let rows = if pic.structure == Structure::Frame {
            self.mb_rows
        } else {
            self.mb_rows / 2
        };
        for row in 0..rows {
            self.slice(pic, row);
        }
    }
}

/// The motion vector predictors and DC predictors a slice keeps, mirrored from 7.6.3 and 7.2.1.
pub(crate) struct Slice {
    pub(crate) pmv: [[[i32; 2]; 2]; 2],
    pub(crate) dc: [i32; 3],
    pub(crate) previous: MbType,
}

impl Stream {
    fn slice(&mut self, pic: Pic, row: usize) {
        self.w.start(row as u8 + 1);
        self.w.put(5, SCALE_CODE);
        self.w.put(1, 0);
        let mut s = Slice {
            pmv: [[[0; 2]; 2]; 2],
            dc: [128; 3],
            previous: 0,
        };
        let mut last = 0usize;
        let mut first = true;
        for col in 0..self.mb_width {
            let end = col + 1 == self.mb_width;
            let may_skip =
                !first && !end && pic.kind != Kind::I && !(pic.kind == Kind::P && pic.after_i);
            let b_ok = pic.kind != Kind::B
                || (s.previous & INTRA == 0 && mb::may_skip_b(self, pic, &s, col, row));
            if may_skip && b_ok && self.rng.below(5) == 0 {
                // Skipped (7.6.6): a P-picture's resets the predictors, as decoders do.
                if pic.kind == Kind::P {
                    s.pmv = [[[0; 2]; 2]; 2];
                }
                s.dc = [128; 3];
                continue;
            }
            let increment = if first { col + 1 } else { col - last };
            self.address(increment);
            mb::macroblock(self, pic, &mut s, col, row);
            last = col;
            first = false;
        }
    }

    fn address(&mut self, mut increment: usize) {
        while increment > 33 {
            self.w.code("0000 0001 000");
            increment -= 33;
        }
        self.w.code(code_of(&tables::ADDRESS, increment as u8));
    }
}
