//! The probabilities a frame's symbols are read with ([`Probs`]): what a frame context holds
//! (7.2, `save_probs` and `load_probs`), with the default values of 10.5.

use crate::tables::coefs::DEFAULT_COEF_PROBS;
use crate::tables::probs as t;
use crate::util::pair;

/// The coefficient probabilities of one transform size: by plane type, by whether the block
/// is inter, by band, by context, three nodes each.
pub(crate) type CoefProbs = [[[[[u8; 3]; 6]; 6]; 2]; 2];

/// The probabilities of one component of a motion vector (6.3.16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MvProbs {
    pub(crate) sign: u8,
    pub(crate) class: [u8; 10],
    pub(crate) class0_bit: u8,
    pub(crate) bits: [u8; 10],
    pub(crate) class0_fr: [[u8; 3]; 2],
    pub(crate) fr: [u8; 3],
    pub(crate) class0_hp: u8,
    pub(crate) hp: u8,
}

/// How often each value of the symbols of one component of a motion vector was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MvCounts {
    pub(crate) sign: [u32; 2],
    pub(crate) class: [u32; 11],
    pub(crate) class0_bit: [u32; 2],
    pub(crate) bits: [[u32; 2]; 10],
    pub(crate) class0_fr: [[u32; 4]; 2],
    pub(crate) fr: [u32; 4],
    pub(crate) class0_hp: [u32; 2],
    pub(crate) hp: [u32; 2],
}

/// Counts of `N` values of a coefficient symbol for one transform size, laid out as
/// [`CoefProbs`].
pub(crate) type CoefCounts<const N: usize> = [[[[[u32; N]; 6]; 6]; 2]; 2];

/// Every probability table that adapts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Probs {
    /// `tx_probs_8x8`, `tx_probs_16x16` and `tx_probs_32x32`.
    pub(crate) tx8: [[u8; 1]; 2],
    pub(crate) tx16: [[u8; 2]; 2],
    pub(crate) tx32: [[u8; 3]; 2],
    /// `coef_probs`, by transform size.
    pub(crate) coef: [CoefProbs; 4],
    pub(crate) skip: [u8; 3],
    pub(crate) inter_mode: [[u8; 3]; 7],
    pub(crate) interp_filter: [[u8; 2]; 4],
    pub(crate) is_inter: [u8; 4],
    pub(crate) comp_mode: [u8; 5],
    pub(crate) single_ref: [[u8; 2]; 5],
    pub(crate) comp_ref: [u8; 5],
    pub(crate) y_mode: [[u8; 9]; 4],
    pub(crate) uv_mode: [[u8; 9]; 10],
    pub(crate) partition: [[u8; 3]; 16],
    pub(crate) mv_joint: [u8; 3],
    /// The probabilities of a motion vector's rows, then of its columns.
    pub(crate) mv: [MvProbs; 2],
}

/// The default probabilities of component `I` of a motion vector.
fn mv_probs(i: usize) -> MvProbs {
    MvProbs {
        sign: pair(&t::DEFAULT_MV_SIGN_PROB, i),
        class: pair(&t::DEFAULT_MV_CLASS_PROBS, i),
        class0_bit: pair(&t::DEFAULT_MV_CLASS0_BIT_PROB, i),
        bits: pair(&t::DEFAULT_MV_BITS_PROB, i),
        class0_fr: pair(&t::DEFAULT_MV_CLASS0_FR_PROBS, i),
        fr: pair(&t::DEFAULT_MV_FR_PROBS, i),
        class0_hp: pair(&t::DEFAULT_MV_CLASS0_HP_PROB, i),
        hp: pair(&t::DEFAULT_MV_HP_PROB, i),
    }
}

/// `default_coef_probs`, from the one row the table is kept as.
fn default_coefs() -> [CoefProbs; 4] {
    let mut coef = [CoefProbs::default(); 4];
    let cells = coef.iter_mut().flatten().flatten().flatten().flatten();
    for (cell, three) in cells.zip(DEFAULT_COEF_PROBS.as_chunks::<3>().0) {
        *cell = *three;
    }
    coef
}

impl Default for Probs {
    /// The default values (10.5).
    fn default() -> Self {
        let tx = t::DEFAULT_TX_PROBS;
        Self {
            tx8: [[tx[1][0][0]], [tx[1][1][0]]],
            tx16: [[tx[2][0][0], tx[2][0][1]], [tx[2][1][0], tx[2][1][1]]],
            tx32: tx[3],
            coef: default_coefs(),
            skip: t::DEFAULT_SKIP_PROB,
            inter_mode: t::DEFAULT_INTER_MODE_PROBS,
            interp_filter: t::DEFAULT_INTERP_FILTER_PROBS,
            is_inter: t::DEFAULT_IS_INTER_PROB,
            comp_mode: t::DEFAULT_COMP_MODE_PROB,
            single_ref: t::DEFAULT_SINGLE_REF_PROB,
            comp_ref: t::DEFAULT_COMP_REF_PROB,
            y_mode: t::DEFAULT_Y_MODE_PROBS,
            uv_mode: t::DEFAULT_UV_MODE_PROBS,
            partition: t::DEFAULT_PARTITION_PROBS,
            mv_joint: t::DEFAULT_MV_JOINT_PROBS,
            mv: [mv_probs(0), mv_probs(1)],
        }
    }
}

impl Probs {
    /// `load_probs( ctx )` (7.1.2): every table of `saved` but the transform sizes' and
    /// `skip_prob`.
    pub(crate) fn load(&mut self, saved: &Self) {
        let (tx8, tx16, tx32, skip) = (self.tx8, self.tx16, self.tx32, self.skip);
        *self = saved.clone();
        (self.tx8, self.tx16, self.tx32, self.skip) = (tx8, tx16, tx32, skip);
    }

    /// `load_probs2( ctx )` (7.1.2): the transform sizes' tables and `skip_prob` of `saved`.
    pub(crate) fn load2(&mut self, saved: &Self) {
        (self.tx8, self.tx16, self.tx32, self.skip) =
            (saved.tx8, saved.tx16, saved.tx32, saved.skip);
    }
}

/// How often each value of each symbol was read in a frame (8.3), by the context it was read
/// in: what the probabilities adapt to (8.4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) intra_mode: [[u32; 10]; 4],
    pub(crate) uv_mode: [[u32; 10]; 10],
    pub(crate) partition: [[u32; 4]; 16],
    pub(crate) interp_filter: [[u32; 3]; 4],
    pub(crate) inter_mode: [[u32; 4]; 7],
    /// `counts_tx_size`, by the largest transform size the block may have.
    pub(crate) tx8: [[u32; 2]; 2],
    pub(crate) tx16: [[u32; 3]; 2],
    pub(crate) tx32: [[u32; 4]; 2],
    pub(crate) is_inter: [[u32; 2]; 4],
    pub(crate) comp_mode: [[u32; 2]; 5],
    pub(crate) single_ref: [[[u32; 2]; 2]; 5],
    pub(crate) comp_ref: [[u32; 2]; 5],
    pub(crate) skip: [[u32; 2]; 3],
    pub(crate) mv_joint: [u32; 4],
    /// The counts of a motion vector's rows, then of its columns.
    pub(crate) mv: [MvCounts; 2],
    /// `counts_token` and `counts_more_coefs`, by transform size, plane type, whether the
    /// block is inter, band and context.
    pub(crate) token: [CoefCounts<3>; 4],
    pub(crate) more_coefs: [CoefCounts<2>; 4],
}

/// Counts that add up, entry by entry.
trait Total {
    fn add(&mut self, other: &Self);
}

impl Total for u32 {
    fn add(&mut self, other: &Self) {
        *self = self.wrapping_add(*other);
    }
}

impl<T: Total, const N: usize> Total for [T; N] {
    fn add(&mut self, other: &Self) {
        for (a, b) in self.iter_mut().zip(other) {
            a.add(b);
        }
    }
}

impl Total for MvCounts {
    fn add(&mut self, o: &Self) {
        self.sign.add(&o.sign);
        self.class.add(&o.class);
        self.class0_bit.add(&o.class0_bit);
        self.bits.add(&o.bits);
        self.class0_fr.add(&o.class0_fr);
        self.fr.add(&o.fr);
        self.class0_hp.add(&o.class0_hp);
        self.hp.add(&o.hp);
    }
}

impl Counts {
    /// Adds the counts of another tile column.
    pub(crate) fn add(&mut self, o: &Self) {
        self.intra_mode.add(&o.intra_mode);
        self.uv_mode.add(&o.uv_mode);
        self.partition.add(&o.partition);
        self.interp_filter.add(&o.interp_filter);
        self.inter_mode.add(&o.inter_mode);
        self.tx8.add(&o.tx8);
        self.tx16.add(&o.tx16);
        self.tx32.add(&o.tx32);
        self.is_inter.add(&o.is_inter);
        self.comp_mode.add(&o.comp_mode);
        self.single_ref.add(&o.single_ref);
        self.comp_ref.add(&o.comp_ref);
        self.skip.add(&o.skip);
        self.mv_joint.add(&o.mv_joint);
        self.mv.add(&o.mv);
        self.token.add(&o.token);
        self.more_coefs.add(&o.more_coefs);
    }
}
