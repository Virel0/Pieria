//! Packets that hold their macroblocks' types, with an I-picture's DC terms or a P-picture's
//! vectors, before a marker, then what else says how each is read, then every coefficient.

use pieria_mpeg2::parts::Bits;

use super::{Corrupt, Mb, Mode, Reader};
use crate::block;
use crate::headers::PictureType;
use crate::tables::{MbType, TABLES};

/// The marker after an I-picture's DC terms, and the one after vectors, with their lengths.
const DC_MARKER: (u32, u32) = (0b110_1011_0000_0000_0001, 19);
const MOTION_MARKER: (u32, u32) = (0b1_1111_0000_0000_0001, 17);

/// What the parts before the coefficients say of a macroblock.
#[derive(Debug, Clone, Copy, Default)]
struct Parts {
    kind: MbType,
    /// Which blocks have coefficients, first block highest.
    pattern: u8,
    /// Whether an intra macroblock's levels are predicted.
    predict: bool,
    /// An intra macroblock's DC differences, where they have codes of their own.
    dc: [i32; 6],
}

impl Reader<'_> {
    /// Reads a packet's macroblocks from `at` on; `at` is left after the last one read whole.
    pub(super) fn partitions(
        &mut self,
        bits: &mut Bits<'_>,
        at: &mut usize,
    ) -> Result<(), Corrupt> {
        let first = *at;
        let intra = self.job.header.kind == PictureType::I;
        let (marker, len) = if intra { DC_MARKER } else { MOTION_MARKER };
        let mut parts = Vec::new();
        while bits.peek(len) != marker {
            let n = first + parts.len();
            if n >= self.out.mbs.len() || bits.overrun() {
                return Err(Corrupt);
            }
            parts.push(self.first_part(bits, n)?);
        }
        bits.skip(len);
        for (p, n) in parts.iter_mut().zip(first..) {
            self.second_part(bits, p, n, intra)?;
        }
        for (p, n) in parts.iter().zip(first..) {
            let col = n % self.width;
            if col == 0 {
                self.neighbours.next_row();
            }
            let mut mb = self.out.mbs.get(n).copied().unwrap_or_default();
            mb.first = self.out.levels.len() as u32;
            if mb.mode == Mode::Intra {
                self.intra_blocks(bits, col, (p.predict, p.pattern), Some(p.dc), &mut mb)?;
            } else {
                self.inter_blocks(bits, p.pattern, &mut mb)?;
            }
            if bits.overrun() {
                return Err(Corrupt);
            }
            if let Some(m) = self.out.mbs.get_mut(n) {
                *m = mb;
            }
            *at = n + 1;
        }
        Ok(())
    }

    /// The type of macroblock `at`, and its DC terms in an I-picture or its vectors.
    fn first_part(&mut self, bits: &mut Bits<'_>, at: usize) -> Result<Parts, Corrupt> {
        let kind = self.job.header.kind;
        let mut mb = self.fresh();
        let mut parts = Parts::default();
        if let Some((mb_type, chroma)) = self.mb_type(bits, kind != PictureType::I)? {
            parts.kind = mb_type;
            parts.pattern = chroma;
            mb.from = [true, false];
            match mb_type {
                MbType::Intra(change) => {
                    (mb.mode, mb.from) = (Mode::Intra, [false; 2]);
                    if kind == PictureType::I {
                        if change {
                            self.change_quant(bits, &mut mb);
                        }
                        self.own_differences(bits, &mb, &mut parts)?;
                    }
                }
                MbType::Inter4 => {
                    mb.mode = Mode::Four;
                    self.four(bits, at, &mut mb)?;
                }
                _ if kind == PictureType::S && bits.bit() => self.warped(&mut mb, at),
                _ => {
                    let v = self.vector(bits, self.predictor(at, 0, &mb), 0)?;
                    mb.vectors = [[v; 4], [[0; 2]; 4]];
                }
            }
        } else {
            self.skip(&mut mb, at, kind);
        }
        if let Some(m) = self.out.mbs.get_mut(at) {
            *m = mb;
        }
        Ok(parts)
    }

    /// Reads the DC differences of `mb` where they have codes of their own.
    fn own_differences(
        &self,
        bits: &mut Bits<'_>,
        mb: &Mb,
        parts: &mut Parts,
    ) -> Result<(), Corrupt> {
        if mb.dc_quant < self.dc_limit {
            for (n, d) in parts.dc.iter_mut().enumerate() {
                *d = block::dc_difference(bits, n < 4)?;
            }
        }
        Ok(())
    }

    /// What comes of macroblock `at` between the marker and the coefficients.
    fn second_part(
        &mut self,
        bits: &mut Bits<'_>,
        parts: &mut Parts,
        at: usize,
        intra_picture: bool,
    ) -> Result<(), Corrupt> {
        let Some(mut mb) = self.out.mbs.get(at).copied().filter(|m| !m.skipped) else {
            return Ok(());
        };
        let intra = mb.mode == Mode::Intra;
        parts.predict = intra && bits.bit();
        let luma = TABLES.pattern.read(bits).ok_or(Corrupt)?;
        parts.pattern |= if intra { luma } else { 15 - luma } << 2;
        if intra_picture {
            return Ok(());
        }
        (mb.quant, mb.dc_quant) = (self.quant, self.quant);
        if matches!(parts.kind, MbType::Inter(true) | MbType::Intra(true)) {
            self.change_quant(bits, &mut mb);
        }
        if intra {
            self.own_differences(bits, &mb, parts)?;
        }
        if let Some(m) = self.out.mbs.get_mut(at) {
            *m = mb;
        }
        Ok(())
    }
}
