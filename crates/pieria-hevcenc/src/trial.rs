//! A way to code a coding unit, tried: its reconstruction, its levels and what it costs.

use crate::cabac::Contexts;
use crate::choose::Weigh;
use crate::cu::Cu;
use crate::pixels::{add, residual};
use crate::sample::Sample;
use crate::tables::chroma_qp;
use crate::tables::contexts::CONTEXTS;
use crate::tone::Weight;
use crate::transform::{Quantiser, inverse};

/// The samples of the largest coding unit.
const MOST: usize = 64 * 64;

/// Those with a sample more on every side.
const AROUND: usize = 66 * 66;

/// What bits are worth in squared error: a cost is the squared error times 256, plus the
/// bits' price.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lambda {
    /// The price of a bit in 256ths of a squared sample difference, for choosing modes.
    pub(crate) mode: u64,
    /// The price of a bit in 256ths of an absolute difference, for choosing vectors.
    pub(crate) motion: u64,
}

impl Lambda {
    /// The prices at quantiser `qp`: `0.85 * 2^((qp - 12) / 3)` for modes (Sullivan and Wiegand
    /// 1998; Wiegand et al. 2003) and its square root for vectors. As `qp` has the offset of the
    /// samples' bits, a sample of more than 8 counts as its step does.
    pub(crate) fn new(qp: u8) -> Self {
        // 0.85 * 256 * 2^(k / 3) and its root's 256-fold, 2^(k / 6) apart.
        const MODE: [u64; 3] = [218, 274, 345];
        const MOTION: [u64; 6] = [236, 265, 297, 334, 375, 420];
        let steps = i32::from(qp) - 12;
        let scaled = |table: &[u64], by: i32| {
            let base = table
                .get(steps.rem_euclid(by) as usize)
                .copied()
                .unwrap_or(0);
            let power = steps.div_euclid(by);
            if power < 0 {
                (base >> power.unsigned_abs().min(63)).max(1)
            } else {
                base << power
            }
        };
        Self {
            mode: scaled(&MODE, 3),
            motion: scaled(&MOTION, 6),
        }
    }

    /// The same for a search without the fade of `weights`, in which differences are smaller.
    pub(crate) fn faded(self, weights: Option<[Weight; 3]>) -> Self {
        let Some([luma, ..]) = weights else {
            return self;
        };
        let by = u64::from(luma.by.max(1).unsigned_abs());
        Self {
            motion: ((self.motion << luma.down) / by).max(1),
            ..self
        }
    }

    /// What `squares` of error and `bits` (in [`crate::cabac::BIT`]s) cost together.
    #[inline(always)]
    pub(crate) fn cost(&self, squares: u64, bits: u64) -> u64 {
        (squares << 8) + ((self.mode * bits) >> 15)
    }

    /// What an absolute difference of `sum` and whole `bits` cost together.
    #[inline(always)]
    pub(crate) fn search(&self, sum: u32, bits: u32) -> u64 {
        (u64::from(sum) << 8) + self.motion * u64::from(bits)
    }
}

/// A coding unit tried.
#[derive(Debug, Clone)]
pub(crate) struct Trial {
    /// The unit.
    pub(crate) cu: Cu,
    /// Each plane as reconstructed, the unit's size a line.
    pub(crate) recon: [Vec<u16>; 3],
    /// Each plane's levels, as [`crate::syntax::Levels`] has them.
    pub(crate) levels: [Vec<i16>; 3],
    /// What it costs.
    pub(crate) cost: u64,
    /// What its luma prediction leaves of the 8x8 samples it predicts worst, after a Hadamard
    /// transform, if it is predicted from another picture; the most there is if not.
    pub(crate) worst: u32,
    /// The same of all of it.
    pub(crate) left: u32,
    /// The context variables after it.
    pub(crate) contexts: Contexts,
    /// The bits of its syntax, in [`crate::cabac::BIT`]s.
    pub(crate) bits: u64,
}

impl Trial {
    fn new() -> Self {
        Self {
            cu: Cu::NONE,
            recon: [vec![0; MOST], vec![0; MOST / 4], vec![0; MOST / 4]],
            levels: [vec![0; MOST], vec![0; MOST / 4], vec![0; MOST / 4]],
            cost: u64::MAX,
            worst: u32::MAX,
            left: u32::MAX,
            contexts: [0; CONTEXTS],
            bits: 0,
        }
    }
}

/// Buffers a transform block is worked out in.
#[derive(Debug, Clone)]
pub(crate) struct Work {
    /// A residual.
    pub(crate) residual: Vec<i16>,
    /// What the transforms need between their passes.
    pub(crate) between: Vec<i16>,
}

/// Buffers for trying ways to code a unit.
#[derive(Debug, Clone)]
pub(crate) struct Scratch {
    /// For each depth of the coding tree, the best way found and the one being tried.
    pub(crate) trials: Vec<[Trial; 2]>,
    /// For transform blocks.
    pub(crate) work: Work,
    /// Predictions at 14 bits from each list, luma's.
    pub(crate) fine: [Vec<i16>; 2],
    /// Another prediction as `fine` has them.
    pub(crate) spare: Vec<i16>,
    /// What interpolation needs between its passes.
    pub(crate) lines: Vec<i16>,
    /// A prediction.
    pub(crate) block: Vec<u16>,
    /// The samples around a block's place in a reference picture, from one sample before it
    /// to one after: those at whole samples, then those half a sample to the right, half a
    /// sample down, and both.
    pub(crate) around: [Vec<u16>; 4],
    /// The vectors searched for the coding tree block's blocks of 16, line by line, into each
    /// list: none where no unit asked yet.
    pub(crate) field: [[Option<[i16; 2]>; 16]; 2],
}

impl Scratch {
    /// The buffers.
    pub(crate) fn new() -> Self {
        Self {
            trials: (0..4).map(|_| [Trial::new(), Trial::new()]).collect(),
            work: Work {
                residual: vec![0; MOST],
                between: vec![0; MOST],
            },
            fine: [vec![0; AROUND], vec![0; AROUND]],
            spare: vec![0; AROUND],
            lines: Vec::with_capacity(66 * 73),
            block: vec![0; MOST],
            around: std::array::from_fn(|_| vec![0; AROUND]),
            field: [[None; 16]; 2],
        }
    }
}

/// The quantisers of a picture's planes at luma quantiser `qp`, with the offset of samples of
/// `depth` bits;
/// `intra` blocks round a third of a step up and others a sixth, as dead-zone quantisers do
/// (Sullivan and Sun 2005).
pub(crate) fn quantisers(qp: u8, depth: u32, intra: bool) -> [Quantiser; 2] {
    let offset = 6 * (depth as i32 - 8);
    let qp = i32::from(qp);
    let round = if intra { 341 } else { 171 };
    [qp, chroma_qp(qp - offset) + offset].map(|qp| Quantiser {
        qp: qp.max(0) as u32,
        depth,
        round,
        bare: false,
    })
}

/// Codes the transform block `n` across that `source`'s lines start with, predicted by
/// `pred`: leaves its levels in `levels` and its reconstruction in `pred`, and says whether it
/// has levels.
pub(crate) fn transform_block<'a, T: Sample>(
    source: impl Iterator<Item = &'a [T]>,
    n: usize,
    quantiser: &Quantiser,
    pred: &mut [u16],
    levels: &mut [i16],
    work: &mut Work,
    weigh: Option<Weigh<'_>>,
) -> bool {
    let (Some(levels), Some(pred)) = (levels.get_mut(..n * n), pred.get_mut(..n * n)) else {
        return false;
    };
    residual(source, pred, n, levels);
    let any = match weigh {
        Some(weigh) => quantiser.chosen(n, levels, &mut work.between, weigh),
        None => quantiser.levels(n, levels, &mut work.between),
    };
    if !any {
        return false;
    }
    let Some(back) = work.residual.get_mut(..n * n) else {
        return false;
    };
    back.copy_from_slice(levels);
    quantiser.scale(n, back);
    inverse(n, quantiser.depth, back, &mut work.between);
    add(pred, back, quantiser.depth);
    true
}
