//! The parts of a crafted frame header that set its filters and its film grain (5.9.11,
//! 5.9.19, 5.9.20, 5.9.30).

use super::bits::Writer;

/// The loop filter's deltas a header sends: one for each reference frame and each kind of
/// mode, where it changes.
pub(crate) type LoopFilterDeltas = ([Option<i8>; 8], [Option<i8>; 2]);

/// What a crafted frame header says of the loop filter, CDEF, loop restoration, superres
/// and film grain. The fields keep the specification's names.
#[derive(Debug, Clone, Default)]
pub(crate) struct FilterSpec {
    pub(crate) loop_filter_level: [u8; 4],
    pub(crate) loop_filter_sharpness: u8,
    pub(crate) loop_filter_delta_enabled: bool,
    /// With `loop_filter_delta_update`, the reference and mode deltas it sends.
    pub(crate) delta_update: Option<LoopFilterDeltas>,
    pub(crate) cdef_damping_minus_3: u8,
    pub(crate) cdef_bits: u8,
    /// For each set: the luma primary strength, the luma secondary strength as coded (0 to
    /// 3), and the same for chroma.
    pub(crate) cdef_strengths: [[u8; 4]; 8],
    pub(crate) lr_type: [u8; 3],
    pub(crate) lr_unit_shift: bool,
    pub(crate) lr_unit_extra_shift: bool,
    pub(crate) lr_uv_shift: bool,
    /// `coded_denom` of a frame that uses superres.
    pub(crate) superres: Option<u8>,
    pub(crate) grain: Option<GrainSpec>,
}

impl FilterSpec {
    /// `FrameWidth` of a frame whose `UpscaledWidth` is `upscaled`.
    pub(crate) fn coded_width(&self, upscaled: usize) -> usize {
        match self.superres {
            Some(coded) => {
                let denom = usize::from(coded) + 9;
                (upscaled * 8 + denom / 2) / denom
            }
            None => upscaled,
        }
    }

    /// `loop_filter_params( )` of a frame that codes them.
    pub(super) fn loop_filter(&self, mono: bool, w: &mut Writer) {
        let level = self.loop_filter_level.map(u64::from);
        w.f(level[0], 6).f(level[1], 6);
        if !mono && (level[0] != 0 || level[1] != 0) {
            w.f(level[2], 6).f(level[3], 6);
        }
        w.f(u64::from(self.loop_filter_sharpness), 3);
        w.flag(self.loop_filter_delta_enabled);
        if !self.loop_filter_delta_enabled {
            return;
        }
        w.flag(self.delta_update.is_some());
        if let Some((refs, modes)) = &self.delta_update {
            for delta in refs.iter().chain(modes) {
                w.flag(delta.is_some());
                if let Some(delta) = delta {
                    w.su(i64::from(*delta), 7);
                }
            }
        }
    }

    /// `cdef_params( )` of a frame that codes them.
    pub(super) fn cdef(&self, mono: bool, w: &mut Writer) {
        w.f(u64::from(self.cdef_damping_minus_3), 2);
        w.f(u64::from(self.cdef_bits), 2);
        for set in self.cdef_strengths.iter().take(1 << self.cdef_bits) {
            let [y_pri, y_sec, uv_pri, uv_sec] = set.map(u64::from);
            w.f(y_pri, 4).f(y_sec, 2);
            if !mono {
                w.f(uv_pri, 4).f(uv_sec, 2);
            }
        }
    }

    /// `lr_params( )` of a frame that codes them.
    pub(super) fn restoration(&self, mono: bool, sb128: bool, w: &mut Writer) {
        let planes = if mono { 1 } else { 3 };
        for kind in self.lr_type.iter().take(planes) {
            w.f(u64::from(*kind), 2);
        }
        if self.lr_type.iter().take(planes).all(|&kind| kind == 0) {
            return;
        }
        w.flag(self.lr_unit_shift);
        if !sb128 && self.lr_unit_shift {
            w.flag(self.lr_unit_extra_shift);
        }
        if planes > 1 && (self.lr_type[1] != 0 || self.lr_type[2] != 0) {
            w.flag(self.lr_uv_shift);
        }
    }
}

/// What a crafted frame header says of its film grain, where it applies some.
#[derive(Debug, Clone, Default)]
pub(crate) struct GrainSpec {
    pub(crate) grain_seed: u16,
    /// `film_grain_params_ref_idx` of an inter frame that takes the rest from a reference
    /// frame.
    pub(crate) from_reference: Option<u8>,
    /// Each point's value and scaling, for luma and each chroma plane.
    pub(crate) y_points: Vec<(u8, u8)>,
    pub(crate) chroma_scaling_from_luma: bool,
    pub(crate) cb_points: Vec<(u8, u8)>,
    pub(crate) cr_points: Vec<(u8, u8)>,
    pub(crate) grain_scaling_minus_8: u8,
    pub(crate) ar_coeff_lag: u8,
    pub(crate) ar_coeffs_y_plus_128: [u8; 24],
    pub(crate) ar_coeffs_cb_plus_128: [u8; 25],
    pub(crate) ar_coeffs_cr_plus_128: [u8; 25],
    pub(crate) ar_coeff_shift_minus_6: u8,
    pub(crate) grain_scale_shift: u8,
    /// `cb_mult`, `cb_luma_mult` and `cb_offset`, and the same for Cr.
    pub(crate) cb: [u16; 3],
    pub(crate) cr: [u16; 3],
    pub(crate) overlap_flag: bool,
    pub(crate) clip_to_restricted_range: bool,
}

impl GrainSpec {
    /// `film_grain_params( )` after `apply_grain`, in a frame of `frame_type`.
    pub(super) fn write(&self, frame_type: u8, mono: bool, w: &mut Writer) {
        w.f(u64::from(self.grain_seed), 16);
        if frame_type == 1 {
            w.flag(self.from_reference.is_none());
            if let Some(index) = self.from_reference {
                w.f(u64::from(index), 3);
                return;
            }
        }
        let points = |w: &mut Writer, points: &[(u8, u8)]| {
            w.f(points.len() as u64, 4);
            for &(value, scaling) in points {
                w.f(u64::from(value), 8).f(u64::from(scaling), 8);
            }
        };
        points(w, &self.y_points);
        if !mono {
            w.flag(self.chroma_scaling_from_luma);
        }
        let chroma_points = !(mono || self.chroma_scaling_from_luma || self.y_points.is_empty());
        if chroma_points {
            points(w, &self.cb_points);
            points(w, &self.cr_points);
        }
        let (cb, cr) = (
            chroma_points && !self.cb_points.is_empty(),
            chroma_points && !self.cr_points.is_empty(),
        );
        w.f(u64::from(self.grain_scaling_minus_8), 2);
        w.f(u64::from(self.ar_coeff_lag), 2);
        let luma = 2 * usize::from(self.ar_coeff_lag) * (usize::from(self.ar_coeff_lag) + 1);
        let chroma = luma + usize::from(!self.y_points.is_empty());
        let coeffs = |w: &mut Writer, coeffs: &[u8], count: usize| {
            for &c in coeffs.iter().take(count) {
                w.f(u64::from(c), 8);
            }
        };
        if !self.y_points.is_empty() {
            coeffs(w, &self.ar_coeffs_y_plus_128, luma);
        }
        let from_luma = !mono && self.chroma_scaling_from_luma;
        if from_luma || cb {
            coeffs(w, &self.ar_coeffs_cb_plus_128, chroma);
        }
        if from_luma || cr {
            coeffs(w, &self.ar_coeffs_cr_plus_128, chroma);
        }
        w.f(u64::from(self.ar_coeff_shift_minus_6), 2);
        w.f(u64::from(self.grain_scale_shift), 2);
        for (used, [mult, luma_mult, offset]) in [(cb, self.cb), (cr, self.cr)] {
            if used {
                w.f(u64::from(mult), 8)
                    .f(u64::from(luma_mult), 8)
                    .f(u64::from(offset), 9);
            }
        }
        w.flag(self.overlap_flag)
            .flag(self.clip_to_restricted_range);
    }
}
