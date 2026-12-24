//! What a crafted frame's filters, superres and film grain are, chosen at random within
//! what a conformant stream may hold.

use super::{Config, FilterSpec, GrainSpec, Rng};

/// What the choice depends on besides the stream's settings.
#[derive(Debug, Clone, Copy)]
pub(super) struct About<'a> {
    /// The frame's type, as its header codes it, and whether it is an inter frame.
    pub(super) frame_type: u8,
    pub(super) inter: bool,
    /// `UpscaledWidth`.
    pub(super) width: usize,
    /// Whether the frame is shown or may be.
    pub(super) seen: bool,
    pub(super) ref_frame_idx: &'a [u8; 7],
    /// Which reference slots hold a frame with film grain.
    pub(super) grain_slots: &'a [bool; 8],
}

/// `coded_denom` for a frame that uses superres, if it may: both its luma and its chroma
/// must come out narrower (7.16), and an inter frame no narrower than half its widest
/// reference frame (7.11.3.3). It is also kept to coded widths of 16 samples and more:
/// below that the decoder the crafted streams are compared with departs from the
/// specification (`docs/observations/av1-cpu-decoder.md`), so the upscaling of narrower
/// frames has a unit test in its place.
fn superres(config: &Config, rng: &mut Rng, about: &About<'_>) -> Option<u8> {
    if !config.seq.superres || rng.one_in(2) {
        return None;
    }
    let coded = rng.below(8) as u8;
    let denom = usize::from(coded) + 9;
    let (up, down) = (about.width, (about.width * 8 + denom / 2) / denom);
    let narrower = down < up && down.div_ceil(2) < up.div_ceil(2);
    let references_fit = !about.inter || 2 * down >= config.seq.size[0];
    (narrower && references_fit && down >= 16).then_some(coded)
}

/// Up to `most` points of a scaling function, their values rising.
fn points(rng: &mut Rng, most: u64) -> Vec<(u8, u8)> {
    let count = rng.below(most + 1) as usize;
    let mut out = Vec::new();
    let mut value = rng.below(60);
    while out.len() < count && value < 256 {
        out.push((value as u8, rng.below(256) as u8));
        value += 1 + rng.below(60);
    }
    out
}

/// A frame's film grain.
fn grain(rng: &mut Rng, about: &About<'_>) -> GrainSpec {
    let from_reference = (about.frame_type == 1 && rng.one_in(2))
        .then(|| {
            let holds = |slot: &&u8| about.grain_slots[usize::from(**slot)];
            about.ref_frame_idx.iter().find(holds).copied()
        })
        .flatten();
    let y_points = if rng.one_in(6) {
        Vec::new()
    } else {
        points(rng, 14)
    };
    // At 4:2:0 either both chroma planes have points or neither has.
    let (mut cb_points, mut cr_points) = (points(rng, 10), points(rng, 10));
    if cb_points.is_empty() != cr_points.is_empty() {
        (cb_points, cr_points) = (Vec::new(), Vec::new());
    }
    GrainSpec {
        grain_seed: rng.next() as u16,
        from_reference,
        y_points,
        chroma_scaling_from_luma: rng.one_in(3),
        cb_points,
        cr_points,
        grain_scaling_minus_8: rng.below(4) as u8,
        ar_coeff_lag: rng.below(4) as u8,
        // Coefficients near none, as an encoder fits them: far ones only saturate the grain.
        ar_coeffs_y_plus_128: [(); 24].map(|()| 108 + rng.below(41) as u8),
        ar_coeffs_cb_plus_128: [(); 25].map(|()| 108 + rng.below(41) as u8),
        ar_coeffs_cr_plus_128: [(); 25].map(|()| 108 + rng.below(41) as u8),
        ar_coeff_shift_minus_6: rng.below(4) as u8,
        grain_scale_shift: rng.below(4) as u8,
        cb: [
            rng.below(256) as u16,
            rng.below(256) as u16,
            rng.below(512) as u16,
        ],
        cr: [
            rng.below(256) as u16,
            rng.below(256) as u16,
            rng.below(512) as u16,
        ],
        overlap_flag: rng.one_in(2),
        clip_to_restricted_range: rng.one_in(2),
    }
}

/// The filters of a crafted frame.
pub(super) fn filters(config: &Config, rng: &mut Rng, about: &About<'_>) -> FilterSpec {
    let seq = &config.seq;
    let level = |rng: &mut Rng| {
        if rng.one_in(4) {
            0
        } else {
            rng.below(64) as u8
        }
    };
    let delta = |rng: &mut Rng| rng.one_in(2).then(|| rng.below(127) as i8 - 63);
    let lr_type = |rng: &mut Rng| if rng.one_in(3) { 0 } else { rng.below(4) as u8 };
    FilterSpec {
        loop_filter_level: [(); 4].map(|()| level(rng)),
        loop_filter_sharpness: rng.below(8) as u8,
        loop_filter_delta_enabled: rng.one_in(2),
        delta_update: rng
            .one_in(2)
            .then(|| ([(); 8].map(|()| delta(rng)), [(); 2].map(|()| delta(rng)))),
        cdef_damping_minus_3: rng.below(4) as u8,
        cdef_bits: rng.below(4) as u8,
        cdef_strengths: [(); 8].map(|()| {
            let zero = rng.one_in(4);
            [16, 4, 16, 4].map(|n| if zero { 0 } else { rng.below(n) as u8 })
        }),
        lr_type: if seq.restoration {
            [(); 3].map(|()| lr_type(rng))
        } else {
            [0; 3]
        },
        lr_unit_shift: rng.one_in(2),
        lr_unit_extra_shift: rng.one_in(2),
        lr_uv_shift: rng.one_in(2),
        superres: superres(config, rng, about),
        grain: (seq.film_grain && about.seen && !rng.one_in(3)).then(|| grain(rng, about)),
    }
}
