//! A range encoder (RFC 6716, 5.1), for tests to make frames to decode.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "test code")]

use super::{CODE_BITS, CODE_BOT, CODE_TOP, SYM_BITS, SYM_MAX, UINT_BITS, ilog};

/// A range encoder (RFC 6716, 5.1), for making frames to decode: symbols at the front, raw
/// bits at the end, of a frame of `storage` bytes.
pub(crate) struct Encoder {
    buf: Vec<u8>,
    end: Vec<u8>,
    storage: usize,
    rng: u32,
    val: u32,
    rem: i32,
    ext: u32,
    end_window: u32,
    nend_bits: u32,
}

impl Encoder {
    pub(crate) fn new(storage: usize) -> Self {
        Self {
            buf: Vec::new(),
            end: Vec::new(),
            storage,
            rng: CODE_TOP,
            val: 0,
            rem: -1,
            ext: 0,
            end_window: 0,
            nend_bits: 0,
        }
    }

    fn carry_out(&mut self, c: u32) {
        if c == SYM_MAX {
            self.ext += 1;
            return;
        }
        let carry = c >> SYM_BITS;
        if self.rem >= 0 {
            self.buf.push((self.rem as u32 + carry) as u8);
        }
        for _ in 0..self.ext {
            self.buf.push(((SYM_MAX + carry) & SYM_MAX) as u8);
        }
        self.ext = 0;
        self.rem = (c & SYM_MAX) as i32;
    }

    fn normalize(&mut self) {
        while self.rng <= CODE_BOT {
            self.carry_out(self.val >> (CODE_BITS - SYM_BITS - 1));
            self.val = (self.val << SYM_BITS) & (CODE_TOP - 1);
            self.rng <<= SYM_BITS;
        }
    }

    pub(crate) fn encode(&mut self, fl: u32, fh: u32, ft: u32) {
        let r = self.rng / ft;
        if fl > 0 {
            self.val += self.rng - r * (ft - fl);
            self.rng = r * (fh - fl);
        } else {
            self.rng -= r * (ft - fh);
        }
        self.normalize();
    }

    pub(crate) fn bit_logp(&mut self, bit: bool, logp: u32) {
        let s = self.rng >> logp;
        let r = self.rng - s;
        if bit {
            self.val += r;
        }
        self.rng = if bit { s } else { r };
        self.normalize();
    }

    pub(crate) fn icdf(&mut self, s: usize, icdf: &[u8], ftb: u32) {
        let r = self.rng >> ftb;
        if s > 0 {
            self.val += self.rng - r * u32::from(icdf[s - 1]);
            self.rng = r * u32::from(icdf[s - 1] - icdf[s]);
        } else {
            self.rng -= r * u32::from(icdf[s]);
        }
        self.normalize();
    }

    pub(crate) fn bits(&mut self, value: u32, bits: u32) {
        if self.nend_bits + bits > 32 {
            while self.nend_bits >= SYM_BITS {
                self.end.push(self.end_window as u8);
                self.end_window >>= SYM_BITS;
                self.nend_bits -= SYM_BITS;
            }
        }
        self.end_window |= value << self.nend_bits;
        self.nend_bits += bits;
    }

    pub(crate) fn uint(&mut self, fl: u32, ft: u32) {
        let top = ft - 1;
        let ftb = ilog(top);
        if ftb > UINT_BITS {
            let shift = ftb - UINT_BITS;
            let ft = (top >> shift) + 1;
            let hi = fl >> shift;
            self.encode(hi, hi + 1, ft);
            self.bits(fl & ((1 << shift) - 1), shift);
        } else {
            self.encode(fl, fl + 1, ft);
        }
    }

    /// Ends the frame and gives it, with the final range.
    pub(crate) fn done(mut self) -> (Vec<u8>, u32) {
        let range = self.rng;
        let mut l = CODE_BITS as i32 - ilog(self.rng) as i32;
        let mut msk = (CODE_TOP - 1) >> l;
        let mut end = (self.val.wrapping_add(msk)) & !msk;
        if (end | msk) >= self.val.wrapping_add(self.rng) {
            l += 1;
            msk >>= 1;
            end = (self.val.wrapping_add(msk)) & !msk;
        }
        while l > 0 {
            self.carry_out(end >> (CODE_BITS - SYM_BITS - 1));
            end = (end << SYM_BITS) & (CODE_TOP - 1);
            l -= SYM_BITS as i32;
        }
        if self.rem >= 0 || self.ext > 0 {
            self.carry_out(0);
        }
        while self.nend_bits >= SYM_BITS {
            self.end.push(self.end_window as u8);
            self.end_window >>= SYM_BITS;
            self.nend_bits -= SYM_BITS;
        }
        let mut frame = self.buf;
        frame.resize(self.storage - self.end.len(), 0);
        if self.nend_bits > 0 {
            *frame.last_mut().unwrap() |= self.end_window as u8;
        }
        frame.extend(self.end.iter().rev());
        (frame, range)
    }
}
