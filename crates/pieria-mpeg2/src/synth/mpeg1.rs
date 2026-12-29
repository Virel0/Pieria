//! Writing MPEG-1 test streams of what ffmpeg's encoder doesn't: slices that start and end
//! anywhere and run over several rows, `macroblock_stuffing`, vectors in whole samples, and levels
//! escaped in both lengths (H.262, D.9). Coefficients are DC alone, so every conforming inverse DCT
//! gives the same samples: after mismatch control they lie an eighth from a whole one at most.

use super::{F_CODE, Kind, SCALE_CODE, Slice, Stream, blocks, code_of, mb};
use crate::tables::{self, BACKWARD, FORWARD, INTRA, MbType, PATTERN};

/// A picture's kind, and whether its forward and backward vectors are in whole samples.
type Pic = (Kind, [bool; 2]);

impl Stream {
    /// A sequence of `kinds`, each with its temporal reference, in one group of pictures.
    pub(crate) fn mpeg1(&mut self, kinds: &[(Kind, u32)]) {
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
        w.start(0xB8);
        w.put(25, 1 << 12 | 1 << 6);
        w.put(2, 0b10);
        for &(kind, temporal_reference) in kinds {
            let full = [self.rng.below(2) == 1, self.rng.below(2) == 1];
            let w = &mut self.w;
            w.start(0x00);
            w.put(10, temporal_reference);
            w.put(3, kind as u32 + 1);
            w.put(16, 0xFFFF);
            for full in full.iter().take(kind as usize) {
                w.put(1, u32::from(*full));
                w.put(3, F_CODE);
            }
            w.put(1, 0);
            let mut at = 0;
            while at < self.mb_width * self.mb_rows {
                at = self.mpeg1_slice((kind, full), at);
            }
        }
    }

    /// Writes a slice of up to three rows' macroblocks from `at` on, giving where the next starts.
    fn mpeg1_slice(&mut self, pic: Pic, at: usize) -> usize {
        let (width, count) = (self.mb_width, self.mb_width * self.mb_rows);
        let end = (at + 1 + self.rng.below(3 * width as u32) as usize).min(count);
        self.w.start((at / width) as u8 + 1);
        self.w.put(5, SCALE_CODE);
        self.w.put(1, 0);
        let mut s = Slice {
            pmv: [[[0; 2]; 2]; 2],
            dc: [128; 3],
            previous: 0,
        };
        // The first macroblock's increment counts from the row's start.
        let mut last = at / width * width;
        for here in at..end {
            let (col, row) = (here % width, here / width);
            let first = here == at;
            let may_skip = !first && here + 1 != end && pic.0 != Kind::I;
            let holds = pic.0 != Kind::B
                || s.previous & INTRA == 0
                    && [(FORWARD, 0), (BACKWARD, 1)].iter().all(|&(flag, dir)| {
                        // ffmpeg takes a skipped macroblock's whole-sample vectors for half ones
                        // (`docs/observations/mpeg1.md`), so it couldn't judge such a one.
                        s.previous & flag == 0
                            || !pic.1[dir] && self.holds(pic, dir, col, row, s.pmv[0][dir])
                    });
            if may_skip && holds && self.rng.below(5) == 0 {
                if pic.0 == Kind::P {
                    s.pmv = [[[0; 2]; 2]; 2];
                }
                s.dc = [128; 3];
                continue;
            }
            for _ in 0..self.rng.below(12).saturating_sub(9) {
                self.w.code("0000 0001 111");
            }
            self.address(here - last + usize::from(first));
            self.mpeg1_macroblock(pic, &mut s, col, row);
            last = here;
        }
        end
    }

    /// Whether the vector `v`, as coded for direction `dir`, keeps inside the reference picture.
    fn holds(&self, pic: Pic, dir: usize, col: usize, row: usize, v: [i32; 2]) -> bool {
        let v = v.map(|c| if pic.1[dir] { 2 * c } else { c });
        let lines = (self.mb_rows * 16) as i32;
        mb::fits(self, (col * 16) as i32, (row * 16) as i32, 16, 16, lines, v)
    }

    fn mpeg1_macroblock(&mut self, pic: Pic, s: &mut Slice, col: usize, row: usize) {
        let roll = self.rng.below(100);
        let pattern = if roll.is_multiple_of(2) { PATTERN } else { 0 };
        let (table, kind): (&[(&str, MbType)], _) = match pic.0 {
            Kind::I => (&tables::MB_TYPE_I, INTRA),
            Kind::P if roll < 6 => (&tables::MB_TYPE_P, INTRA),
            Kind::P if roll < 16 => (&tables::MB_TYPE_P, PATTERN),
            Kind::P => (&tables::MB_TYPE_P, FORWARD | pattern),
            Kind::B if roll < 6 => (&tables::MB_TYPE_B, INTRA),
            Kind::B => (
                &tables::MB_TYPE_B,
                [FORWARD, BACKWARD, FORWARD | BACKWARD][(roll % 3) as usize] | pattern,
            ),
        };
        self.w.code(code_of(table, kind));
        for (flag, dir) in [(FORWARD, 0), (BACKWARD, 1)] {
            if kind & flag == 0 {
                continue;
            }
            let tries = (0..20).map(|_| [self.rng.range(-20, 20), self.rng.range(-12, 12)]);
            let tries: Vec<_> = tries.collect();
            let v = tries
                .into_iter()
                .find(|&v| self.holds(pic, dir, col, row, v));
            let v = v.unwrap_or_default();
            for (t, &c) in v.iter().enumerate() {
                mb::component(self, s.pmv[0][dir][t], c);
            }
            s.pmv[0][dir] = v;
        }
        if kind & INTRA != 0 || pic.0 == Kind::P && kind & FORWARD == 0 {
            s.pmv = [[[0; 2]; 2]; 2];
        }
        if kind & INTRA != 0 {
            blocks::write(self, s, kind);
        } else {
            s.dc = [128; 3];
            if kind & PATTERN != 0 {
                self.escaped();
            }
        }
        s.previous = kind;
    }

    /// Writes a coded block pattern and its blocks, each a DC coefficient of any level, escaped.
    fn escaped(&mut self) {
        let coded = 1 + self.rng.below(63) as u8;
        self.w.code(code_of(&tables::PATTERN_420, coded));
        for _ in 0..coded.count_ones() {
            let level = match self.rng.below(4) {
                0 => [-255, -129, -128, -127, 127, 128, 129, 255][self.rng.below(8) as usize],
                1 => self.rng.range(1, 255),
                _ => self.rng.range(-12, -1),
            };
            self.w.code("0000 01 0000 00");
            match level {
                128.. => self.w.put(16, level as u32),
                ..=-128 => self.w.put(16, 0x8000 | (level + 256) as u32),
                _ => self.w.put(8, level as u32 & 0xFF),
            }
            self.w.code("10"); // End of block
        }
    }
}
