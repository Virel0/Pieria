//! Film grain synthesis (7.18.3): noise shaped by an auto-regressive filter, cut into
//! blocks at random offsets, scaled by how bright the picture is and added to the frame a
//! decoder puts out. The frames kept for prediction stay without it.

use pieria_av1_tables::GAUSSIAN_SEQUENCE;
use pieria_core::{Error, Limits};
use pieria_headers::av1::FilmGrain;

use crate::output::Writer;
use crate::picture::{Picture, View};
use crate::plane::Sample;
use crate::util::{at, put, round2};

mod noise;

/// The luma grain's size, and the chroma grain's for 4:2:0.
const LUMA_W: usize = 82;
const LUMA_H: usize = 73;
const CHROMA_W: usize = 44;
const CHROMA_H: usize = 38;

/// `RandomRegister`, with the random number process (7.18.3.2).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Random(pub(crate) u32);

impl Random {
    /// `get_random_number( bits )`.
    pub(crate) fn next(&mut self, bits: u32) -> u32 {
        let r = self.0;
        let bit = (r ^ (r >> 1) ^ (r >> 3) ^ (r >> 12)) & 1;
        self.0 = (r >> 1) | (bit << 15);
        (self.0 >> (16 - bits)) & ((1 << bits) - 1)
    }
}

/// `LumaGrain`, `CbGrain` and `CrGrain`, each a row after another.
#[derive(Debug, Clone)]
pub(crate) struct Grain {
    pub(crate) luma: Vec<i32>,
    pub(crate) cb: Vec<i32>,
    pub(crate) cr: Vec<i32>,
}

/// What the synthesis works with besides the parameters.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Depth {
    pub(crate) bits: u32,
    /// `GrainMin` and `GrainMax`.
    pub(crate) min: i32,
    pub(crate) max: i32,
}

impl Depth {
    pub(crate) fn new(bits: u32) -> Self {
        let center = 128 << (bits - 8);
        Self {
            bits,
            min: -center,
            max: (256 << (bits - 8)) - 1 - center,
        }
    }
}

/// White noise for a grain array of `len` entries, or zeros if the plane takes none.
fn white(random: &mut Random, len: usize, shift: u32, used: bool) -> Vec<i32> {
    (0..len)
        .map(|_| {
            if used {
                round2(
                    i32::from(at(&GAUSSIAN_SEQUENCE, random.next(11) as usize)),
                    shift,
                )
            } else {
                0
            }
        })
        .collect()
}

/// The generate grain process (7.18.3.3).
pub(crate) fn generate(p: &FilmGrain, depth: Depth, monochrome: bool) -> Grain {
    let shift = 12 - depth.bits + u32::from(p.grain_scale_shift);
    let lag = i32::from(p.ar_coeff_lag);
    let ar_shift = u32::from(p.ar_coeff_shift_minus_6) + 6;
    let mut random = Random(u32::from(p.grain_seed));
    let mut luma = white(&mut random, LUMA_W * LUMA_H, shift, p.num_y_points > 0);
    // The places the filter reads: every one in the rows above within the lag, and those
    // before the sample in its own row.
    let taps: Vec<(i32, i32)> = (-lag..=0)
        .flat_map(|row| (-lag..=lag).map(move |col| (row, col)))
        .take_while(|&place| place != (0, 0))
        .collect();
    for y in 3..LUMA_H {
        for x in 3..LUMA_W - 3 {
            let mut s = 0;
            for (pos, &(row, col)) in taps.iter().enumerate() {
                let c = i32::from(at(&p.ar_coeffs_y_plus_128, pos)) - 128;
                let from = (y as i32 + row) as usize * LUMA_W + (x as i32 + col) as usize;
                s += at(&luma, from) * c;
            }
            let at_xy = y * LUMA_W + x;
            let value = (at(&luma, at_xy) + round2(s, ar_shift)).clamp(depth.min, depth.max);
            put(&mut luma, at_xy, value);
        }
    }
    if monochrome {
        return Grain {
            luma,
            cb: Vec::new(),
            cr: Vec::new(),
        };
    }
    let from_luma = p.chroma_scaling_from_luma;
    let mut random = Random(u32::from(p.grain_seed) ^ 0xb524);
    let mut cb = white(
        &mut random,
        CHROMA_W * CHROMA_H,
        shift,
        p.num_cb_points > 0 || from_luma,
    );
    let mut random = Random(u32::from(p.grain_seed) ^ 0x49d8);
    let mut cr = white(
        &mut random,
        CHROMA_W * CHROMA_H,
        shift,
        p.num_cr_points > 0 || from_luma,
    );
    for y in 3..CHROMA_H {
        for x in 3..CHROMA_W - 3 {
            let (mut s0, mut s1) = (0, 0);
            for (pos, &(row, col)) in taps.iter().enumerate() {
                let from = (y as i32 + row) as usize * CHROMA_W + (x as i32 + col) as usize;
                s0 += at(&cb, from) * (i32::from(at(&p.ar_coeffs_cb_plus_128, pos)) - 128);
                s1 += at(&cr, from) * (i32::from(at(&p.ar_coeffs_cr_plus_128, pos)) - 128);
            }
            if p.num_y_points > 0 {
                // The last coefficient weighs the luma grain under the chroma sample.
                let (luma_x, luma_y) = (((x - 3) << 1) + 3, ((y - 3) << 1) + 3);
                let sum: i32 = [(0, 0), (0, 1), (1, 0), (1, 1)]
                    .iter()
                    .map(|&(i, j)| at(&luma, (luma_y + i) * LUMA_W + luma_x + j))
                    .sum();
                let average = round2(sum, 2);
                s0 += average * (i32::from(at(&p.ar_coeffs_cb_plus_128, taps.len())) - 128);
                s1 += average * (i32::from(at(&p.ar_coeffs_cr_plus_128, taps.len())) - 128);
            }
            let at_xy = y * CHROMA_W + x;
            let value = (at(&cb, at_xy) + round2(s0, ar_shift)).clamp(depth.min, depth.max);
            put(&mut cb, at_xy, value);
            let value = (at(&cr, at_xy) + round2(s1, ar_shift)).clamp(depth.min, depth.max);
            put(&mut cr, at_xy, value);
        }
    }
    Grain { luma, cb, cr }
}

/// The scaling lookup initialization process (7.18.3.4) for one plane's points.
pub(crate) fn scaling_lut(values: &[u8], scaling: &[u8], points: usize) -> [u8; 256] {
    let mut lut = [0u8; 256];
    let points = points.min(values.len()).min(scaling.len());
    if points == 0 {
        return lut;
    }
    let x_of = |i: usize| usize::from(at(values, i));
    let y_of = |i: usize| i32::from(at(scaling, i));
    lut.iter_mut()
        .take(x_of(0))
        .for_each(|v| *v = y_of(0) as u8);
    for i in 0..points - 1 {
        let delta_y = y_of(i + 1) - y_of(i);
        let delta_x = x_of(i + 1).saturating_sub(x_of(i)) as i32;
        if delta_x == 0 {
            continue;
        }
        let delta = delta_y * ((65536 + (delta_x >> 1)) / delta_x);
        for x in 0..delta_x {
            let v = y_of(i) + ((x * delta + 32768) >> 16);
            put(&mut lut, x_of(i) + x as usize, v as u8);
        }
    }
    lut.iter_mut()
        .skip(x_of(points - 1))
        .for_each(|v| *v = y_of(points - 1) as u8);
    lut
}

/// `scale_lut( plane, index )`.
pub(crate) fn scale(lut: &[u8; 256], index: i32, bits: u32) -> i32 {
    let shift = bits - 8;
    let x = (index >> shift).clamp(0, 255) as usize;
    let rem = index - ((x as i32) << shift);
    let start = i32::from(at(lut, x));
    if bits == 8 || x == 255 {
        return start;
    }
    let end = i32::from(at(lut, x + 1));
    start + round2((end - start) * rem, shift)
}

/// The film grain synthesis process: adds the grain `p` describes to `picture`.
/// `identity` is whether the stream's `matrix_coefficients` is `MC_IDENTITY`.
#[cfg(test)]
pub(crate) fn apply<T: Sample>(
    p: &FilmGrain,
    picture: &mut Picture<T>,
    identity: bool,
    limits: &Limits,
) -> Result<(), Error> {
    let shape = (picture.width, picture.bit_depth, picture.monochrome);
    let mut adder = adder(p, shape, identity, limits)?;
    for (number, top) in (0..picture.height).step_by(noise::ROWS).enumerate() {
        let height = (picture.height - top).min(noise::ROWS);
        adder.stripe(number, picture, [top, height]);
    }
    Ok(())
}

/// What adds the grain `p` describes to a picture of a width, bit depth and kind.
fn adder<'p>(
    p: &'p FilmGrain,
    (width, bit_depth, monochrome): (usize, u32, bool),
    identity: bool,
    limits: &Limits,
) -> Result<noise::Adder<'p>, Error> {
    let depth = Depth::new(bit_depth);
    let grain = generate(p, depth, monochrome);
    let stripes = noise::Stripes::new(width, monochrome, limits)?;
    Ok(noise::Adder::new(
        p,
        &grain,
        stripes,
        &luts(p),
        depth,
        identity,
    ))
}

/// Writes `picture` with its grain, as [`apply`] adds it, to `out` as `output::write` does. Only
/// some rows at a time are copied to add it to.
pub(crate) fn write_grained<T: Sample>(
    p: &FilmGrain,
    picture: &View<'_, T>,
    identity: bool,
    limits: &Limits,
    out: &mut Vec<u8>,
) -> Result<(), Error> {
    let (w, h) = (picture.width, picture.height);
    let shape = (w, picture.bit_depth, picture.monochrome);
    let mut adder = adder(p, shape, identity, limits)?;
    let size = [w, h.min(noise::ROWS)];
    let mut part = Picture::<T>::of(size[0], size[1], shape.1, shape.2, limits)?;
    let mut writer = Writer::new(picture, out);
    for (number, top) in (0..h).step_by(noise::ROWS).enumerate() {
        let height = (h - top).min(noise::ROWS);
        for (plane, (to, from)) in part.planes.iter_mut().zip(&picture.planes).enumerate() {
            let sub = usize::from(plane > 0);
            for y in 0..height.div_ceil(1 << sub) {
                let row = to.row_mut(0, y, w.div_ceil(1 << sub));
                let from = from.row(0, (top >> sub) + y, row.len());
                row.iter_mut().zip(from).for_each(|(to, &s)| *to = s);
            }
        }
        adder.stripe(number, &mut part, [0, height]);
        part.height = height;
        writer.rows(&part.view(), top);
    }
    Ok(())
}

/// The scaling function of each plane.
fn luts(p: &FilmGrain) -> [[u8; 256]; 3] {
    if p.chroma_scaling_from_luma {
        let luma = scaling_lut(
            &p.point_y_value,
            &p.point_y_scaling,
            usize::from(p.num_y_points),
        );
        [luma; 3]
    } else {
        [
            scaling_lut(
                &p.point_y_value,
                &p.point_y_scaling,
                usize::from(p.num_y_points),
            ),
            scaling_lut(
                &p.point_cb_value,
                &p.point_cb_scaling,
                usize::from(p.num_cb_points),
            ),
            scaling_lut(
                &p.point_cr_value,
                &p.point_cr_scaling,
                usize::from(p.num_cr_points),
            ),
        ]
    }
}

/// Whether the noise for a picture `width` samples wide is within `limits`.
pub(crate) fn fits(width: usize, monochrome: bool, limits: &Limits) -> Result<(), Error> {
    noise::Stripes::new(width, monochrome, limits).map(|_| ())
}

#[cfg(test)]
mod by_the_book;
#[cfg(test)]
mod tests;
