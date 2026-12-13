//! The range encoder (RFC 6716, 5.1): symbols written to the front of a frame of a set size,
//! raw bits to its end, as the reference's `entenc.c` does, so that [`super::RangeDecoder`]
//! reads back exactly what was written and both end on the same final range.

use super::{BITRES, CODE_BITS, CODE_BOT, CODE_TOP, SYM_BITS, SYM_MAX, UINT_BITS, ilog};

/// Where the top symbol sits in the state.
const CODE_SHIFT: u32 = CODE_BITS - SYM_BITS - 1;
/// Bits the raw-bit window holds before it must spill a byte.
const WINDOW_SIZE: u32 = 32;

/// Encodes one frame: symbols at the front, raw bits at the end, of `storage` bytes.
#[derive(Debug, Clone)]
pub(crate) struct Encoder {
    /// The frame's bytes, `storage` of them.
    buf: Vec<u8>,
    storage: usize,
    /// Bytes written at the front.
    offs: usize,
    /// Bytes written at the end.
    end_offs: usize,
    /// Raw bits not yet written, and how many.
    end_window: u32,
    nend_bits: u32,
    /// Bits used so far, as `ec_tell` counts them, plus the range's own bits.
    nbits_total: i32,
    rng: u32,
    val: u32,
    /// The byte waiting on a carry, or none before the first.
    rem: i32,
    /// Bytes of all ones waiting on a carry after `rem`.
    ext: u32,
    /// Whether the frame ran out of room.
    error: bool,
}

impl Encoder {
    /// An encoder for a frame of `storage` bytes (`ec_enc_init`).
    pub(crate) fn new(storage: usize) -> Self {
        Self {
            buf: vec![0; storage],
            storage,
            offs: 0,
            end_offs: 0,
            end_window: 0,
            nend_bits: 0,
            nbits_total: CODE_BITS as i32 + 1,
            rng: CODE_TOP,
            val: 0,
            rem: -1,
            ext: 0,
            error: false,
        }
    }

    fn write_byte(&mut self, value: u32) {
        if self.offs + self.end_offs >= self.storage {
            self.error = true;
            return;
        }
        if let Some(b) = self.buf.get_mut(self.offs) {
            *b = value as u8;
        }
        self.offs += 1;
    }

    fn write_byte_at_end(&mut self, value: u32) {
        if self.offs + self.end_offs >= self.storage {
            self.error = true;
            return;
        }
        self.end_offs += 1;
        if let Some(b) = self.buf.get_mut(self.storage - self.end_offs) {
            *b = value as u8;
        }
    }

    /// Writes a symbol with its carry, holding runs of all-ones bytes until the carry into them
    /// is known (`ec_enc_carry_out`).
    fn carry_out(&mut self, c: u32) {
        if c == SYM_MAX {
            self.ext += 1;
            return;
        }
        let carry = c >> SYM_BITS;
        if self.rem >= 0 {
            self.write_byte(self.rem as u32 + carry);
        }
        for _ in 0..self.ext {
            self.write_byte((SYM_MAX + carry) & SYM_MAX);
        }
        self.ext = 0;
        self.rem = (c & SYM_MAX) as i32;
    }

    fn normalize(&mut self) {
        while self.rng <= CODE_BOT {
            self.carry_out(self.val >> CODE_SHIFT);
            self.val = (self.val << SYM_BITS) & (CODE_TOP - 1);
            self.rng <<= SYM_BITS;
            self.nbits_total += SYM_BITS as i32;
        }
    }

    /// Codes the symbol `[fl, fh)` of a total `ft` (`ec_encode`).
    pub(crate) fn encode(&mut self, fl: u32, fh: u32, ft: u32) {
        let r = self.rng / ft;
        if fl > 0 {
            self.val = self.val.wrapping_add(self.rng - r * (ft - fl));
            self.rng = r * (fh - fl);
        } else {
            self.rng -= r * (ft - fh);
        }
        self.normalize();
    }

    /// Codes the symbol `[fl, fh)` of a total `1 << bits` (`ec_encode_bin`).
    pub(crate) fn encode_bin(&mut self, fl: u32, fh: u32, bits: u32) {
        let r = self.rng >> bits;
        if fl > 0 {
            self.val = self.val.wrapping_add(self.rng - r * ((1 << bits) - fl));
            self.rng = r * (fh - fl);
        } else {
            self.rng -= r * ((1 << bits) - fh);
        }
        self.normalize();
    }

    /// Codes a bit that is one with probability `1 / (1 << logp)` (`ec_enc_bit_logp`).
    pub(crate) fn bit_logp(&mut self, bit: bool, logp: u32) {
        let s = self.rng >> logp;
        let r = self.rng - s;
        if bit {
            self.val = self.val.wrapping_add(r);
        }
        self.rng = if bit { s } else { r };
        self.normalize();
    }

    /// Codes symbol `s` of an inverse cumulative table with a total of `1 << ftb`
    /// (`ec_enc_icdf`).
    pub(crate) fn icdf(&mut self, s: usize, icdf: &[u8], ftb: u32) {
        let at = |i: usize| u32::from(icdf.get(i).copied().unwrap_or(0));
        let r = self.rng >> ftb;
        if s > 0 {
            self.val = self.val.wrapping_add(self.rng - r * at(s - 1));
            self.rng = r * (at(s - 1) - at(s));
        } else {
            self.rng -= r * at(s);
        }
        self.normalize();
    }

    /// Writes `bits` raw bits of `value` at the end of the frame (`ec_enc_bits`).
    pub(crate) fn bits(&mut self, value: u32, bits: u32) {
        let mut window = self.end_window;
        let mut used = self.nend_bits;
        if used + bits > WINDOW_SIZE {
            loop {
                self.write_byte_at_end(window & SYM_MAX);
                window >>= SYM_BITS;
                used -= SYM_BITS;
                if used < SYM_BITS {
                    break;
                }
            }
        }
        window |= value.checked_shl(used).unwrap_or(0);
        self.end_window = window;
        self.nend_bits = used + bits;
        self.nbits_total += bits as i32;
    }

    /// Codes `fl`, below `ft`, uniformly (`ec_enc_uint`, 4.1.5).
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

    /// Whole bits used so far, rounded up (`ec_tell`).
    pub(crate) fn tell(&self) -> i32 {
        self.nbits_total - ilog(self.rng) as i32
    }

    /// Bits used so far in eighths, rounded up (`ec_tell_frac`).
    pub(crate) fn tell_frac(&self) -> i32 {
        let nbits = self.nbits_total << BITRES;
        let mut l = ilog(self.rng);
        let mut r = self.rng >> (l - 16);
        for _ in 0..BITRES {
            r = (r * r) >> 15;
            let b = r >> 16;
            l = (l << 1) | b;
            r >>= b;
        }
        nbits - l as i32
    }

    /// Counts the frame as full, every bit left read as zero: what a silent CELT frame says.
    pub(crate) fn fill_tell(&mut self) {
        let total = self.storage as i32 * 8;
        self.nbits_total += total - self.tell();
    }

    /// Shrinks the frame to `size` bytes, moving the raw bits written to its new end
    /// (`ec_enc_shrink`).
    pub(crate) fn shrink(&mut self, size: usize) {
        let size = size.max(self.offs + self.end_offs).min(self.storage);
        let from = self.storage - self.end_offs;
        self.buf
            .copy_within(from..self.storage, size - self.end_offs);
        self.storage = size;
        self.buf.truncate(size);
    }

    /// The frame's size in bytes.
    pub(crate) fn storage(&self) -> usize {
        self.storage
    }

    /// The current range: after the last symbol, the frame's final range.
    pub(crate) fn range(&self) -> u32 {
        self.rng
    }

    /// Writes the fewest bits that decode every symbol so far whatever follows, then the raw
    /// bits, and gives the frame with its final range (`ec_enc_done`).
    pub(crate) fn done(mut self) -> (Vec<u8>, u32) {
        let range = self.rng;
        let mut l = CODE_BITS as i32 - ilog(self.rng) as i32;
        let mut msk = (CODE_TOP - 1) >> l;
        let mut end = self.val.wrapping_add(msk) & !msk;
        if (end | msk) >= self.val.wrapping_add(self.rng) {
            l += 1;
            msk >>= 1;
            end = self.val.wrapping_add(msk) & !msk;
        }
        while l > 0 {
            self.carry_out(end >> CODE_SHIFT);
            end = (end << SYM_BITS) & (CODE_TOP - 1);
            l -= SYM_BITS as i32;
        }
        if self.rem >= 0 || self.ext > 0 {
            self.carry_out(0);
        }
        let mut window = self.end_window;
        let mut used = self.nend_bits;
        while used >= SYM_BITS {
            self.write_byte_at_end(window & SYM_MAX);
            window >>= SYM_BITS;
            used -= SYM_BITS;
        }
        if !self.error {
            let gap = self.offs..self.storage - self.end_offs;
            if let Some(g) = self.buf.get_mut(gap) {
                g.fill(0);
            }
            if used > 0 {
                if self.end_offs >= self.storage {
                    self.error = true;
                } else {
                    let l = -l;
                    if self.offs + self.end_offs >= self.storage && (l as u32) < used {
                        window &= (1 << l) - 1;
                        self.error = true;
                    }
                    if let Some(b) = self.buf.get_mut(self.storage - self.end_offs - 1) {
                        *b |= window as u8;
                    }
                }
            }
        }
        (self.buf, range)
    }
}
