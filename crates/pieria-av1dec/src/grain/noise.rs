//! The add noise synthesis process (7.18.3.5): the grain cut into 32 by 32 blocks at random
//! offsets, their edges blended, and the result scaled and added to the frame.

use pieria_core::{Error, Limits};
use pieria_headers::av1::FilmGrain;

use super::{CHROMA_W, Depth, Grain, LUMA_W, Random, scale};
use crate::picture::Picture;
use crate::plane::Sample;
use crate::util::{at, put, round2};

/// The rows a stripe of noise has for luma.
const STRIPE_ROWS: usize = 34;

/// `noiseImage`: for each plane, a noise value for each sample, `width` a row.
pub(super) struct NoiseImage {
    planes: [Vec<i16>; 3],
    widths: [usize; 3],
}

/// The size of plane `plane` of the frame `picture` holds.
fn plane_size<T>(picture: &Picture<T>, plane: usize) -> [usize; 2] {
    if plane == 0 {
        [picture.width, picture.height]
    } else {
        [picture.width.div_ceil(2), picture.height.div_ceil(2)]
    }
}

/// How many entries a row of a noise stripe has, for a frame `luma_w` luma samples wide: a
/// block may start in the frame's last column.
fn stripe_stride(luma_w: usize) -> usize {
    luma_w + STRIPE_ROWS + 2
}

/// One stripe of `noiseStripe` for one plane of a frame `luma_w` luma samples wide: its rows
/// one after another, each of [`stripe_stride`] entries.
fn stripe(
    p: &FilmGrain,
    grain: &Grain,
    depth: Depth,
    plane: usize,
    luma_w: usize,
    number: usize,
) -> Vec<i32> {
    let sub = usize::from(plane > 0);
    let rows = STRIPE_ROWS >> sub;
    let stride = stripe_stride(luma_w);
    let mut out = vec![0i32; rows * stride];
    let seed = u32::from(p.grain_seed)
        ^ ((((number * 37 + 178) & 255) as u32) << 8)
        ^ ((number * 173 + 105) & 255) as u32;
    let mut random = Random(seed);
    let (source, source_w) = match plane {
        0 => (&grain.luma, LUMA_W),
        1 => (&grain.cb, CHROMA_W),
        _ => (&grain.cr, CHROMA_W),
    };
    for x in (0..luma_w.div_ceil(2)).step_by(16) {
        // One random number places a block in every plane; each plane's stripe draws the
        // same ones again from the stripe's seed.
        let rand = random.next(8) as usize;
        let (offset_x, offset_y) = (rand >> 4, rand & 15);
        let (plane_x, plane_y) = if sub == 1 {
            (6 + offset_x, 6 + offset_y)
        } else {
            (9 + offset_x * 2, 9 + offset_y * 2)
        };
        for i in 0..rows {
            for j in 0..STRIPE_ROWS >> sub {
                let mut g = at(source, (plane_y + i) * source_w + plane_x + j);
                let to = i * stride + if sub == 1 { x + j } else { x * 2 + j };
                if p.overlap_flag && x > 0 {
                    let old = at(&out, to);
                    let blended = match (sub, j) {
                        (0, 0) => Some(old * 27 + g * 17),
                        (0, 1) => Some(old * 17 + g * 27),
                        (1, 0) => Some(old * 23 + g * 22),
                        _ => None,
                    };
                    if let Some(sum) = blended {
                        g = round2(sum, 5).clamp(depth.min, depth.max);
                    }
                }
                put(&mut out, to, g);
            }
        }
    }
    out
}

/// `noiseImage` for the frame `picture` holds.
pub(super) fn noise_image<T: Sample>(
    p: &FilmGrain,
    grain: &Grain,
    depth: Depth,
    picture: &Picture<T>,
    limits: &Limits,
) -> Result<NoiseImage, Error> {
    let mut image = NoiseImage {
        planes: Default::default(),
        widths: [0; 3],
    };
    let planes = if picture.monochrome { 1 } else { 3 };
    for plane in 0..planes {
        let sub = usize::from(plane > 0);
        let [w, h] = plane_size(picture, plane);
        // Grain stays within the sample range about zero, so 16 bits hold it.
        limits.allocation((w * h * 2) as u64, 0)?;
        let mut out = vec![0i16; w * h];
        let stride = stripe_stride(picture.width);
        let rows_per_stripe = 32 >> sub;
        let mut previous: Vec<i32> = Vec::new();
        for (number, rows) in out.chunks_mut(w * rows_per_stripe).enumerate() {
            let current = stripe(p, grain, depth, plane, picture.width, number);
            for (i, row) in rows.chunks_mut(w).enumerate() {
                for (x, slot) in row.iter_mut().enumerate() {
                    let mut g = at(&current, i * stride + x);
                    if p.overlap_flag && number > 0 {
                        let old = at(&previous, (i + rows_per_stripe) * stride + x);
                        let blended = match (sub, i) {
                            (0, 0) => Some(old * 27 + g * 17),
                            (0, 1) => Some(old * 17 + g * 27),
                            (1, 0) => Some(old * 23 + g * 22),
                            _ => None,
                        };
                        if let Some(sum) = blended {
                            g = round2(sum, 5).clamp(depth.min, depth.max);
                        }
                    }
                    *slot = g as i16;
                }
            }
            previous = current;
        }
        if let Some(slot) = image.planes.get_mut(plane) {
            *slot = out;
        }
        put(&mut image.widths, plane, w);
    }
    Ok(image)
}

/// Blends `image` into `picture`.
pub(super) fn add<T: Sample>(
    p: &FilmGrain,
    image: &NoiseImage,
    luts: &[[u8; 256]; 3],
    depth: Depth,
    picture: &mut Picture<T>,
    identity: bool,
) {
    let bits = depth.bits;
    let up = bits - 8;
    let (min, max_luma, max_chroma) = if p.clip_to_restricted_range {
        (
            16 << up,
            235 << up,
            if identity { 235 << up } else { 240 << up },
        )
    } else {
        (0, (256 << up) - 1, (256 << up) - 1)
    };
    let shift = u32::from(p.grain_scaling_minus_8) + 8;
    let (w, h) = (picture.width, picture.height);
    let [luma, cb, cr] = &mut picture.planes;
    if !picture.monochrome {
        let chroma = [
            (
                cb,
                1,
                p.num_cb_points,
                p.cb_luma_mult,
                p.cb_mult,
                p.cb_offset,
            ),
            (
                cr,
                2,
                p.num_cr_points,
                p.cr_luma_mult,
                p.cr_mult,
                p.cr_offset,
            ),
        ];
        for (plane_data, plane, points, luma_mult, mult, offset) in chroma {
            if points == 0 && !p.chroma_scaling_from_luma {
                continue;
            }
            let (Some(noise), Some(lut)) = (image.planes.get(plane), luts.get(plane)) else {
                continue;
            };
            let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
            for y in 0..ch {
                for x in 0..cw {
                    let (luma_x, luma_y) = (x << 1, y << 1);
                    let next = (luma_x + 1).min(w - 1);
                    let [here, next]: [i32; 2] = [luma_x, next].map(|x| luma.get(x, luma_y).into());
                    let average = round2(here + next, 1);
                    let orig: i32 = plane_data.get(x, y).into();
                    let merged = if p.chroma_scaling_from_luma {
                        average
                    } else {
                        let combined =
                            average * (i32::from(luma_mult) - 128) + orig * (i32::from(mult) - 128);
                        ((combined >> 6) + ((i32::from(offset) - 256) << up))
                            .clamp(0, (1 << bits) - 1)
                    };
                    let grain = i32::from(at(noise, y * cw + x));
                    let scaled = round2(scale(lut, merged, bits) * grain, shift);
                    plane_data.set(x, y, T::new((orig + scaled).clamp(min, max_chroma)));
                }
            }
        }
    }
    if p.num_y_points == 0 {
        return;
    }
    let noise = image.planes[0].as_slice();
    for y in 0..h {
        for x in 0..w {
            let orig: i32 = luma.get(x, y).into();
            let scaled = round2(
                scale(&luts[0], orig, bits) * i32::from(at(noise, y * w + x)),
                shift,
            );
            luma.set(x, y, T::new((orig + scaled).clamp(min, max_luma)));
        }
    }
}
