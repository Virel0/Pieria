//! Choosing how each macroblock is coded, and coding it.

mod inter;
mod intra;
#[cfg(test)]
mod tests;

use crate::blocks::{code_chroma, most_bits, predict_chroma};
use crate::cost::Lambda;
use crate::intra::Around;
use crate::mb::{Kind, Mb, Vector};
use crate::mvpred;
use crate::plane::{Samples, Window};
use crate::quant::Quant;

/// Standing for the prediction mode of a 4x4 block that isn't there.
pub(crate) const NO_MODE: u8 = 0xFF;

/// The bits a macroblock's levels may be estimated at before it is sent as I_PCM: under the
/// 3200 it may take (A.3.1) by enough for the estimate's error and the rest of its syntax.
const PCM_BITS: usize = 2_600;

/// What a macroblock is coded beside.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Near {
    /// Samples as they are before deblocking.
    pub(crate) luma: Around<16, 16>,
    pub(crate) above_right: [u8; 8],
    pub(crate) chroma: [Around<8, 8>; 2],
    pub(crate) motion: mvpred::Around,
    /// The prediction modes of the 4x4 blocks left, from the top, and above, from the left:
    /// DC's for a macroblock that isn't I_NxN, [`NO_MODE`] for none.
    pub(crate) left_modes: [u8; 4],
    pub(crate) above_modes: [u8; 4],
}

/// A macroblock coded.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Coded {
    pub(crate) mb: Mb,
    pub(crate) samples: Samples,
    /// The modes of its right 4x4 blocks and its lower ones, as [`Near`] gives them.
    pub(crate) right_modes: [u8; 4],
    pub(crate) lower_modes: [u8; 4],
}

/// The coding of a picture's macroblocks at one QP.
#[derive(Clone, Copy)]
pub(crate) struct Analyst {
    qp: u8,
    lambda: Lambda,
    intra: Quant,
    inter: Quant,
}

/// Where a P picture's macroblock lies and what it predicts from.
#[derive(Clone, Copy)]
pub(crate) struct From<'a> {
    pub(crate) window: &'a Window,
    pub(crate) x: usize,
    pub(crate) y: usize,
    /// The coded picture's width in samples.
    pub(crate) width: usize,
}

/// Luma chosen and coded: everything but chroma.
#[derive(Debug, Clone, Copy)]
struct Luma {
    mb: Mb,
    y: [[u8; 16]; 16],
    modes: [u8; 16],
    /// Its cost as the choice between kinds takes it.
    cost: u32,
}

impl Analyst {
    pub(crate) fn new(qp: u8) -> Self {
        Self {
            qp,
            lambda: Lambda::new(qp),
            intra: Quant::new(qp, true),
            inter: Quant::new(qp, false),
        }
    }

    /// Codes a macroblock, of a P picture if `from` says what it may predict from; its levels
    /// go to `out`.
    pub(crate) fn code(
        &self,
        source: &Samples,
        near: &Near,
        from: Option<&From<'_>>,
        out: &mut Vec<i16>,
    ) -> Coded {
        let start = out.len();
        let coded = match from {
            Some(from) => self.predicted(source, near, from, out),
            None => {
                let luma = self.intra_luma(&source.y, near, u32::MAX, out);
                self.with_intra_chroma(source, near, luma, out)
            }
        };
        if out.get(start..).map_or(0, most_bits) <= PCM_BITS {
            return coded;
        }
        // Raw samples, which take fewer bits and lose nothing.
        out.truncate(start);
        let [u, v] = &source.c;
        let chroma = u.iter().chain(v).flatten();
        let samples = source.y.iter().flatten().chain(chroma);
        out.extend(samples.map(|&s| i16::from(s)));
        Coded {
            mb: Mb {
                kind: Kind::IPcm,
                qp: self.qp,
                nonzero: u32::MAX,
                ..Mb::default()
            },
            samples: *source,
            right_modes: [crate::intra::DC; 4],
            lower_modes: [crate::intra::DC; 4],
        }
    }

    /// An intra macroblock whose luma is coded, with its chroma.
    fn with_intra_chroma(
        &self,
        source: &Samples,
        near: &Near,
        luma: Luma,
        out: &mut Vec<i16>,
    ) -> Coded {
        let (mode, mut c) = predict_chroma(&source.c, &near.chroma);
        let pattern = code_chroma(&source.c, &mut c, (self.qp, true), out);
        let mut mb = luma.mb;
        mb.chroma_mode = mode;
        mb.cbp |= pattern.cbp;
        mb.nonzero |= pattern.nonzero;
        let [_, _, _, r0, _, _, _, r1, _, _, _, r2, l0, l1, l2, r3] = luma.modes;
        Coded {
            mb,
            samples: Samples { y: luma.y, c },
            right_modes: [r0, r1, r2, r3],
            lower_modes: [l0, l1, l2, r3],
        }
    }
}

/// `mv` minus its prediction.
fn difference(mv: Vector, from: Vector) -> Vector {
    let ([x, y], [px, py]) = (mv, from);
    [x - px, y - py]
}
