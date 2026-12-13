//! The composer of ETSI GS CCM 001 V1.1.1, clause 5.4, for a single-layer stream: each base
//! layer sample mapped through its component's polynomial or regression (MMR) piece, then
//! rounded and clipped to the HDR signal's depth (5.4.3.3) with `disable_residual_flag` taken
//! as 1, as 5.3.2 says it is when there is no enhancement layer.
//!
//! The arithmetic is CCM's fixed point, done in 128-bit integers so no coefficient the bounds
//! below allow can overflow it.

use pieria_core::Error;
use pieria_headers::dolby_vision::rpu::{Coef, Frame, Piece, Sequence};

/// The bounds CCM 5.3.3.2 puts on `poly_coef_int`.
const POLY_INT: (i64, i64) = (-64, 63);
/// The bounds CCM 5.3.3.3 puts on `mmr_constant_int` and `mmr_coef_int`.
const MMR_INT: (i64, i64) = (-65_536, 65_535);

/// What [`Composer::chroma_piece`] finds for a chroma sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromaPiece {
    /// The composed value: the sample's piece is a polynomial.
    Value(u16),
    /// The sample's piece is the regression with this index among its component's pieces.
    Regression(usize),
}

/// A regression piece in CCM's fixed point (5.3.3.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Regression {
    /// `fp_mmr_constant`.
    pub constant: i128,
    /// `fp_mmr_coef`, seven for each order.
    pub coefs: Vec<[i128; 7]>,
}

/// One frame's composing metadata, checked, with each coefficient in fixed point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composer {
    bl_bits: u32,
    hdr_bits: u32,
    denom: u32,
    components: [Component; 3],
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Component {
    /// `pivot_value`: `pred_pivot_value` summed (CCM 5.3.2's `Assign_pivot_values`).
    pivots: Vec<i64>,
    /// One mapping between each two pivots.
    pieces: Vec<Mapping>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mapping {
    /// `fp_poly_coef`, lowest order first.
    Polynomial(Vec<i128>),
    /// `fp_mmr_constant` and seven `fp_mmr_coef` per order.
    Mmr {
        constant: i128,
        coefs: Vec<[i128; 7]>,
    },
}

impl Composer {
    /// The composer for an RPU's `frame`, under `sequence`. Refused: floating-point
    /// coefficients, an explicit chroma resampling filter or a `mapping_chroma_format_idc` other
    /// than 0 (4:2:0, which is all CCM's process handles; observed in profile 8.1), base layer depths other than 8 and 10 bits and HDR depths other than 10
    /// and 12 (CCM 5.3.2), pivots past the base layer's largest value, regression for luma
    /// (5.3.3.1), coefficients outside 5.3.3's ranges, and pieces given by their end points
    /// (`linear_interp_flag`), for which CCM has no composing process.
    pub fn new(sequence: &Sequence, frame: &Frame) -> Result<Self, Error> {
        if sequence.coefficient_data_type != 0 {
            return Err(unsupported("floating-point composing coefficients"));
        }
        if sequence.chroma_resampling_explicit_filter {
            return Err(unsupported("an explicit chroma resampling filter"));
        }
        if frame.mapping_chroma_format_idc != 0 {
            return Err(unsupported("a mapping chroma format other than 4:2:0"));
        }
        let bl_bits = u32::from(sequence.bl_bit_depth_minus8) + 8;
        if bl_bits != 8 && bl_bits != 10 {
            return Err(unsupported("a base layer of other than 8 or 10 bits"));
        }
        let hdr_bits = u32::from(sequence.vdr_bit_depth_minus8) + 8;
        if hdr_bits != 10 && hdr_bits != 12 {
            return Err(unsupported("an HDR signal of other than 10 or 12 bits"));
        }
        let denom = u32::from(sequence.coefficient_log2_denom);
        let mut components = Vec::with_capacity(3);
        for (cmp, (pred, pieces)) in frame.pivots.iter().zip(&frame.pieces).enumerate() {
            components.push(component(cmp, pred, pieces, bl_bits, denom)?);
        }
        let components = <[Component; 3]>::try_from(components)
            .map_err(|_| invalid("composing metadata without three components"))?;
        Ok(Self {
            bl_bits,
            hdr_bits,
            denom,
            components,
        })
    }

    /// The base layer's bits per sample.
    pub fn bl_bit_depth(&self) -> u8 {
        small(self.bl_bits)
    }

    /// The composed (HDR) signal's bits per sample.
    pub fn hdr_bit_depth(&self) -> u8 {
        small(self.hdr_bits)
    }

    /// The composed I for a base layer luma sample.
    pub fn luma(&self, s: u16) -> u16 {
        let s = self.sample(s);
        let v = match self.piece(0, s) {
            Some(Mapping::Polynomial(coefs)) => self.polynomial(0, coefs, s),
            _ => 0,
        };
        self.reconstruct(v)
    }

    /// The composed P and T for a chroma sample's base layer values: `s[0]` the luma
    /// downsampled to the chroma sample ([`crate::luma_at_chroma`]), `s[1]` and `s[2]` its
    /// two chroma values.
    pub fn chroma(&self, s: [u16; 3]) -> [u16; 2] {
        let s = s.map(|v| self.sample(v));
        [1, 2].map(|cmp| {
            let own = s.get(cmp).copied().unwrap_or(0);
            let v = match self.piece(cmp, own) {
                Some(Mapping::Polynomial(coefs)) => self.polynomial(cmp, coefs, own),
                Some(Mapping::Mmr { constant, coefs }) => self.mmr(*constant, coefs, s),
                None => 0,
            };
            self.reconstruct(v)
        })
    }

    /// A sample as CCM reads it: `BL_bit_depth` bits, so larger values are taken as the
    /// largest.
    fn sample(&self, s: u16) -> i64 {
        i64::from(s).min((1 << self.bl_bits) - 1)
    }

    /// The piece for sample `s` of component `cmp` (CCM 5.4.2.2). CCM's pseudo-code gives a
    /// sample at or above the last pivot an index one past the last piece, where the RPU sends
    /// none; such samples take the last piece, which clamps them to the last pivot.
    fn piece(&self, cmp: usize, s: i64) -> Option<&Mapping> {
        let c = self.components.get(cmp)?;
        c.pieces.get(self.piece_index(cmp, s))
    }

    /// The index of [`Composer::piece`]'s piece.
    fn piece_index(&self, cmp: usize, s: i64) -> usize {
        let Some(c) = self.components.get(cmp) else {
            return 0;
        };
        c.pivots
            .iter()
            .skip(1)
            .position(|&p| s < p)
            .unwrap_or(c.pieces.len().saturating_sub(1))
    }

    /// `coefficient_log2_denom`.
    pub fn coefficient_log2_denom(&self) -> u8 {
        small(self.denom)
    }

    /// Component `cmp`'s first and last `pivot_value`, which regression clamps its inputs to.
    pub fn pivot_bounds(&self, cmp: usize) -> Option<[i64; 2]> {
        match self.components.get(cmp).map(|c| c.pivots.as_slice()) {
            Some([first, .., last]) => Some([*first, *last]),
            _ => None,
        }
    }

    /// What chroma component `cmp` (1 or 2) does with a sample of its own value `s`, for a
    /// processor that evaluates regression itself: the composed value where the sample's piece
    /// is a polynomial, which depends on that sample alone, or which regression piece it is.
    pub fn chroma_piece(&self, cmp: usize, s: u16) -> Option<ChromaPiece> {
        let s = self.sample(s);
        match self.piece(cmp, s)? {
            Mapping::Polynomial(coefs) => Some(ChromaPiece::Value(
                self.reconstruct(self.polynomial(cmp, coefs, s)),
            )),
            Mapping::Mmr { .. } => Some(ChromaPiece::Regression(self.piece_index(cmp, s))),
        }
    }

    /// Component `cmp`'s pieces, each as a [`Regression`] where it is one.
    pub fn regressions(&self, cmp: usize) -> Vec<Option<Regression>> {
        let Some(c) = self.components.get(cmp) else {
            return Vec::new();
        };
        c.pieces
            .iter()
            .map(|p| match p {
                Mapping::Mmr { constant, coefs } => Some(Regression {
                    constant: *constant,
                    coefs: coefs.clone(),
                }),
                Mapping::Polynomial(_) => None,
            })
            .collect()
    }

    /// `s` clamped to component `cmp`'s first and last pivots.
    fn clamped(&self, cmp: usize, s: i64) -> i64 {
        match self.components.get(cmp).map(|c| c.pivots.as_slice()) {
            Some([first, .., last]) => s.clamp(*first, *last),
            _ => s,
        }
    }

    /// CCM 5.4.2.3.2: the polynomial at `s`, as a 16-bit mapped sample.
    fn polynomial(&self, cmp: usize, coefs: &[i128], s: i64) -> i64 {
        let s = i128::from(self.clamped(cmp, s));
        let mut ss: i128 = 1;
        let mut shift: u32 = 20;
        let mut vv: i128 = 0;
        for c in coefs {
            vv += c * (ss << shift);
            ss *= s;
            shift = shift.saturating_sub(self.bl_bits);
        }
        self.mapped(vv)
    }

    /// CCM 5.4.2.3.3: the regression at the clamped `s`, as a 16-bit mapped sample.
    fn mmr(&self, constant: i128, coefs: &[[i128; 7]], s: [i64; 3]) -> i64 {
        let [s0, s1, s2] = [0, 1, 2].map(|cmp| self.clamped(cmp, s.get(cmp).copied().unwrap_or(0)));
        let one = 20 - self.bl_bits;
        let two = 20 - 2 * self.bl_bits;
        let first = [
            s0 << one,
            s1 << one,
            s2 << one,
            (s0 * s1) << two,
            (s0 * s2) << two,
            (s1 * s2) << two,
        ];
        let [t1, t2, t3, t4, t5, t6] = first;
        let t7 = (t4 * t3) >> 20;
        let terms1 = [t1, t2, t3, t4, t5, t6, t7];
        let terms2 = [
            (s0 * s0) << two,
            (s1 * s1) << two,
            (s2 * s2) << two,
            (t4 * t4) >> 20,
            (t5 * t5) >> 20,
            (t6 * t6) >> 20,
            (t7 * t7) >> 20,
        ];
        let mut terms3 = [0i64; 7];
        for ((out, a), b) in terms3.iter_mut().zip(terms1).zip(terms2) {
            *out = (a * b) >> 20;
        }
        let mut rr = constant << 20;
        for (order, terms) in coefs.iter().zip([terms1, terms2, terms3]) {
            for (c, t) in order.iter().zip(terms) {
                rr += c * i128::from(t);
            }
        }
        self.mapped(rr)
    }

    /// The end of both mappings: negatives to 0, down by `4 + coefficient_log2_denom` bits,
    /// and no more than 16 bits.
    fn mapped(&self, vv: i128) -> i64 {
        let v = vv.max(0) >> (4 + self.denom);
        i64::try_from(v.min(0xFFFF)).unwrap_or(0xFFFF)
    }

    /// CCM 5.4.3.3 without a residual: rounded to the HDR depth and clipped.
    fn reconstruct(&self, v: i64) -> u16 {
        let h = (v + (1 << (15 - self.hdr_bits))) >> (16 - self.hdr_bits);
        let max = (1i64 << self.hdr_bits) - 1;
        u16::try_from(h.clamp(0, max)).unwrap_or(0)
    }
}

/// One component's pivots and pieces, checked.
fn component(
    cmp: usize,
    pred: &[u16],
    pieces: &[Piece],
    bl_bits: u32,
    denom: u32,
) -> Result<Component, Error> {
    if pred.len() < 2 || pieces.len() + 1 != pred.len() {
        return Err(invalid(
            "a mapping without one piece between each two pivots",
        ));
    }
    let mut pivots = Vec::with_capacity(pred.len());
    let mut sum = 0i64;
    for &p in pred {
        sum += i64::from(p);
        if sum >= 1 << bl_bits {
            return Err(invalid("a pivot past the base layer's largest value"));
        }
        pivots.push(sum);
    }
    let pieces = pieces
        .iter()
        .map(|p| mapping(cmp, p, denom))
        .collect::<Result<_, _>>()?;
    Ok(Component { pivots, pieces })
}

fn mapping(cmp: usize, piece: &Piece, denom: u32) -> Result<Mapping, Error> {
    match piece {
        Piece::Polynomial { coefs, .. } if coefs.len() > 3 => {
            Err(invalid("a polynomial above second order"))
        }
        Piece::Polynomial { coefs, .. } => Ok(Mapping::Polynomial(
            coefs
                .iter()
                .map(|c| fixed(*c, denom, POLY_INT))
                .collect::<Result<_, _>>()?,
        )),
        Piece::Mmr { .. } if cmp == 0 => Err(invalid("a regression mapping for luma")),
        Piece::Mmr { coefs, .. } if coefs.len() > 3 => {
            Err(invalid("a regression above third order"))
        }
        Piece::Mmr {
            constant, coefs, ..
        } => {
            let mut orders = Vec::with_capacity(coefs.len());
            for order in coefs {
                let mut fp = [0i128; 7];
                for (out, c) in fp.iter_mut().zip(order) {
                    *out = fixed(*c, denom, MMR_INT)?;
                }
                orders.push(fp);
            }
            Ok(Mapping::Mmr {
                constant: fixed(*constant, denom, MMR_INT)?,
                coefs: orders,
            })
        }
        Piece::Linear(_) => Err(unsupported("a mapping piece given by its end points")),
    }
}

/// A coefficient in fixed point: `(int << coefficient_log2_denom) + frac` (CCM 5.3.3).
fn fixed(c: Coef, denom: u32, (low, high): (i64, i64)) -> Result<i128, Error> {
    if !(low..=high).contains(&c.int) || c.frac >= 1 << denom {
        return Err(invalid("a composing coefficient out of its range"));
    }
    Ok((i128::from(c.int) << denom) + i128::from(c.frac))
}

fn small(v: u32) -> u8 {
    u8::try_from(v).unwrap_or(u8::MAX)
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

#[cfg(test)]
mod tests;
