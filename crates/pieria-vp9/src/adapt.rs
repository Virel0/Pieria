//! The probability adaptation process (8.4): after a frame, each probability moves from what
//! it was before the frame towards how often its symbol was read as 0.

use crate::probs::{Counts, Probs};
use crate::trees;

/// `COUNT_SAT` and `MAX_UPDATE_FACTOR`.
const COUNT_SAT: u32 = 20;
const MAX_UPDATE_FACTOR: u32 = 128;

/// How far a count moves a probability: `countSat` and `maxUpdateFactor`.
#[derive(Debug, Clone, Copy)]
struct Rate {
    sat: u32,
    max: u32,
}

/// The rate of everything but the coefficients.
const MODES: Rate = Rate {
    sat: COUNT_SAT,
    max: MAX_UPDATE_FACTOR,
};

/// The merge prob process (8.4.1).
fn merge_prob(pre: u8, ct0: u32, ct1: u32, rate: Rate) -> u8 {
    let (ct0, ct1) = (u64::from(ct0), u64::from(ct1));
    let den = ct0 + ct1;
    let prob = (ct0 * 256 + (den >> 1))
        .checked_div(den)
        .map_or(128, |prob| prob.clamp(1, 255));
    let count = den.min(u64::from(rate.sat));
    let factor = u64::from(rate.max) * count / u64::from(rate.sat);
    let out = (u64::from(pre) * (256 - factor) + prob * factor + 128) >> 8;
    u8::try_from(out).unwrap_or(255)
}

/// The merge probs process (8.4.2) from node `i` of `tree`.
fn merge_probs(tree: &[i8], i: usize, probs: &mut [u8], counts: &[u32], rate: Rate) -> u32 {
    let side = |at: usize, probs: &mut [u8]| {
        let s = tree.get(at).copied().unwrap_or(0);
        if s <= 0 {
            counts
                .get(usize::from(s.unsigned_abs()))
                .copied()
                .unwrap_or(0)
        } else {
            merge_probs(tree, s as usize, probs, counts, rate)
        }
    };
    let left = side(i, probs);
    let right = side(i + 1, probs);
    if let Some(p) = probs.get_mut(i >> 1) {
        *p = merge_prob(*p, left, right, rate);
    }
    left.wrapping_add(right)
}

/// `adapt_probs( tree, probs, counts )`.
fn adapt_probs(tree: &[i8], probs: &mut [u8], counts: &[u32]) {
    merge_probs(tree, 0, probs, counts, MODES);
}

/// `adapt_prob( prob, counts )`.
fn adapt_prob(prob: &mut u8, counts: &[u32; 2]) {
    *prob = merge_prob(*prob, counts[0], counts[1], MODES);
}

/// The coefficient probability adaptation process (8.4.3) on `probs`, which hold what the
/// frame context held before the frame. `after_key` says the frame is an inter frame that
/// follows a key frame.
pub(crate) fn adapt_coefs(probs: &mut Probs, counts: &Counts, after_key: bool) {
    let rate = Rate {
        sat: 24,
        max: if after_key { 128 } else { 112 },
    };
    let all = probs
        .coef
        .iter_mut()
        .flatten()
        .flatten()
        .flatten()
        .flatten();
    let tokens = counts.token.iter().flatten().flatten().flatten().flatten();
    let more = counts
        .more_coefs
        .iter()
        .flatten()
        .flatten()
        .flatten()
        .flatten();
    for ((p, token), more) in all.zip(tokens).zip(more) {
        let [first, rest @ ..] = p;
        merge_probs(&trees::SMALL_TOKEN, 0, rest, token, rate);
        *first = merge_prob(*first, more[0], more[1], rate);
    }
}

/// The motion vector part of [`adapt_modes`].
fn adapt_mvs(p: &mut Probs, c: &Counts, high_precision: bool) {
    adapt_probs(&trees::MV_JOINT, &mut p.mv_joint, &c.mv_joint);
    for (p, c) in p.mv.iter_mut().zip(&c.mv) {
        adapt_prob(&mut p.sign, &c.sign);
        adapt_probs(&trees::MV_CLASS, &mut p.class, &c.class);
        adapt_prob(&mut p.class0_bit, &c.class0_bit);
        for (prob, counts) in p.bits.iter_mut().zip(&c.bits) {
            adapt_prob(prob, counts);
        }
        for (probs, counts) in p.class0_fr.iter_mut().zip(&c.class0_fr) {
            adapt_probs(&trees::MV_FR, probs, counts);
        }
        adapt_probs(&trees::MV_FR, &mut p.fr, &c.fr);
        if high_precision {
            adapt_prob(&mut p.class0_hp, &c.class0_hp);
            adapt_prob(&mut p.hp, &c.hp);
        }
    }
}

/// What of a frame's header the adaptation of [`adapt_modes`] depends on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Adapted {
    /// `interpolation_filter == SWITCHABLE`.
    pub(crate) switchable: bool,
    /// `tx_mode == TX_MODE_SELECT`.
    pub(crate) tx_select: bool,
    /// `allow_high_precision_mv`.
    pub(crate) high_precision: bool,
}

/// The non coefficient probability adaptation process (8.4.4) on `p`, which hold what the
/// frame context held before the frame.
pub(crate) fn adapt_modes(p: &mut Probs, c: &Counts, frame: Adapted) {
    fn each<const N: usize>(probs: &mut [u8; N], counts: &[[u32; 2]; N]) {
        for (prob, counts) in probs.iter_mut().zip(counts) {
            adapt_prob(prob, counts);
        }
    }
    fn trees_of<const N: usize, const P: usize, const C: usize>(
        tree: &[i8],
        probs: &mut [[u8; P]; N],
        counts: &[[u32; C]; N],
    ) {
        for (probs, counts) in probs.iter_mut().zip(counts) {
            adapt_probs(tree, probs, counts);
        }
    }
    each(&mut p.is_inter, &c.is_inter);
    each(&mut p.comp_mode, &c.comp_mode);
    each(&mut p.comp_ref, &c.comp_ref);
    for (probs, counts) in p.single_ref.iter_mut().zip(&c.single_ref) {
        each(probs, counts);
    }
    trees_of(&trees::INTER_MODE, &mut p.inter_mode, &c.inter_mode);
    trees_of(&trees::INTRA_MODE, &mut p.y_mode, &c.intra_mode);
    trees_of(&trees::INTRA_MODE, &mut p.uv_mode, &c.uv_mode);
    trees_of(&trees::PARTITION, &mut p.partition, &c.partition);
    each(&mut p.skip, &c.skip);
    if frame.switchable {
        trees_of(
            &trees::INTERP_FILTER,
            &mut p.interp_filter,
            &c.interp_filter,
        );
    }
    if frame.tx_select {
        trees_of(&trees::TX_SIZE_8, &mut p.tx8, &c.tx8);
        trees_of(&trees::TX_SIZE_16, &mut p.tx16, &c.tx16);
        trees_of(&trees::TX_SIZE_32, &mut p.tx32, &c.tx32);
    }
    adapt_mvs(p, c, frame.high_precision);
}
