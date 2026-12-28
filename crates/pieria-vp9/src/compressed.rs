//! The compressed header (6.3): the transform and reference modes, and the changes the frame
//! makes to its probabilities before its tiles are read.

use pieria_core::Error;
use pieria_headers::vp9::{FrameHeader, SWITCHABLE};

use crate::boolean::{Bits, What};
use crate::probs::Probs;
use crate::tables::sizes::{INV_MAP_TABLE, TX_MODE_TO_BIGGEST_TX_SIZE};
use crate::util::at;

/// `TX_MODE_SELECT`.
pub(crate) const TX_MODE_SELECT: u8 = 4;
/// `reference_mode` values.
pub(crate) const SINGLE_REFERENCE: u8 = 0;
pub(crate) const COMPOUND_REFERENCE: u8 = 1;
pub(crate) const REFERENCE_MODE_SELECT: u8 = 2;

/// What the compressed header says besides the probabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Modes {
    /// `tx_mode`.
    pub(crate) tx_mode: u8,
    /// `reference_mode`.
    pub(crate) reference_mode: u8,
    /// `CompFixedRef` and `CompVarRef` (6.3.18).
    pub(crate) comp_fixed_ref: i8,
    pub(crate) comp_var_ref: [i8; 2],
}

/// `inv_recenter_nonneg( v, m )` (6.3.6).
fn inv_recenter_nonneg(v: i32, m: i32) -> i32 {
    if v > 2 * m {
        v
    } else if v & 1 != 0 {
        m - ((v + 1) >> 1)
    } else {
        m + (v >> 1)
    }
}

/// `inv_remap_prob( deltaProb, prob )` (6.3.5).
fn inv_remap_prob(delta: u32, prob: u8) -> u8 {
    let v = i32::from(at(&INV_MAP_TABLE, delta as usize));
    let m = i32::from(prob) - 1;
    let m = if (m << 1) <= 255 {
        1 + inv_recenter_nonneg(v, m)
    } else {
        255 - inv_recenter_nonneg(v, 255 - 1 - m)
    };
    m.clamp(1, 255) as u8
}

/// `decode_term_subexp( )` (6.3.4).
fn term_subexp(d: &mut impl Bits) -> u32 {
    if d.literal(1) == 0 {
        return d.literal(4);
    }
    if d.literal(1) == 0 {
        return d.literal(4) + 16;
    }
    if d.literal(1) == 0 {
        return d.literal(5) + 32;
    }
    let v = d.literal(7);
    if v < 65 {
        return v + 64;
    }
    (v << 1) - 1 + d.literal(1)
}

/// `diff_update_prob( prob )` (6.3.3) on each of `probs`.
fn diff_update(d: &mut impl Bits, probs: &mut [u8]) {
    for prob in probs {
        if d.read(252) {
            *prob = inv_remap_prob(term_subexp(d), *prob);
        }
    }
}

/// `update_mv_prob( prob )` (6.3.17) on each of `probs`.
fn update_mv(d: &mut impl Bits, probs: &mut [u8]) {
    for prob in probs {
        if d.read(252) {
            *prob = ((d.literal(7) << 1) | 1) as u8;
        }
    }
}

/// `frame_reference_mode( )` (6.3.12) with `setup_compound_reference_mode( )` (6.3.18).
fn reference_mode(d: &mut impl Bits, h: &FrameHeader, modes: &mut Modes) {
    let bias = h.ref_frame_sign_bias;
    if bias[2] == bias[1] && bias[3] == bias[1] {
        return;
    }
    if d.literal(1) == 0 {
        return;
    }
    modes.reference_mode = if d.literal(1) == 0 {
        COMPOUND_REFERENCE
    } else {
        REFERENCE_MODE_SELECT
    };
    (modes.comp_fixed_ref, modes.comp_var_ref) = if bias[1] == bias[2] {
        (3, [1, 2])
    } else if bias[1] == bias[3] {
        (2, [1, 3])
    } else {
        (1, [2, 3])
    };
}

/// The compressed header's inter frame part (6.3.9 to 6.3.16).
fn inter_probs(d: &mut impl Bits, h: &FrameHeader, p: &mut Probs, modes: &mut Modes) {
    diff_update(d, p.inter_mode.as_flattened_mut());
    if h.interpolation_filter == SWITCHABLE {
        diff_update(d, p.interp_filter.as_flattened_mut());
    }
    diff_update(d, &mut p.is_inter);
    reference_mode(d, h, modes);
    if modes.reference_mode == REFERENCE_MODE_SELECT {
        diff_update(d, &mut p.comp_mode);
    }
    if modes.reference_mode != COMPOUND_REFERENCE {
        diff_update(d, p.single_ref.as_flattened_mut());
    }
    if modes.reference_mode != SINGLE_REFERENCE {
        diff_update(d, &mut p.comp_ref);
    }
    diff_update(d, p.y_mode.as_flattened_mut());
    diff_update(d, p.partition.as_flattened_mut());
    update_mv(d, &mut p.mv_joint);
    for c in &mut p.mv {
        update_mv(d, std::slice::from_mut(&mut c.sign));
        update_mv(d, &mut c.class);
        update_mv(d, std::slice::from_mut(&mut c.class0_bit));
        update_mv(d, &mut c.bits);
    }
    for c in &mut p.mv {
        update_mv(d, c.class0_fr.as_flattened_mut());
        update_mv(d, &mut c.fr);
    }
    if h.allow_high_precision_mv {
        for c in &mut p.mv {
            update_mv(d, std::slice::from_mut(&mut c.class0_hp));
            update_mv(d, std::slice::from_mut(&mut c.hp));
        }
    }
}

/// Reads the compressed header `data` of the frame `h` describes, changing `p` as it says.
/// Refused where it runs past its data.
pub(crate) fn read(d: &mut impl Bits, h: &FrameHeader, p: &mut Probs) -> Result<Modes, Error> {
    d.about(What::Delta);
    let mut modes = Modes::default();
    if !h.quantization.lossless() {
        modes.tx_mode = d.literal(2) as u8;
        if modes.tx_mode == 3 {
            modes.tx_mode += d.literal(1) as u8;
        }
    }
    if modes.tx_mode == TX_MODE_SELECT {
        diff_update(d, p.tx8.as_flattened_mut());
        diff_update(d, p.tx16.as_flattened_mut());
        diff_update(d, p.tx32.as_flattened_mut());
    }
    let biggest = usize::from(at(&TX_MODE_TO_BIGGEST_TX_SIZE, usize::from(modes.tx_mode)));
    for coef in p.coef.iter_mut().take(biggest + 1) {
        if d.literal(1) == 1 {
            let bands = coef.as_flattened_mut().as_flattened_mut();
            for (band, contexts) in bands.iter_mut().enumerate() {
                // The first band of each six has three contexts.
                let used = if band % 6 == 0 { 3 } else { 6 };
                for context in contexts.iter_mut().take(used) {
                    diff_update(d, context);
                }
            }
        }
    }
    diff_update(d, &mut p.skip);
    if !h.intra() {
        inter_probs(d, h, p, &mut modes);
    }
    if d.overrun() {
        return Err(Error::Invalid {
            at: 0,
            what: "a VP9 compressed header read past its end",
        });
    }
    Ok(modes)
}
