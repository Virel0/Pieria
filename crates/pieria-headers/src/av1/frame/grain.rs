//! `film_grain_params( )` (AV1 specification 5.9.30 and 6.8.20).

use pieria_bits::BitReader;
use pieria_core::Error;

use super::super::bits::{f8, f16};
use super::{Context, FrameHeader, FrameType};
use crate::invalid;

/// The film grain parameters in force for a frame, as `StdVideoAV1FilmGrain` takes them. When
/// the header loads them from a reference frame (`update_grain` 0), every field is that frame's
/// but `apply_grain`, `grain_seed`, `update_grain` and `film_grain_params_ref_idx`, which are as
/// this header sent them: loaded from a frame without grain, the points are all zero, and the
/// grain added is nothing. All zero when no grain is applied.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FilmGrain {
    /// `apply_grain`.
    pub apply_grain: bool,
    /// `grain_seed`.
    pub grain_seed: u16,
    /// `update_grain`.
    pub update_grain: bool,
    /// `film_grain_params_ref_idx`, if `update_grain` is 0.
    pub film_grain_params_ref_idx: u8,
    /// `num_y_points`, up to 14.
    pub num_y_points: u8,
    /// `point_y_value`, increasing.
    pub point_y_value: [u8; 14],
    /// `point_y_scaling`.
    pub point_y_scaling: [u8; 14],
    /// `chroma_scaling_from_luma`.
    pub chroma_scaling_from_luma: bool,
    /// `num_cb_points`, up to 10.
    pub num_cb_points: u8,
    /// `point_cb_value`, increasing.
    pub point_cb_value: [u8; 10],
    /// `point_cb_scaling`.
    pub point_cb_scaling: [u8; 10],
    /// `num_cr_points`, up to 10.
    pub num_cr_points: u8,
    /// `point_cr_value`, increasing.
    pub point_cr_value: [u8; 10],
    /// `point_cr_scaling`.
    pub point_cr_scaling: [u8; 10],
    /// `grain_scaling_minus_8`.
    pub grain_scaling_minus_8: u8,
    /// `ar_coeff_lag`.
    pub ar_coeff_lag: u8,
    /// `ar_coeffs_y_plus_128`: 2 × lag × (lag + 1) of them.
    pub ar_coeffs_y_plus_128: [u8; 24],
    /// `ar_coeffs_cb_plus_128`: one more than luma's when luma has points.
    pub ar_coeffs_cb_plus_128: [u8; 25],
    /// `ar_coeffs_cr_plus_128`.
    pub ar_coeffs_cr_plus_128: [u8; 25],
    /// `ar_coeff_shift_minus_6`.
    pub ar_coeff_shift_minus_6: u8,
    /// `grain_scale_shift`.
    pub grain_scale_shift: u8,
    /// `cb_mult`.
    pub cb_mult: u8,
    /// `cb_luma_mult`.
    pub cb_luma_mult: u8,
    /// `cb_offset`.
    pub cb_offset: u16,
    /// `cr_mult`.
    pub cr_mult: u8,
    /// `cr_luma_mult`.
    pub cr_luma_mult: u8,
    /// `cr_offset`.
    pub cr_offset: u16,
    /// `overlap_flag`.
    pub overlap_flag: bool,
    /// `clip_to_restricted_range`.
    pub clip_to_restricted_range: bool,
}

impl FilmGrain {
    /// No film grain: what `reset_grain_params( )` leaves.
    pub const NONE: FilmGrain = FilmGrain {
        apply_grain: false,
        grain_seed: 0,
        update_grain: false,
        film_grain_params_ref_idx: 0,
        num_y_points: 0,
        point_y_value: [0; 14],
        point_y_scaling: [0; 14],
        chroma_scaling_from_luma: false,
        num_cb_points: 0,
        point_cb_value: [0; 10],
        point_cb_scaling: [0; 10],
        num_cr_points: 0,
        point_cr_value: [0; 10],
        point_cr_scaling: [0; 10],
        grain_scaling_minus_8: 0,
        ar_coeff_lag: 0,
        ar_coeffs_y_plus_128: [0; 24],
        ar_coeffs_cb_plus_128: [0; 25],
        ar_coeffs_cr_plus_128: [0; 25],
        ar_coeff_shift_minus_6: 0,
        grain_scale_shift: 0,
        cb_mult: 0,
        cb_luma_mult: 0,
        cb_offset: 0,
        cr_mult: 0,
        cr_luma_mult: 0,
        cr_offset: 0,
        overlap_flag: false,
        clip_to_restricted_range: false,
    };
}

/// Reads `film_grain_params( )`.
pub(super) fn read(
    r: &mut BitReader<'_>,
    h: &mut FrameHeader,
    cx: &Context<'_>,
) -> Result<(), Error> {
    h.film_grain = FilmGrain::NONE;
    if !cx.seq.film_grain_params_present || (!h.show_frame && !h.showable_frame) {
        return Ok(());
    }
    if !r.read_bit()? {
        return Ok(());
    }
    let grain_seed = f16(r, 16)?;
    let update_grain = h.frame_type != FrameType::Inter || r.read_bit()?;
    if !update_grain {
        let idx = f8(r, 3)?;
        if !h.ref_frame_idx.contains(&idx) {
            return Err(invalid(
                "film grain loaded from a frame that isn't a reference",
            ));
        }
        h.film_grain = FilmGrain {
            apply_grain: true,
            grain_seed,
            update_grain,
            film_grain_params_ref_idx: idx,
            ..cx.refs.slot(idx).film_grain.clone()
        };
        return Ok(());
    }
    let g = &mut h.film_grain;
    (g.apply_grain, g.grain_seed, g.update_grain) = (true, grain_seed, true);
    let c = &cx.seq.color_config;
    g.num_y_points = points(r, 14, &mut g.point_y_value, &mut g.point_y_scaling)?;
    g.chroma_scaling_from_luma = !c.mono_chrome && r.read_bit()?;
    let no_chroma = c.mono_chrome
        || g.chroma_scaling_from_luma
        || (c.subsampling_x && c.subsampling_y && g.num_y_points == 0);
    if !no_chroma {
        g.num_cb_points = points(r, 10, &mut g.point_cb_value, &mut g.point_cb_scaling)?;
        g.num_cr_points = points(r, 10, &mut g.point_cr_value, &mut g.point_cr_scaling)?;
        if c.subsampling_x && c.subsampling_y && (g.num_cb_points == 0) != (g.num_cr_points == 0) {
            return Err(invalid("4:2:0 film grain on one chroma plane only"));
        }
    }
    g.grain_scaling_minus_8 = f8(r, 2)?;
    g.ar_coeff_lag = f8(r, 2)?;
    let luma = 2 * usize::from(g.ar_coeff_lag) * (usize::from(g.ar_coeff_lag) + 1);
    let chroma = luma + usize::from(g.num_y_points > 0);
    if g.num_y_points > 0 {
        bytes(r, &mut g.ar_coeffs_y_plus_128, luma)?;
    }
    if g.chroma_scaling_from_luma || g.num_cb_points > 0 {
        bytes(r, &mut g.ar_coeffs_cb_plus_128, chroma)?;
    }
    if g.chroma_scaling_from_luma || g.num_cr_points > 0 {
        bytes(r, &mut g.ar_coeffs_cr_plus_128, chroma)?;
    }
    g.ar_coeff_shift_minus_6 = f8(r, 2)?;
    g.grain_scale_shift = f8(r, 2)?;
    if g.num_cb_points > 0 {
        (g.cb_mult, g.cb_luma_mult, g.cb_offset) = (f8(r, 8)?, f8(r, 8)?, f16(r, 9)?);
    }
    if g.num_cr_points > 0 {
        (g.cr_mult, g.cr_luma_mult, g.cr_offset) = (f8(r, 8)?, f8(r, 8)?, f16(r, 9)?);
    }
    g.overlap_flag = r.read_bit()?;
    g.clip_to_restricted_range = r.read_bit()?;
    Ok(())
}

/// A count of at most `most` points, then each point's value and scaling; values must rise.
fn points(
    r: &mut BitReader<'_>,
    most: u8,
    values: &mut [u8],
    scalings: &mut [u8],
) -> Result<u8, Error> {
    let n = f8(r, 4)?;
    if n > most {
        return Err(invalid("more film grain points than AV1 allows"));
    }
    let mut last: Option<u8> = None;
    for (value, scaling) in values
        .iter_mut()
        .zip(scalings.iter_mut())
        .take(usize::from(n))
    {
        (*value, *scaling) = (f8(r, 8)?, f8(r, 8)?);
        if last.is_some_and(|l| *value <= l) {
            return Err(invalid("film grain points that don't rise"));
        }
        last = Some(*value);
    }
    Ok(n)
}

/// `n` bytes into `out`.
fn bytes(r: &mut BitReader<'_>, out: &mut [u8], n: usize) -> Result<(), Error> {
    for b in out.iter_mut().take(n) {
        *b = f8(r, 8)?;
    }
    Ok(())
}
