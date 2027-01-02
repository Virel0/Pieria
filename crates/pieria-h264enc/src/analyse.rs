//! Choosing how each macroblock is coded, and coding it.

mod inter;
mod intra;
#[cfg(test)]
mod tests;

use crate::blocks::{code_chroma, code_inter_chroma, level_bits, most_bits, predict_chroma};
use crate::cost::{Lambda, THRIFT};
use crate::intra::Around;
use crate::mb::{Kind, Lists, Mb, Vector};
use crate::mvpred;
use crate::mvpred::Motion;
use crate::pixels::squares;
use crate::plane::{Samples, Window};
use crate::quant::Quant;
use crate::tables::MAX_QP;

/// Standing for the prediction mode of a 4x4 block that isn't there.
pub(crate) const NO_MODE: u8 = 0xFF;

/// The bits a macroblock's levels may be estimated at before it is sent as I_PCM: under the
/// 3200 it may take (A.3.2) by enough for the estimate's error and the rest of its syntax.
const PCM_BITS: usize = 2_600;

/// The bits of a macroblock's raw samples.
pub(crate) const RAW_BITS: u32 = 8 * 384;

/// What a macroblock is coded beside.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Near {
    /// Samples as they are before deblocking.
    pub(crate) luma: Around<16, 16>,
    pub(crate) above_right: [u8; 8],
    pub(crate) chroma: [Around<8, 8>; 2],
    /// By list.
    pub(crate) motion: [mvpred::Around; 2],
    /// In a B picture, which 8x8 blocks stand still in the picture after, as bits.
    pub(crate) still: u8,
    /// By list, a vector the whole macroblock may well have moved by.
    pub(crate) seen: [Vector; 2],
    /// The [`Coded::direct`] of the macroblocks left and above.
    pub(crate) direct: [Option<u32>; 2],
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
    /// In a B picture, the cost of direct prediction where a search found nothing better.
    pub(crate) direct: Option<u32>,
    /// The modes of its right 4x4 blocks and its lower ones, as [`Near`] gives them.
    pub(crate) right_modes: [u8; 4],
    pub(crate) lower_modes: [u8; 4],
}

/// The coding of a picture's macroblocks at one QP.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Analyst {
    qp: u8,
    thrift: u8,
    lambda: Lambda,
    intra: Quant,
    inter: Quant,
}

/// Where a P or B picture's macroblock lies and what it predicts from.
#[derive(Clone, Copy)]
pub(crate) struct From<'a> {
    /// By list; a P picture has no use for the second.
    pub(crate) windows: [&'a Window<'a>; 2],
    pub(crate) lists: Lists,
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
    /// Coding at the quantiser `steps`, or past the coarsest, by up to [`THRIFT`], at that one but
    /// spending fewer bits still, the more so the further.
    pub(crate) fn new(steps: u8) -> Self {
        let steps = steps.min(MAX_QP + THRIFT);
        let qp = steps.min(MAX_QP);
        Self {
            qp,
            thrift: steps - qp,
            lambda: Lambda::new(steps),
            intra: Quant::new(qp, true),
            // What small levels of inter blocks keep of a film's grain and soft texture is worth
            // their bits, but at the coarsest quantiser there are none to spare.
            inter: Quant::new(qp, qp < MAX_QP),
        }
    }

    /// The steps [`Analyst::new`] was given.
    pub(crate) fn steps(&self) -> u8 {
        self.qp + self.thrift
    }

    /// Codes a macroblock, of a P or B picture if `from` says what it may predict from; its levels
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
                let luma = self.intra_luma(&source.y, near, out);
                self.with_intra_chroma(source, near, luma, out)
            }
        };
        let levels = out.get(start..).unwrap_or_default();
        let dear = |samples: &Samples| {
            let bits = level_bits(levels, 16);
            // What takes less leaves no error that the bits of raw samples would be worth.
            if bits < RAW_BITS / 2 {
                return false;
            }
            let chroma = source.c.iter().zip(&samples.c);
            let chroma: u32 = chroma.map(|(a, b)| squares(a, b)).sum();
            let error = squares(&source.y, &samples.y) + chroma;
            error + self.lambda.of_squares(bits) > self.lambda.of_squares(RAW_BITS)
        };
        // No level takes more than one bit and four times its size.
        let sizes: u32 = levels.iter().map(|l| u32::from(l.unsigned_abs())).sum();
        let few = levels.len() + 4 * sizes as usize <= PCM_BITS;
        let light = light(levels.len(), sizes);
        if (few || most_bits(levels) <= PCM_BITS)
            && (levels.len() < 128 || self.thrift > 0 || light || !dear(&coded.samples))
        {
            return coded;
        }
        // Raw samples, which lose nothing.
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
            direct: None,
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
        let pattern = if self.thrift > 0 {
            code_inter_chroma(&source.c, &mut c, (self.qp, self.lambda), out)
        } else {
            code_chroma(&source.c, &mut c, self.qp, out)
        };
        let mut mb = luma.mb;
        mb.chroma_mode = mode;
        mb.cbp |= pattern.cbp;
        mb.nonzero |= pattern.nonzero;
        let [_, _, _, r0, _, _, _, r1, _, _, _, r2, l0, l1, l2, r3] = luma.modes;
        Coded {
            mb,
            samples: Samples { y: luma.y, c },
            direct: None,
            right_modes: [r0, r1, r2, r3],
            lower_modes: [l0, l1, l2, r3],
        }
    }
}

impl Coded {
    /// Its 8x8 blocks as vector prediction sees them, by list.
    pub(crate) fn motion(&self) -> [[Motion; 4]; 2] {
        inter::motion(&self.mb.lists, &self.mb.mv)
    }
}

/// Whether `count` levels whose sizes add up to `sizes` take under half the bits of raw samples by
/// [`level_bits`], told without counting them, which most macroblocks' do.
///
/// `level_bits` counts in halves of a bit: 8, and for each block no more than its places, 7 a
/// level and 4 for each doubling of a level's size. A level's doublings are fewer than its size,
/// so that is no more than 8, a half for each place and seven for each level's size.
fn light(count: usize, sizes: u32) -> bool {
    8 + count + 7 * (sizes as usize) < RAW_BITS as usize
}

/// `mv` minus its prediction.
fn difference(mv: Vector, from: Vector) -> Vector {
    let ([x, y], [px, py]) = (mv, from);
    [x - px, y - py]
}
