//! The kernels for samples above 8 bits beside their twins, on numbers of 16 bits of which each
//! function takes the low `bits` (9, or 10 for anything else) as samples.

use super::{Edge, Weighting};
use crate::mc::interp::{self, Src};
use crate::sample::{Deep, Kernels, Sample};
use crate::simd;
use crate::weights::Weight;

/// Numbers as samples.
fn samples<const B: u32>(v: &[u16]) -> Vec<Deep<B>> {
    v.iter().map(|s| Deep(s & Deep::<B>::MAX as u16)).collect()
}

/// `N` samples from the start of `v`, zeros where it is shorter.
fn array<const B: u32, const N: usize>(v: &[u16]) -> [Deep<B>; N] {
    let mut out = [Deep(0); N];
    for (o, s) in out.iter_mut().zip(samples(v)) {
        *o = s;
    }
    out
}

/// Samples as numbers.
fn numbers<const B: u32>(v: &[Deep<B>]) -> Vec<u16> {
    v.iter().map(|s| s.0).collect()
}

/// Runs `$f::<9>` or `$f::<10>`.
macro_rules! at {
    ($bits:expr, $f:ident($($a:expr),*)) => {
        if $bits == 9 { $f::<9>($($a),*) } else { $f::<10>($($a),*) }
    };
}

/// Two planes, and whether any line of an edge was filtered.
pub type Filtered = ([Vec<u16>; 2], bool);

/// Edges of `planes` filtered in place with `e` from `at.0`, their rows `at.1` apart, each by the
/// vector units where the processor has them and by the twin: a vertical luma edge and a
/// horizontal one of the first plane, then a vertical chroma edge and a horizontal one of both.
/// Any place may be asked; `e`'s tC0 must be from -1 to 25.
pub fn edges(bits: u32, planes: [&[u16]; 2], at: (usize, usize), e: &Edge) -> [[Filtered; 2]; 4] {
    at!(bits, edges_of(planes, at, e))
}

fn edges_of<const B: u32>(
    planes: [&[u16]; 2],
    (first, stride): (usize, usize),
    e: &Edge,
) -> [[Filtered; 2]; 4] {
    type Run<'a, S> = &'a dyn Fn([&mut [S]; 2]) -> bool;
    let run = |f: Run<'_, Deep<B>>| {
        let mut p = planes.map(samples);
        let [a, b] = &mut p;
        let on = f([a, b]);
        (p.map(|p| numbers(&p)), on)
    };
    [
        [
            run(&|[p, _]| Deep::luma_across(p, first, stride, e)),
            run(&|[p, _]| simd::luma_across_twin(p, first, stride, e)),
        ],
        [
            run(&|[p, _]| Deep::luma_along(p, first, stride, e)),
            run(&|[p, _]| simd::luma_along_twin(p, first, stride, e)),
        ],
        [
            run(&|p| Deep::chroma_across(p, first, stride, e)),
            run(&|[cb, cr]| simd::chroma_across_twin(cb, cr, first, stride, e)),
        ],
        [
            run(&|p| Deep::chroma_along(p, first, stride, e)),
            run(&|[cb, cr]| simd::chroma_along_twin(cb, cr, first, stride, e)),
        ],
    ]
}

/// The luma predictions of a block `w` by `h` (each 16, 8 or 4) from `from`, whose rows are `w +
/// 5` apart and end where the filters' reach does or anywhere before, by the vector units where
/// the processor has them and by the twin, each from `before`: half samples along rows from
/// row `at` (0 to 5), down columns from column `at`, and the centre samples; and the chroma
/// prediction of a block half as wide and high from the same samples with `weights` (8-266).
pub fn interpolation(
    bits: u32,
    from: &[u16],
    before: &[u16],
    (wh, at): ((usize, usize), usize),
    weights: [u16; 4],
) -> [[Vec<u16>; 2]; 4] {
    at!(bits, interpolation_of(from, before, (wh, at), weights))
}

fn interpolation_of<const B: u32>(
    from: &[u16],
    before: &[u16],
    (wh, at): ((usize, usize), usize),
    weights: [u16; 4],
) -> [[Vec<u16>; 2]; 4] {
    let data = samples::<B>(from);
    let src = Src {
        data: &data,
        origin: 0,
        stride: wh.0 + 5,
    };
    let run = |f: &dyn Fn(&mut [Deep<B>; 256])| {
        let mut out = array(before);
        f(&mut out);
        numbers(&out)
    };
    let small = |f: &dyn Fn(&mut [Deep<B>; 64])| {
        let mut out = array(before);
        f(&mut out);
        numbers(&out)
    };
    let half = (wh.0 / 2, wh.1 / 2);
    [
        [
            run(&|o| Deep::luma_horizontal(src, at, wh, o)),
            run(&|o| interp::horizontal_twin(src, at, wh, o)),
        ],
        [
            run(&|o| Deep::luma_vertical(src, at, wh, o)),
            run(&|o| interp::vertical_twin(src, at, wh, o)),
        ],
        [
            run(&|o| Deep::luma_centre(src, wh, o)),
            run(&|o| interp::centre_twin(src, wh, o)),
        ],
        [
            small(&|o| Deep::chroma_bilinear(src, weights, half, o)),
            small(&|o| interp::chroma_twin(src, weights, half, o)),
        ],
    ]
}

/// The 4x4 inverse transform of `d`'s first 16 numbers added to `px`'s first 16, then the 8x8 one
/// of all of `d` added to all of `px`, each by the vector units where the processor has them and
/// by the twin. `d` holds scaled coefficients, which fit `bits + 8` bits.
pub fn transforms(bits: u32, d: &[i32; 64], px: &[u16; 64]) -> [[Vec<u16>; 2]; 2] {
    at!(bits, transforms_of(d, px))
}

fn transforms_of<const B: u32>(d: &[i32; 64], px: &[u16; 64]) -> [[Vec<u16>; 2]; 2] {
    let px: [Deep<B>; 64] = array(px);
    let row4 = |y| px.as_chunks().0.get(y).copied().unwrap_or([Deep(0); 4]);
    let row8 = |y| px.as_chunks().0.get(y).copied().unwrap_or([Deep(0); 8]);
    let (px4, px8) = (std::array::from_fn(row4), std::array::from_fn(row8));
    let small = d.first_chunk().unwrap_or(&[0; 16]);
    [
        [
            numbers(Deep::idct4_add(small, &px4).as_flattened()),
            numbers(simd::idct4_add_twin(small, &px4).as_flattened()),
        ],
        [
            numbers(Deep::idct8_add(d, &px8).as_flattened()),
            numbers(simd::idct8_add_twin(d, &px8).as_flattened()),
        ],
    ]
}

/// A square block `w` wide of a luma prediction (or a chroma one) `p0` and another `p1` weighted
/// together by `weighting` and written over the rows of `plane` from `at.0`, `at.1` apart, by the
/// vector units where the processor has them and by the twin. A weighting past what the vector
/// units take gives nothing.
pub fn weighted(
    bits: u32,
    plane: &[u16],
    at: (usize, usize),
    p: [&[u16]; 2],
    size: (usize, bool),
    weighting: Weighting,
) -> Option<[Vec<u16>; 2]> {
    at!(bits, weighted_of(plane, at, p, size, weighting))
}

fn weighted_of<const B: u32>(
    plane: &[u16],
    (first, stride): (usize, usize),
    p: [&[u16]; 2],
    (w, luma): (usize, bool),
    (log_wd, weights, offsets): Weighting,
) -> Option<[Vec<u16>; 2]> {
    use simd::put_mixed_twin_of as twin;
    let m = simd::Mix::two(&Weight {
        log_wd,
        w: weights,
        o: offsets,
    })?;
    let [p0, p1] = p.map(samples::<B>);
    let (mut a, mut b) = (samples::<B>(plane), samples::<B>(plane));
    let p = (&p0[..], &p1[..]);
    macro_rules! run {
        ($W:literal, $P:literal) => {{
            Deep::put_mixed::<$W, $P>(&mut a, (first, stride), p, &m);
            twin::<_, $W, $P>(&mut b, first, stride, p, &m);
        }};
    }
    match (w, luma) {
        (16, true) => run!(16, 16),
        (8, true) => run!(8, 16),
        (_, true) => run!(4, 16),
        (8, false) => run!(8, 8),
        (4, false) => run!(4, 8),
        _ => run!(2, 8),
    }
    Some([numbers(&a), numbers(&b)])
}

/// [`super::stream`] for samples above 8 bits, `skip` in samples.
pub fn stream(bits: u32, from: &[u16], skip: usize) -> [Vec<u16>; 2] {
    at!(bits, stream_of(from, skip))
}

fn stream_of<const B: u32>(from: &[u16], skip: usize) -> [Vec<u16>; 2] {
    let (from, skip) = (samples::<B>(from), skip % 8);
    [Deep::stream, simd::stream_twin].map(|copy: fn(&[Deep<B>], &mut [Deep<B>])| {
        let mut to = vec![Deep(1); skip + from.len() + 1];
        if let Some(room) = to.get_mut(skip..skip + from.len()) {
            copy(&from, room);
        }
        numbers(&to)
    })
}
