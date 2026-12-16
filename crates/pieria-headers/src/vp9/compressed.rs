//! The compressed header (VP9 specification 6.3), read for its syntax with the boolean decoder
//! (9.2): the transform and reference modes, and a check that the header is whole. The
//! probability updates it codes are read and passed over, as the decoders Pieria hands VP9 to
//! apply them themselves.

use pieria_bits::BitReader;
use pieria_core::Error;

use super::FrameHeader;
use crate::invalid;

/// `TX_MODE_SELECT`.
const TX_MODE_SELECT: u8 = 4;
/// `reference_mode` values.
const SINGLE_REFERENCE: u8 = 0;
const COMPOUND_REFERENCE: u8 = 1;
const REFERENCE_MODE_SELECT: u8 = 2;

/// The boolean decoder (9.2) over one header or tile.
struct BoolDecoder<'a> {
    bits: BitReader<'a>,
    value: u64,
    range: u64,
    max_bits: u64,
}

impl<'a> BoolDecoder<'a> {
    /// `init_bool(sz)` over all of `data` (9.2.1), refusing a marker bit set.
    fn new(data: &'a [u8]) -> Result<Self, Error> {
        if data.is_empty() {
            return Err(invalid("an empty VP9 boolean coded part"));
        }
        let mut bits = BitReader::new(data);
        let value = bits.read_bits(8)?;
        let mut d = Self {
            bits,
            value,
            range: 255,
            max_bits: 8 * data.len() as u64 - 8,
        };
        if d.read(128)? {
            return Err(invalid("a VP9 boolean decoder's marker bit set"));
        }
        Ok(d)
    }

    /// `read_bool(p)` (9.2.2), refusing to read past the data.
    fn read(&mut self, p: u8) -> Result<bool, Error> {
        let split = 1 + (((self.range - 1) * u64::from(p)) >> 8);
        let bit = if self.value < split {
            self.range = split;
            false
        } else {
            self.range -= split;
            self.value -= split;
            true
        };
        while self.range < 128 {
            if self.max_bits == 0 {
                return Err(invalid("a VP9 boolean coded part read past its end"));
            }
            let new_bit = u64::from(self.bits.read_bit()?);
            self.max_bits -= 1;
            self.range <<= 1;
            self.value = (self.value << 1) | new_bit;
        }
        Ok(bit)
    }

    /// `read_literal(n)` (9.2.4).
    fn literal(&mut self, n: u32) -> Result<u32, Error> {
        let mut x = 0;
        for _ in 0..n {
            x = (x << 1) | u32::from(self.read(128)?);
        }
        Ok(x)
    }

    /// `exit_bool` (9.2.3): the padding left must be zero.
    fn exit(mut self) -> Result<(), Error> {
        while self.max_bits > 0 {
            let n = u32::try_from(self.max_bits.min(32)).unwrap_or(32);
            if self.bits.read_bits(n)? != 0 {
                return Err(invalid("VP9 boolean decoder padding not zero"));
            }
            self.max_bits -= u64::from(n);
        }
        Ok(())
    }

    /// `diff_update_prob` (6.3.3), its value passed over.
    fn diff_update_prob(&mut self) -> Result<(), Error> {
        if self.read(252)? {
            self.term_subexp()?;
        }
        Ok(())
    }

    /// `decode_term_subexp` (6.3.4), its value passed over.
    fn term_subexp(&mut self) -> Result<(), Error> {
        // Up to three flags, each 1 moving on to the next, wider range: 4, 4, 5 or 7 bits, the
        // last with an extra bit for values from 65.
        for bits in [4, 4, 5] {
            if !self.read(128)? {
                self.literal(bits)?;
                return Ok(());
            }
        }
        if self.literal(7)? >= 65 {
            self.read(128)?;
        }
        Ok(())
    }

    /// `n` probabilities each read with `diff_update_prob`.
    fn diff_updates(&mut self, n: usize) -> Result<(), Error> {
        for _ in 0..n {
            self.diff_update_prob()?;
        }
        Ok(())
    }

    /// `n` probabilities each read with `update_mv_prob` (6.3.17).
    fn mv_updates(&mut self, n: usize) -> Result<(), Error> {
        for _ in 0..n {
            if self.read(252)? {
                self.literal(7)?;
            }
        }
        Ok(())
    }
}

/// Reads the compressed header `data` of the frame `h` describes, giving its `tx_mode` and
/// `reference_mode`. Refused where it doesn't read to its end with zero padding.
pub(super) fn parse(data: &[u8], h: &FrameHeader) -> Result<(u8, u8), Error> {
    let mut d = BoolDecoder::new(data)?;
    let tx_mode = if h.quantization.lossless() {
        0
    } else {
        let mode = u8::try_from(d.literal(2)?).unwrap_or(0);
        if mode == 3 {
            mode + u8::from(d.read(128)?)
        } else {
            mode
        }
    };
    if tx_mode == TX_MODE_SELECT {
        // tx_probs_8x8, _16x16 and _32x32: TX_SIZE_CONTEXTS of 1, 2 and 3.
        d.diff_updates(2 * (1 + 2 + 3))?;
    }
    // read_coef_probs: up to the largest transform tx_mode allows.
    for _ in 0..=tx_mode.min(3) {
        if d.literal(1)? == 1 {
            // 2 * 2 * (3 + 5 * 6) contexts of 3 probabilities.
            d.diff_updates(2 * 2 * (3 + 5 * 6) * 3)?;
        }
    }
    d.diff_updates(3)?; // skip_prob
    let mut reference_mode = SINGLE_REFERENCE;
    if !h.intra() {
        reference_mode = inter_probs(&mut d, h)?;
    }
    d.exit()?;
    Ok((tx_mode, reference_mode))
}

/// The compressed header's inter frame part (6.3.9 to 6.3.16), giving `reference_mode`.
fn inter_probs(d: &mut BoolDecoder<'_>, h: &FrameHeader) -> Result<u8, Error> {
    d.diff_updates(7 * 3)?; // inter_mode_probs
    if h.interpolation_filter == super::SWITCHABLE {
        d.diff_updates(4 * 2)?; // interp_filter_probs
    }
    d.diff_updates(4)?; // is_inter_prob
    let bias = &h.ref_frame_sign_bias;
    let compound_allowed = bias.get(2) != bias.get(1) || bias.get(3) != bias.get(1);
    let mode = if compound_allowed && d.read(128)? {
        if d.read(128)? {
            REFERENCE_MODE_SELECT
        } else {
            COMPOUND_REFERENCE
        }
    } else {
        SINGLE_REFERENCE
    };
    if mode == REFERENCE_MODE_SELECT {
        d.diff_updates(5)?; // comp_mode_prob
    }
    if mode != COMPOUND_REFERENCE {
        d.diff_updates(5 * 2)?; // single_ref_prob
    }
    if mode != SINGLE_REFERENCE {
        d.diff_updates(5)?; // comp_ref_prob
    }
    d.diff_updates(4 * 9)?; // y_mode_probs
    d.diff_updates(16 * 3)?; // partition_probs
    // mv_probs: joints; per component sign, classes, class0 bit and offset bits; per component
    // class0 fractions and fractions; then the high precision bits if allowed.
    d.mv_updates(3)?;
    d.mv_updates(2 * (1 + 10 + 1 + 10))?;
    d.mv_updates(2 * (2 * 3 + 3))?;
    if h.allow_high_precision_mv {
        d.mv_updates(2 * 2)?;
    }
    Ok(mode)
}
