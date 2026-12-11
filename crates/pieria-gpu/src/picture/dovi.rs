//! Dolby Vision profile 5 before the picture shader (the `dolby-vision-5` feature): what a
//! decoder asks for each picture ([`Reshaping`]), and one picture's RPU laid out for
//! `shaders/dovi5.comp` ([`params`]). The pass turns a decoded 10-bit base layer into 10-bit
//! narrow-range BT.2020 PQ Y'CbCr as `pieria_dolby_vision`'s CPU reference does, so the picture
//! shader then takes it as an HDR10 picture with chroma at H.273's location 0.

use pieria_dolby_vision::{ChromaPiece, Step};

use crate::decode::DecodeError;

/// Where a decoder gets the composer and conversion for each picture it puts out.
pub trait Reshaping {
    /// What the RPU of the picture that came from the units tagged `tag` (`set_tag`) says.
    fn step(&mut self, tag: Option<u64>) -> Result<Step, DecodeError>;

    /// The picture from the units tagged `tag` won't be put out (skipped, dropped, never meant
    /// for output, or let go unseen), so its RPU won't be asked for.
    fn unshown(&mut self, tag: Option<u64>);
}

/// Regression pieces each chroma component may have: 17 pivots at most.
pub(crate) const PIECES: usize = 16;
/// A regression piece's constant and coefficients, all three orders.
pub(crate) const TERMS: usize = 22;
/// Where each component's pivot bounds start in [`params`]' bytes: after `YCCtoRGB`'s three
/// rows, the LMS-to-RGB rows' high parts and low parts, and the offsets' and scale's high and
/// low parts, each four floats.
pub(crate) const BOUNDS: usize = 16 * 3 * 3 + 16 * 2;
/// Where the denominator and the HDR depth are.
pub(crate) const WORDS: usize = BOUNDS + 16 * 3;
/// Where the tables start: after the bounds as four integers each, and four words.
pub(crate) const TABLES: usize = WORDS + 16;
/// Where the luma table, the chroma tables, the orders and the coefficients start.
pub(crate) const LUMA: usize = TABLES;
pub(crate) const CHROMA: usize = LUMA + 4 * 1024;
pub(crate) const ORDERS: usize = CHROMA + 4 * 2048;
pub(crate) const COEFS: usize = ORDERS + 4 * 2 * PIECES;
/// The bytes [`params`] fills.
pub(crate) const PARAMS_BYTES: usize = COEFS + 8 * 2 * PIECES * TERMS;
/// The bit of a chroma table's entry that says it names a regression piece.
pub(crate) const REGRESSION: u32 = 0x8000_0000;

/// `step` laid out as `dovi5.comp`'s `Params`: the conversion's matrices and offsets as floats
/// (the LMS-to-RGB matrix, the offsets and the scale as high and low parts, which sum to them
/// within 2^-48 of their size),
/// each component's pivot bounds, the denominator and HDR depth, I for each base layer value,
/// P's and T's composed value for each of theirs (or the regression piece to evaluate), and each
/// regression piece's coefficients split as `hi * 2^20 + lo`. Only a 10-bit base layer is taken,
/// as profile 5 has.
pub fn params(step: &Step) -> Result<Vec<u8>, DecodeError> {
    let composer = &step.composer;
    if composer.bl_bit_depth() != 10 {
        return Err(DecodeError::Unsupported(
            "a Dolby Vision base layer of other than 10 bits".to_owned(),
        ));
    }
    let parts = step.conversion.parts();
    let mut out = Vec::with_capacity(PARAMS_BYTES);
    let float = |out: &mut Vec<u8>, v: f64| out.extend_from_slice(&(v as f32).to_le_bytes());
    let low = |v: f64| v - f64::from(v as f32);
    for row in parts.ycc {
        row.iter().for_each(|&v| float(&mut out, v));
        float(&mut out, 0.0);
    }
    for part in [|v: f64| v, low] {
        for row in parts.lms_to_rgb {
            row.iter().for_each(|&v| float(&mut out, part(v)));
            float(&mut out, 0.0);
        }
    }
    for part in [|v: f64| v, low] {
        parts.offset.iter().for_each(|&v| float(&mut out, part(v)));
        float(&mut out, part(parts.scale));
    }
    for cmp in 0..3 {
        let [first, last] = composer.pivot_bounds(cmp).unwrap_or([0, 0]);
        for v in [first, last, 0, 0] {
            out.extend_from_slice(&i32::try_from(v).unwrap_or(0).to_le_bytes());
        }
    }
    let words = [
        u32::from(composer.coefficient_log2_denom()),
        u32::from(composer.hdr_bit_depth()),
        0,
        0,
    ];
    words
        .iter()
        .for_each(|w| out.extend_from_slice(&w.to_le_bytes()));
    for s in 0..1024u16 {
        out.extend_from_slice(&u32::from(composer.luma(s)).to_le_bytes());
    }
    for cmp in 1..3 {
        for s in 0..1024u16 {
            let entry = match composer.chroma_piece(cmp, s) {
                Some(ChromaPiece::Value(v)) => u32::from(v),
                Some(ChromaPiece::Regression(i)) => REGRESSION | u32::try_from(i).unwrap_or(0),
                None => 0,
            };
            out.extend_from_slice(&entry.to_le_bytes());
        }
    }
    let regressions = [composer.regressions(1), composer.regressions(2)];
    for pieces in &regressions {
        for i in 0..PIECES {
            let orders = pieces
                .get(i)
                .and_then(Option::as_ref)
                .map_or(0, |r| r.coefs.len());
            out.extend_from_slice(&u32::try_from(orders).unwrap_or(0).to_le_bytes());
        }
    }
    for pieces in &regressions {
        for i in 0..PIECES {
            let r = pieces.get(i).and_then(Option::as_ref);
            let constant = r.map(|r| r.constant);
            let coefs = r.map(|r| r.coefs.iter().flatten().copied().collect::<Vec<_>>());
            let all = constant.into_iter().chain(coefs.unwrap_or_default());
            let mut terms: Vec<i128> = all.collect();
            terms.resize(TERMS, 0);
            for fp in terms {
                let hi = i32::try_from(fp >> 20).map_err(|_| {
                    DecodeError::Internal("a regression coefficient past CCM's ranges")
                })?;
                let lo = u32::try_from(fp & 0xF_FFFF).unwrap_or(0);
                out.extend_from_slice(&hi.to_le_bytes());
                out.extend_from_slice(&lo.to_le_bytes());
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests;
