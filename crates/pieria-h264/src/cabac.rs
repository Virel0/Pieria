//! CABAC (ITU-T H.264, 9.3): the arithmetic decoding engine (9.3.3.2), its context variables
//! and their initialisation (9.3.1.1), and the macroblock layer's syntax elements decoded
//! through it ([`mb`], [`residual`]).

use std::marker::PhantomData;

use crate::bits::Bits;
use crate::error::Corrupt;
use crate::picture::{Layout, Raster};
use crate::slice::{Slice, SliceKind};

mod engine;
mod init;
mod init_b;

pub(crate) use engine::Engine;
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

/// `transIdxLPS` (table 9-45): the state after a least probable symbol. The decoder steps
/// through [`NEXT_LPS`], which the tests check against it.
#[cfg(test)]
const TRANS_LPS: [u8; 64] = [
    0, 0, 1, 2, 2, 4, 4, 5, 6, 7, 8, 9, 9, 11, 11, 12, 13, 13, 15, 15, 16, 16, 18, 18, 19, 19, 21,
    21, 22, 22, 23, 24, 24, 25, 26, 26, 27, 27, 28, 29, 29, 30, 30, 30, 31, 32, 32, 33, 33, 33, 34,
    34, 35, 35, 35, 36, 36, 36, 37, 37, 37, 38, 38, 63,
];

/// A context's state, `pStateIdx << 1 | valMPS`, after its most probable symbol: one state up,
/// to 62 at most (`transIdxMPS`, table 9-45).
const NEXT_MPS: [u8; 128] = [
    2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27,
    28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51,
    52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75,
    76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99,
    100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118,
    119, 120, 121, 122, 123, 124, 125, 124, 125, 126, 127,
];

/// A context's state after its least probable symbol (`transIdxLPS`, table 9-45), the most
/// probable symbol flipped at state 0 (9.3.3.2.1.1).
const NEXT_LPS: [u8; 128] = [
    1, 0, 0, 1, 2, 3, 4, 5, 4, 5, 8, 9, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 18, 19, 22,
    23, 22, 23, 24, 25, 26, 27, 26, 27, 30, 31, 30, 31, 32, 33, 32, 33, 36, 37, 36, 37, 38, 39, 38,
    39, 42, 43, 42, 43, 44, 45, 44, 45, 46, 47, 48, 49, 48, 49, 50, 51, 52, 53, 52, 53, 54, 55, 54,
    55, 56, 57, 58, 59, 58, 59, 60, 61, 60, 61, 60, 61, 62, 63, 64, 65, 64, 65, 66, 67, 66, 67, 66,
    67, 68, 69, 68, 69, 70, 71, 70, 71, 70, 71, 72, 73, 72, 73, 72, 73, 74, 75, 74, 75, 74, 75, 76,
    77, 76, 77, 126, 127,
];

/// The number of context variables frames use.
const CONTEXTS: usize = 460;

/// A CABAC slice's decoder: the engine's registers, each context's state as `pStateIdx << 1 |
/// valMPS`, and whether the last macroblock coded a nonzero `mb_qp_delta`.
///
/// `codIOffset` is held with the next bits of the slice data after it, read ahead in words
/// ([`engine`] says how), so a bin reads from memory only every few bytes.
#[derive(Debug)]
pub(crate) struct Cabac<'a, L = Raster> {
    bits: Bits<'a>,
    range: u32,
    offset: u64,
    held: u32,
    ctx: [u8; CONTEXTS],
    last_qp_delta: bool,
    /// How the picture's macroblocks lie ([`Layout`]).
    layout: PhantomData<L>,
}

impl<'a, L: Layout> Cabac<'a, L> {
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
            held: 0,
            ctx,
            last_qp_delta: false,
            layout: PhantomData,
        };
        c.start()?;
        Ok(c)
    }

    /// Initialises the engine at the reader's position (9.3.1.2), which holds nothing ahead.
    fn start(&mut self) -> Result<(), Corrupt> {
        self.range = 510;
        let offset = self.bits.read(9);
        self.offset = u64::from(offset) << engine::AT;
        self.held = 0;
        if offset >= 510 {
            return Err(Corrupt);
        }
        self.refill();
        Ok(())
    }

    /// The engine's registers, to decode many bins with them held in registers.
    #[inline(always)]
    pub(crate) fn engine(&self) -> Engine<'a> {
        Engine {
            bits: self.bits,
            range: self.range,
            offset: self.offset,
            held: self.held,
        }
    }

    /// Takes back the registers of [`Cabac::engine`] after decoding with them.
    #[inline(always)]
    pub(crate) fn put_back(&mut self, e: Engine<'a>) {
        self.bits = e.bits;
        self.range = e.range;
        self.offset = e.offset;
        self.held = e.held;
    }

    /// Reads the next word of the slice data in behind `codIOffset`.
    fn refill(&mut self) {
        let mut e = self.engine();
        e.refill();
        self.put_back(e);
    }

    /// Renormalises (9.3.3.2.2).
    #[inline]
    fn renorm(&mut self) {
        let mut e = self.engine();
        e.renorm();
        self.put_back(e);
    }

    /// Decodes a bin with context `ctx` (9.3.3.2.1).
    #[inline]
    pub(crate) fn decision(&mut self, ctx: usize) -> u8 {
        debug_assert!(ctx < CONTEXTS, "a context past the frame contexts: {ctx}");
        let mut e = self.engine();
        let Some(state) = self.ctx.get_mut(ctx) else {
            return 0;
        };
        let bin = e.decision(state);
        self.put_back(e);
        bin
    }

    /// Decodes a bin in bypass mode (9.3.3.2.3).
    #[inline]
    pub(crate) fn bypass(&mut self) -> u8 {
        let mut e = self.engine();
        let bin = e.bypass();
        self.put_back(e);
        bin
    }

    /// Decodes a bin before termination (9.3.3.2.2.3): 1 ends the slice, or comes before an
    /// I_PCM macroblock's samples.
    pub(crate) fn terminate(&mut self) -> bool {
        self.range -= 2;
        if self.offset >= u64::from(self.range) << engine::AT {
            return true;
        }
        self.renorm();
        false
    }

    /// `end_of_slice_flag`.
    pub(crate) fn end_of_slice(&mut self) -> Result<bool, Corrupt> {
        Ok(self.terminate())
    }

    /// Whether the bits taken into `codIOffset` went past the slice's data.
    pub(crate) fn overrun(&self) -> bool {
        self.bits.past_data_behind(self.held)
    }

    /// Hands back the bits read ahead, leaving the reader just past those `codIOffset` took.
    pub(crate) fn unread(&mut self) {
        self.bits.back(self.held);
        self.offset = (self.offset >> engine::AT) << engine::AT;
        self.held = 0;
    }

    /// Records that a macroblock skipped coded no `mb_qp_delta`.
    pub(crate) fn no_qp_delta_skip(&mut self) {
        self.last_qp_delta = false;
    }
}

#[cfg(test)]
mod tests;
