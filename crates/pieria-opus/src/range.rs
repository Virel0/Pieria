//! The range decoder every Opus frame is coded with (RFC 6716, 4.1): symbols read from the
//! front of the frame through the range, and raw bits read from its end.
//!
//! The decoder never fails: past the end of the frame it reads zero bytes, as 4.1.1 says, and a
//! value out of range is clamped (4.1.5), so a damaged frame decodes to something bounded rather
//! than stopping halfway.

/// Bits in a symbol: the coder works a byte at a time.
const SYM_BITS: u32 = 8;
/// Bits of state.
const CODE_BITS: u32 = 32;
/// The largest symbol.
const SYM_MAX: u32 = (1 << SYM_BITS) - 1;
/// The top of the range: the state's highest bit.
const CODE_TOP: u32 = 1 << (CODE_BITS - 1);
/// Below this, the range is normalized by shifting in a byte.
const CODE_BOT: u32 = CODE_TOP >> SYM_BITS;
/// Bits of the first byte that don't fit in the first normalization.
const CODE_EXTRA: u32 = (CODE_BITS - 2) % SYM_BITS + 1;
/// Values wider than this are coded as a symbol and raw bits (`ec_dec_uint`, 4.1.5).
const UINT_BITS: u32 = 8;
/// Fractional bits in [`RangeDecoder::tell_frac`]'s count.
pub(crate) const BITRES: u32 = 3;

/// Decodes one frame's symbols and raw bits.
#[derive(Debug, Clone)]
pub(crate) struct RangeDecoder<'a> {
    buf: &'a [u8],
    /// Bytes of `buf` that belong to the frame; the end, where raw bits start, is here.
    storage: usize,
    /// The next byte to read from the front.
    offs: usize,
    /// Bytes read from the end.
    end_offs: usize,
    /// Raw bits read from the end and not yet used.
    end_window: u32,
    /// How many bits `end_window` holds.
    nend_bits: u32,
    /// Bits used so far, as `ec_tell` counts them, plus the range's own bits.
    nbits_total: i32,
    rng: u32,
    val: u32,
    /// The scale of the last `decode`, for the `update` that follows it.
    ext: u32,
    /// The last byte read, part of whose bits are still to come.
    rem: u32,
}

impl<'a> RangeDecoder<'a> {
    /// A decoder for the frame `buf` (4.1.1).
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        let mut d = Self {
            buf,
            storage: buf.len(),
            offs: 0,
            end_offs: 0,
            end_window: 0,
            nend_bits: 0,
            #[expect(clippy::cast_possible_wrap, reason = "a small constant")]
            nbits_total: (CODE_BITS + 1 - ((CODE_BITS - CODE_EXTRA) / SYM_BITS) * SYM_BITS) as i32,
            rng: 1 << CODE_EXTRA,
            val: 0,
            ext: 0,
            rem: 0,
        };
        d.rem = d.read_byte();
        d.val = d.rng - 1 - (d.rem >> (SYM_BITS - CODE_EXTRA));
        d.normalize();
        d
    }

    fn read_byte(&mut self) -> u32 {
        if self.offs < self.storage {
            let b = self.buf.get(self.offs).copied().unwrap_or(0);
            self.offs += 1;
            u32::from(b)
        } else {
            0
        }
    }

    fn read_byte_from_end(&mut self) -> u32 {
        if self.end_offs < self.storage {
            self.end_offs += 1;
            let at = self.storage - self.end_offs;
            u32::from(self.buf.get(at).copied().unwrap_or(0))
        } else {
            0
        }
    }

    /// Shifts bytes in until the range is wider than [`CODE_BOT`] (4.1.2.1).
    fn normalize(&mut self) {
        while self.rng <= CODE_BOT {
            self.nbits_total += SYM_BITS as i32;
            self.rng <<= SYM_BITS;
            let last = self.rem;
            self.rem = self.read_byte();
            let sym = ((last << SYM_BITS) | self.rem) >> (SYM_BITS - CODE_EXTRA);
            self.val = (self.val << SYM_BITS).wrapping_add(SYM_MAX & !sym) & (CODE_TOP - 1);
        }
    }

    /// The cumulative frequency the next symbol of a distribution totalling `ft` lies at
    /// (`ec_decode`, 4.1.2); [`RangeDecoder::update`] must follow.
    pub(crate) fn decode(&mut self, ft: u32) -> u32 {
        self.ext = self.rng / ft.max(1);
        let s = self.val / self.ext.max(1);
        ft - (s + 1).min(ft)
    }

    /// [`RangeDecoder::decode`] for a total of `1 << bits`.
    pub(crate) fn decode_bin(&mut self, bits: u32) -> u32 {
        self.ext = self.rng >> bits;
        let s = self.val / self.ext.max(1);
        (1 << bits) - (s + 1).min(1 << bits)
    }

    /// Takes the symbol from `fl` to `fh` of `ft` out of the range (`ec_dec_update`).
    pub(crate) fn update(&mut self, fl: u32, fh: u32, ft: u32) {
        let s = self.ext.wrapping_mul(ft - fh);
        self.val = self.val.wrapping_sub(s);
        self.rng = if fl > 0 {
            self.ext.wrapping_mul(fh - fl)
        } else {
            self.rng.wrapping_sub(s)
        };
        self.normalize();
    }

    /// A bit whose probability of being 1 is `1 / (1 << logp)` (4.1.3.1).
    pub(crate) fn bit_logp(&mut self, logp: u32) -> bool {
        let r = self.rng;
        let d = self.val;
        let s = r >> logp;
        let one = d < s;
        if !one {
            self.val = d - s;
        }
        self.rng = if one { s } else { r - s };
        self.normalize();
        one
    }

    /// A symbol from an inverse cumulative distribution totalling `1 << ftb` (4.1.3.3).
    pub(crate) fn icdf(&mut self, icdf: &[u8], ftb: u32) -> usize {
        let mut s = self.rng;
        let d = self.val;
        let r = s >> ftb;
        let mut t;
        let mut k = 0;
        loop {
            t = s;
            // A table's last entry is 0, so a well-formed table always stops; past its end a
            // 0 stops the search all the same.
            s = r.wrapping_mul(u32::from(icdf.get(k).copied().unwrap_or(0)));
            if d >= s {
                break;
            }
            k += 1;
        }
        self.val = d - s;
        self.rng = t - s;
        self.normalize();
        k
    }

    /// A value from 0 to `ft - 1`, coded uniformly (4.1.5); `ft` is at least 2. A value past
    /// the range, which only a damaged frame codes, gives `ft - 1`.
    pub(crate) fn uint(&mut self, ft: u32) -> u32 {
        let top = ft.saturating_sub(1);
        let ftb = ilog(top);
        if ftb > UINT_BITS {
            let ftb = ftb - UINT_BITS;
            let ft = (top >> ftb) + 1;
            let s = self.decode(ft);
            self.update(s, s + 1, ft);
            let t = (s << ftb) | self.bits(ftb);
            t.min(top)
        } else {
            let s = self.decode(ft);
            self.update(s, s + 1, ft);
            s
        }
    }

    /// `bits` raw bits from the end of the frame, 0 to 25 (4.1.4).
    pub(crate) fn bits(&mut self, bits: u32) -> u32 {
        let mut window = self.end_window;
        let mut available = self.nend_bits;
        if available < bits {
            loop {
                window |= self.read_byte_from_end() << available;
                available += SYM_BITS;
                if available > 32 - SYM_BITS {
                    break;
                }
            }
        }
        let value = window & ((1u64 << bits) - 1) as u32;
        self.end_window = window.checked_shr(bits).unwrap_or(0);
        self.nend_bits = available - bits;
        self.nbits_total += bits as i32;
        value
    }

    /// Whole bits used so far, rounded up (`ec_tell`, 4.1.6).
    pub(crate) fn tell(&self) -> i32 {
        self.nbits_total - ilog(self.rng) as i32
    }

    /// Bits used so far in eighths, rounded up (`ec_tell_frac`, 4.1.6.2).
    pub(crate) fn tell_frac(&self) -> u32 {
        #[expect(
            clippy::cast_sign_loss,
            reason = "the count starts positive and only grows"
        )]
        let nbits = (self.nbits_total as u32) << BITRES;
        let mut l = ilog(self.rng);
        let mut r = self.rng >> (l - 16);
        for _ in 0..BITRES {
            r = (r * r) >> 15;
            let b = r >> 16;
            l = (l << 1) | b;
            r >>= b;
        }
        nbits - l
    }

    /// Counts every bit left in the frame as read, so [`RangeDecoder::tell`] gives the frame's
    /// size: a silent CELT frame says nothing more.
    pub(crate) fn skip_to_end(&mut self) {
        let total = self.storage as i32 * 8;
        self.nbits_total += total - self.tell();
    }

    /// Ends the frame `bytes` earlier: Opus's redundant CELT frame sits at the end of a SILK or
    /// hybrid frame, after the bits the main frame reads (RFC 6716, 4.5.1).
    pub(crate) fn shrink(&mut self, bytes: usize) {
        self.storage = self.storage.saturating_sub(bytes);
    }

    /// The final range, which encoders report so a decoder can check it decoded a frame as they
    /// coded it.
    pub(crate) fn range(&self) -> u32 {
        self.rng
    }

    /// The frame's size in bytes.
    pub(crate) fn storage(&self) -> usize {
        self.storage
    }
}

/// The number of bits needed to write `v`: 0 for 0 (`EC_ILOG`).
pub(crate) fn ilog(v: u32) -> u32 {
    32 - v.leading_zeros()
}

#[allow(
    dead_code,
    reason = "the CELT frame encoder, which uses it, comes in a following change"
)]
pub(crate) mod encoder;
#[cfg(test)]
mod tests;
