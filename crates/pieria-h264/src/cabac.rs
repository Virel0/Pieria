//! CABAC (ITU-T H.264, 9.3): the arithmetic decoding engine (9.3.3.2), its context variables
//! and their initialisation (9.3.1.1), and the macroblock layer's syntax elements decoded
//! through it ([`mb`], [`residual`]).

use crate::bits::Bits;
use crate::error::Corrupt;
use crate::slice::{Slice, SliceKind};

mod init;
mod init_b;
mod mb;
mod residual;

/// `rangeTabLPS` (table 9-44) by `pStateIdx` and `qCodIRangeIdx`.
const RANGE_LPS: [[u8; 4]; 64] = [
    [128, 176, 208, 240],
    [128, 167, 197, 227],
    [128, 158, 187, 216],
    [123, 150, 178, 205],
    [116, 142, 169, 195],
    [111, 135, 160, 185],
    [105, 128, 152, 175],
    [100, 122, 144, 166],
    [95, 116, 137, 158],
    [90, 110, 130, 150],
    [85, 104, 123, 142],
    [81, 99, 117, 135],
    [77, 94, 111, 128],
    [73, 89, 105, 122],
    [69, 85, 100, 116],
    [66, 80, 95, 110],
    [62, 76, 90, 104],
    [59, 72, 86, 99],
    [56, 69, 81, 94],
    [53, 65, 77, 89],
    [51, 62, 73, 85],
    [48, 59, 69, 80],
    [46, 56, 66, 76],
    [43, 53, 63, 72],
    [41, 50, 59, 69],
    [39, 48, 56, 65],
    [37, 45, 54, 62],
    [35, 43, 51, 59],
    [33, 41, 48, 56],
    [32, 39, 46, 53],
    [30, 37, 43, 50],
    [29, 35, 41, 48],
    [27, 33, 39, 45],
    [26, 31, 37, 43],
    [24, 30, 35, 41],
    [23, 28, 33, 39],
    [22, 27, 32, 37],
    [21, 26, 30, 35],
    [20, 24, 29, 33],
    [19, 23, 27, 31],
    [18, 22, 26, 30],
    [17, 21, 25, 28],
    [16, 20, 23, 27],
    [15, 19, 22, 25],
    [14, 18, 21, 24],
    [14, 17, 20, 23],
    [13, 16, 19, 22],
    [12, 15, 18, 21],
    [12, 14, 17, 20],
    [11, 14, 16, 19],
    [11, 13, 15, 18],
    [10, 12, 15, 17],
    [10, 12, 14, 16],
    [9, 11, 13, 15],
    [9, 11, 12, 14],
    [8, 10, 12, 14],
    [8, 9, 11, 13],
    [7, 9, 11, 12],
    [7, 9, 10, 12],
    [7, 8, 10, 11],
    [6, 8, 9, 11],
    [6, 7, 9, 10],
    [6, 7, 8, 9],
    [2, 2, 2, 2],
];

/// `transIdxLPS` (table 9-45): the state after a least probable symbol.
const TRANS_LPS: [u8; 64] = [
    0, 0, 1, 2, 2, 4, 4, 5, 6, 7, 8, 9, 9, 11, 11, 12, 13, 13, 15, 15, 16, 16, 18, 18, 19, 19, 21,
    21, 22, 22, 23, 24, 24, 25, 26, 26, 27, 27, 28, 29, 29, 30, 30, 30, 31, 32, 32, 33, 33, 33, 34,
    34, 35, 35, 35, 36, 36, 36, 37, 37, 37, 38, 38, 63,
];

/// The number of context variables frames use.
const CONTEXTS: usize = 460;

/// A CABAC slice's decoder: the engine's registers, each context's state as `pStateIdx << 1 |
/// valMPS`, and whether the last macroblock coded a nonzero `mb_qp_delta`.
#[derive(Debug)]
pub(crate) struct Cabac<'a> {
    bits: Bits<'a>,
    range: u32,
    offset: u32,
    ctx: [u8; CONTEXTS],
    last_qp_delta: bool,
}

impl<'a> Cabac<'a> {
    /// The decoder of slice `s` whose data starts at the byte-aligned position of `bits`:
    /// contexts initialised for its type, `cabac_init_idc` and QP (9.3.1.1), and the engine
    /// (9.3.1.2).
    pub(crate) fn new(bits: Bits<'a>, s: &Slice<'_>) -> Result<Self, Corrupt> {
        let table = match (s.kind, s.cabac_init_idc) {
            (SliceKind::I, _) => &init::INIT_I,
            (_, 0) => &init::INIT_P0,
            (_, 1) => &init_b::INIT_P1,
            _ => &init_b::INIT_P2,
        };
        let qp = s.slice_qp.clamp(0, 51);
        let mut ctx = [0u8; CONTEXTS];
        for (c, &(m, n)) in ctx.iter_mut().zip(table.iter()) {
            let pre = (((i32::from(m) * qp) >> 4) + i32::from(n)).clamp(1, 126);
            *c = if pre <= 63 {
                ((63 - pre) << 1) as u8
            } else {
                (((pre - 64) << 1) | 1) as u8
            };
        }
        let mut c = Self {
            bits,
            range: 510,
            offset: 0,
            ctx,
            last_qp_delta: false,
        };
        c.start()?;
        Ok(c)
    }

    /// Initialises the engine at the reader's position (9.3.1.2).
    fn start(&mut self) -> Result<(), Corrupt> {
        self.range = 510;
        self.offset = self.bits.read(9);
        if self.offset >= 510 {
            return Err(Corrupt);
        }
        Ok(())
    }

    /// Renormalises after a decision (9.3.3.2.2).
    #[inline]
    fn renorm(&mut self) {
        if self.range < 256 {
            let shift = self.range.leading_zeros() - 23;
            self.range <<= shift;
            self.offset = (self.offset << shift) | self.bits.read(shift);
        }
    }

    /// Decodes a bin with context `ctx` (9.3.3.2.1).
    #[inline]
    pub(crate) fn decision(&mut self, ctx: usize) -> u8 {
        debug_assert!(ctx < CONTEXTS, "a context past the frame contexts: {ctx}");
        let Some(state) = self.ctx.get_mut(ctx) else {
            return 0;
        };
        let (p, mps) = (usize::from(*state >> 1), *state & 1);
        let q = ((self.range >> 6) & 3) as usize;
        let lps = u32::from(
            RANGE_LPS
                .get(p)
                .and_then(|row| row.get(q))
                .copied()
                .unwrap_or(2),
        );
        self.range -= lps;
        let bin;
        if self.offset < self.range {
            bin = mps;
            // transIdxMPS: one state up, to 62 at most.
            let next = if p < 62 { p + 1 } else { p };
            *state = ((next as u8) << 1) | mps;
        } else {
            self.offset -= self.range;
            self.range = lps;
            bin = 1 - mps;
            let next = TRANS_LPS.get(p).copied().unwrap_or(0);
            let mps = if p == 0 { 1 - mps } else { mps };
            *state = (next << 1) | mps;
        }
        self.renorm();
        bin
    }

    /// Decodes a bin in bypass mode (9.3.3.2.3).
    #[inline]
    pub(crate) fn bypass(&mut self) -> u8 {
        self.offset = (self.offset << 1) | self.bits.read(1);
        if self.offset >= self.range {
            self.offset -= self.range;
            1
        } else {
            0
        }
    }

    /// Decodes a bin before termination (9.3.3.2.2.3): 1 ends the slice, or comes before an
    /// I_PCM macroblock's samples.
    pub(crate) fn terminate(&mut self) -> bool {
        self.range -= 2;
        if self.offset >= self.range {
            return true;
        }
        self.renorm();
        false
    }

    /// `end_of_slice_flag`.
    pub(crate) fn end_of_slice(&mut self) -> Result<bool, Corrupt> {
        Ok(self.terminate())
    }

    /// Whether reads went past the slice's data.
    pub(crate) fn overrun(&self) -> bool {
        self.bits.past_data()
    }

    /// Records that a macroblock skipped coded no `mb_qp_delta`.
    pub(crate) fn no_qp_delta_skip(&mut self) {
        self.last_qp_delta = false;
    }
}

#[cfg(test)]
mod tests;
