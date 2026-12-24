//! The add noise synthesis process (7.18.3.5): the grain cut into 32 by 32 blocks at random
//! offsets, their edges blended, and the result scaled and added to the frame.
//!
//! The specification makes the noise for the whole frame first. Here it is made for a stripe
//! of 32 luma rows, added to them, and its last rows kept to blend with the next stripe's
//! first.

use pieria_core::{Error, Limits};
use pieria_headers::av1::FilmGrain;

use super::{CHROMA_W, Depth, Grain, LUMA_W, Random, scale};
use crate::picture::Picture;
use crate::plane::Sample;
use crate::simd::rows::{Adding, add_noise};
use crate::util::{at, round2};

/// The rows of luma a stripe adds noise to, and how many more it makes to blend with the
/// next one's.
pub(super) const ROWS: usize = 32;
const MORE: usize = 2;

/// The noise of one plane for a stripe: rows of `stride` numbers.
#[derive(Debug, Default)]
struct Noise {
    rows: Vec<i16>,
    stride: usize,
    /// The rows of the stripe before that lie over this one's first.
    before: Vec<i16>,
}

/// What a frame's noise is made in, a stripe after another.
#[derive(Debug, Default)]
pub(super) struct Stripes {
    planes: [Noise; 3],
}

/// The weights of the block or stripe before and of the one after where they overlap, for
/// luma and for chroma.
const LUMA_BLEND: [[i32; 2]; 2] = [[27, 17], [17, 27]];
const CHROMA_BLEND: [[i32; 2]; 1] = [[23, 22]];

/// The weights of each row or column of an overlap.
fn blend_weights(sub: usize) -> &'static [[i32; 2]] {
    if sub == 0 { &LUMA_BLEND } else { &CHROMA_BLEND }
}

/// The noise `old` and `new` blended.
#[inline(always)]
fn blend(old: i16, new: i16, [of_old, of_new]: [i32; 2], depth: Depth) -> i16 {
    let sum = i32::from(old) * of_old + i32::from(new) * of_new;
    round2(sum, 5).max(depth.min).min(depth.max) as i16
}

impl Noise {
    /// Makes stripe `number` of plane `plane`, of a frame `luma_w` luma samples wide.
    fn make(
        &mut self,
        p: &FilmGrain,
        source: &[i16],
        depth: Depth,
        plane: usize,
        [luma_w, number]: [usize; 2],
    ) {
        let sub = usize::from(plane > 0);
        let source_w = if sub == 0 { LUMA_W } else { CHROMA_W };
        let kept = (ROWS >> sub) * self.stride;
        let after = self.rows.get(kept..).unwrap_or_default();
        self.before.copy_from_slice(after);
        let side = (ROWS + MORE) >> sub;
        let seed = u32::from(p.grain_seed)
            ^ ((((number * 37 + 178) & 255) as u32) << 8)
            ^ ((number * 173 + 105) & 255) as u32;
        let mut random = Random(seed);
        for x in (0..luma_w.div_ceil(2)).step_by(16) {
            // One random number places a block in every plane; each plane's stripe draws the
            // same ones again from the stripe's seed.
            let rand = random.next(8) as usize;
            let (offset_x, offset_y) = (rand >> 4, rand & 15);
            let [plane_x, plane_y] = if sub == 1 {
                [6 + offset_x, 6 + offset_y]
            } else {
                [9 + offset_x * 2, 9 + offset_y * 2]
            };
            let to = if sub == 1 { x } else { x * 2 };
            let from = source.chunks_exact(source_w).skip(plane_y);
            for (row, from) in self.rows.chunks_exact_mut(self.stride).zip(from) {
                let from = from.get(plane_x..plane_x + side).unwrap_or_default();
                let row = row.get_mut(to..to + side).unwrap_or_default();
                let mut done = 0;
                if p.overlap_flag && x > 0 {
                    let weights = blend_weights(sub);
                    done = weights.len();
                    for ((out, &new), &weights) in row.iter_mut().zip(from).zip(weights) {
                        *out = blend(*out, new, weights, depth);
                    }
                }
                if let (Some(row), Some(from)) = (row.get_mut(done..), from.get(done..)) {
                    row.copy_from_slice(from);
                }
            }
        }
        if p.overlap_flag && number > 0 {
            let rows = self.rows.chunks_exact_mut(self.stride);
            let before = self.before.chunks_exact(self.stride);
            for ((row, before), &weights) in rows.zip(before).zip(blend_weights(sub)) {
                for (out, &old) in row.iter_mut().zip(before) {
                    *out = blend(old, *out, weights, depth);
                }
            }
        }
    }
}

impl Stripes {
    /// What the noise of a frame `luma_w` luma samples wide is made in.
    pub(super) fn new(luma_w: usize, monochrome: bool, limits: &Limits) -> Result<Self, Error> {
        let mut stripes = Self::default();
        let planes = if monochrome { 1 } else { 3 };
        for (plane, noise) in stripes.planes.iter_mut().enumerate().take(planes) {
            let sub = usize::from(plane > 0);
            // A block may start in the frame's last column.
            noise.stride = luma_w + ROWS + MORE + 2;
            let len = noise.stride * ((ROWS + MORE) >> sub);
            let kept = noise.stride * (MORE >> sub);
            limits.allocation((len + kept) as u64 * 2, 0)?;
            noise.rows = vec![0; len];
            noise.before = vec![0; kept];
        }
        Ok(stripes)
    }
}

/// `scale_lut( )` of every sample of a depth.
struct Scales(Vec<u8>);

impl Scales {
    fn new(lut: &[u8; 256], bits: u32) -> Self {
        Self((0..1 << bits).map(|v| scale(lut, v, bits) as u8).collect())
    }

    #[inline(always)]
    fn get(&self, sample: i32) -> u8 {
        at(&self.0, sample as usize)
    }
}

/// What a chroma plane's noise is scaled by: the luma over a sample alone, or it and the
/// sample itself by these weights and this offset.
#[derive(Debug, Clone, Copy)]
struct Merge {
    luma: i32,
    own: i32,
    offset: i32,
    max: i32,
}

/// The scale of the noise of each sample of a chroma row, from the row of luma over it.
fn chroma_scales<T: Sample>(
    row: &[T],
    luma: &[T],
    merge: Option<Merge>,
    scales: &Scales,
    out: &mut Vec<u8>,
) {
    out.clear();
    // The last luma sample stands for the one after it too where the width is odd.
    let average = |pair: &[T]| -> i32 {
        let here: i32 = pair.first().copied().unwrap_or_default().into();
        let next: i32 = pair.last().copied().unwrap_or_default().into();
        round2(here + next, 1)
    };
    let pairs = luma.chunks(2).map(average).zip(row);
    if let Some(m) = merge {
        out.extend(pairs.map(|(average, &own)| {
            let combined = average * m.luma + Into::<i32>::into(own) * m.own;
            scales.get(((combined >> 6) + m.offset).max(0).min(m.max))
        }));
    } else {
        out.extend(pairs.map(|(average, _)| scales.get(average)));
    }
}

/// What adds a frame's noise to it, a stripe after another.
pub(super) struct Adder<'p> {
    p: &'p FilmGrain,
    depth: Depth,
    stripes: Stripes,
    /// Which planes take noise, and what chroma's is scaled by.
    planes: [(bool, Option<Merge>); 3],
    /// The grain of each plane, and what scales it.
    sources: [Vec<i16>; 3],
    scales: [Scales; 3],
    /// How noise is added to luma, and to chroma.
    adding: [Adding; 2],
    row_scales: Vec<u8>,
}

/// Which planes take noise, and what chroma's is scaled by.
fn uses(p: &FilmGrain, bits: u32) -> [(bool, Option<Merge>); 3] {
    let up = bits - 8;
    let merge = |luma_mult: u8, mult: u8, offset: u16| {
        (!p.chroma_scaling_from_luma).then(|| Merge {
            luma: i32::from(luma_mult) - 128,
            own: i32::from(mult) - 128,
            offset: (i32::from(offset) - 256) << up,
            max: (1 << bits) - 1,
        })
    };
    let from_luma = p.chroma_scaling_from_luma;
    [
        (p.num_y_points > 0, None),
        (
            p.num_cb_points > 0 || from_luma,
            merge(p.cb_luma_mult, p.cb_mult, p.cb_offset),
        ),
        (
            p.num_cr_points > 0 || from_luma,
            merge(p.cr_luma_mult, p.cr_mult, p.cr_offset),
        ),
    ]
}

impl<'p> Adder<'p> {
    /// What adds the noise made of `grain` in `stripes`, scaled by `luts`.
    pub(super) fn new(
        p: &'p FilmGrain,
        grain: &Grain,
        stripes: Stripes,
        luts: &[[u8; 256]; 3],
        depth: Depth,
        identity: bool,
    ) -> Self {
        let bits = depth.bits;
        let up = bits - 8;
        let restricted = p.clip_to_restricted_range;
        let adding = |most: i16| Adding {
            shift: u32::from(p.grain_scaling_minus_8) + 8,
            low: if restricted { 16 << up } else { 0 },
            high: if restricted {
                most << up
            } else {
                (256 << up) - 1
            },
        };
        Self {
            p,
            depth,
            stripes,
            planes: uses(p, bits),
            sources: [&grain.luma, &grain.cb, &grain.cr]
                .map(|grain| grain.iter().map(|&g| g as i16).collect()),
            scales: luts.each_ref().map(|lut| Scales::new(lut, bits)),
            adding: [adding(235), adding(if identity { 235 } else { 240 })],
            row_scales: Vec::new(),
        }
    }

    /// Adds the noise of stripe `number` of a frame, each called for once and in order, to the
    /// `height` rows of `picture`, which is as wide, from `top` on.
    pub(super) fn stripe<T: Sample>(
        &mut self,
        number: usize,
        picture: &mut Picture<T>,
        [top, height]: [usize; 2],
    ) {
        let w = picture.width;
        let [luma, chroma @ ..] = &mut picture.planes;
        let noises = self.stripes.planes.iter_mut().zip(&self.planes).enumerate();
        for ((plane, (noise, &(used, _))), source) in noises.zip(&self.sources) {
            if used && noise.stride > 0 {
                noise.make(self.p, source, self.depth, plane, [w, number]);
            }
        }
        let [luma_noise, chroma_noise @ ..] = &self.stripes.planes;
        let [luma_scales, chroma_scales_of @ ..] = &self.scales;
        let [(luma_used, _), chroma_uses @ ..] = &self.planes;
        let [to_luma, to_chroma] = self.adding;
        let row_scales = &mut self.row_scales;
        // Chroma first: its noise is scaled by the luma without noise.
        let each = chroma.iter_mut().zip(chroma_noise);
        for ((to, noise), (scales, &(used, merge))) in
            each.zip(chroma_scales_of.iter().zip(chroma_uses))
        {
            if !used || noise.stride == 0 {
                continue;
            }
            let rows = to.rows_mut(0, top / 2, w.div_ceil(2), height.div_ceil(2));
            for (i, (row, noise)) in rows.zip(noise.rows.chunks_exact(noise.stride)).enumerate() {
                let over = luma.row(0, top + i * 2, w);
                chroma_scales(row, over, merge, scales, row_scales);
                add_noise(row, row_scales, noise, to_chroma);
            }
        }
        if *luma_used {
            let rows = luma.rows_mut(0, top, w, height);
            for (row, noise) in rows.zip(luma_noise.rows.chunks_exact(luma_noise.stride)) {
                row_scales.clear();
                row_scales.extend(row.iter().map(|&s| luma_scales.get(s.into())));
                add_noise(row, row_scales, noise, to_luma);
            }
        }
    }
}
