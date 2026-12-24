//! The add noise synthesis process as the specification lists it, a sample at a time over
//! noise for the whole frame, beside the one that works on rows: both must give the same
//! samples.

use pieria_core::{Error, Limits};
use pieria_headers::av1::FilmGrain;

use super::{CHROMA_W, Depth, Grain, LUMA_W, Random, apply, generate, luts, scale, write_grained};
use crate::output::write;
use crate::picture::Picture;
use crate::util::{at, put, round2};

/// The rows a stripe of noise has for luma.
const STRIPE_ROWS: usize = 34;

/// `noiseImage`: for each plane, a noise value for each sample, `width` a row.
struct NoiseImage {
    planes: [Vec<i16>; 3],
    widths: [usize; 3],
}

/// The size of plane `plane` of the frame `picture` holds.
fn plane_size(picture: &Picture, plane: usize) -> [usize; 2] {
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
fn noise_image(
    p: &FilmGrain,
    grain: &Grain,
    depth: Depth,
    picture: &Picture,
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
fn add(
    p: &FilmGrain,
    image: &NoiseImage,
    luts: &[[u8; 256]; 3],
    depth: Depth,
    picture: &mut Picture,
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
                    plane_data.set(x, y, (orig + scaled).clamp(min, max_chroma) as u16);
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
            luma.set(x, y, (orig + scaled).clamp(min, max_luma) as u16);
        }
    }
}

/// Pseudorandom numbers, the same on every run.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    /// Up to `most` points of a scaling function, their values rising.
    fn points(&mut self, most: u64, values: &mut [u8], scaling: &mut [u8]) -> u8 {
        let points = self.below(most + 1);
        let mut value = self.below(20);
        for (v, s) in values.iter_mut().zip(scaling).take(points as usize) {
            (*v, *s) = (value.min(255) as u8, self.below(256) as u8);
            value += 1 + self.below(30);
        }
        points as u8
    }

    fn grain(&mut self) -> FilmGrain {
        let mut p = FilmGrain::NONE;
        p.apply_grain = true;
        p.grain_seed = self.below(1 << 16) as u16;
        p.num_y_points = self.points(14, &mut p.point_y_value, &mut p.point_y_scaling);
        p.chroma_scaling_from_luma = self.below(3) == 0;
        if !p.chroma_scaling_from_luma {
            p.num_cb_points = self.points(10, &mut p.point_cb_value, &mut p.point_cb_scaling);
            p.num_cr_points = self.points(10, &mut p.point_cr_value, &mut p.point_cr_scaling);
        }
        p.grain_scaling_minus_8 = self.below(4) as u8;
        p.ar_coeff_lag = self.below(4) as u8;
        for coeffs in [
            &mut p.ar_coeffs_y_plus_128[..],
            &mut p.ar_coeffs_cb_plus_128,
            &mut p.ar_coeffs_cr_plus_128,
        ] {
            coeffs.fill_with(|| 112 + self.below(32) as u8);
        }
        p.ar_coeff_shift_minus_6 = self.below(4) as u8;
        p.grain_scale_shift = self.below(4) as u8;
        (p.cb_mult, p.cr_mult) = (self.below(256) as u8, self.below(256) as u8);
        (p.cb_luma_mult, p.cr_luma_mult) = (self.below(256) as u8, self.below(256) as u8);
        (p.cb_offset, p.cr_offset) = (self.below(512) as u16, self.below(512) as u16);
        p.overlap_flag = self.below(2) == 0;
        p.clip_to_restricted_range = self.below(2) == 0;
        p
    }
}

#[test]
fn a_frame_takes_the_grain_the_specification_lists() {
    let mut numbers = Numbers(0x1f83_d9ab_fb41_bd6b);
    let limits = Limits::default();
    for case in 0..160 {
        let (w, h) = (
            1 + numbers.below(150) as usize,
            1 + numbers.below(100) as usize,
        );
        let bits = if case & 1 == 0 { 8 } else { 10 };
        let mono = numbers.below(6) == 0;
        let mut picture = Picture::new(w, h, bits, mono, &limits).unwrap();
        for plane in &mut picture.planes {
            for s in &mut plane.data {
                *s = match numbers.below(6) {
                    0 => 0,
                    1 => (1 << bits) - 1,
                    _ => numbers.below(1 << bits) as u16,
                };
            }
        }
        let (p, identity) = (numbers.grain(), numbers.below(4) == 0);
        let depth = Depth::new(bits);
        let grain = generate(&p, depth, mono);
        let mut want = picture.clone();
        let image = noise_image(&p, &grain, depth, &want, &limits).unwrap();
        add(&p, &image, &luts(&p), depth, &mut want, identity);
        apply(&p, &mut picture, identity, &limits).unwrap();
        assert!(picture == want, "case {case}, {w} x {h}: {p:?}");
    }
}

#[test]
fn a_picture_written_with_grain_is_the_one_grained_and_then_written() {
    let mut numbers = Numbers(0x510e_527f_ade6_82d1);
    let limits = Limits::default();
    let (mut got, mut want) = (Vec::new(), Vec::new());
    for case in 0..120 {
        let bits = if case & 1 == 0 { 8 } else { 10 };
        let mono = numbers.below(6) == 0;
        // Heights that end with a stripe, just before and after one, and in between.
        let h = match numbers.below(3) {
            0 => 32 * (1 + numbers.below(3)),
            1 => 32 * (1 + numbers.below(3)) + 1,
            _ => 1 + numbers.below(100),
        };
        let size = [1 + numbers.below(150) as usize, h as usize];
        let mut picture = Picture::new(size[0], size[1], bits, mono, &limits).unwrap();
        for plane in &mut picture.planes {
            plane.data.fill_with(|| numbers.below(1 << bits) as u16);
        }
        let (p, identity) = (numbers.grain(), numbers.below(4) == 0);
        write_grained(&p, &picture.view(), identity, &limits, &mut got).unwrap();
        apply(&p, &mut picture, identity, &limits).unwrap();
        write(&picture.view(), &mut want);
        assert!(got == want, "case {case}, {size:?}: {p:?}");
    }
}
