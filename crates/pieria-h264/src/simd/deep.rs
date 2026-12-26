//! The kernels for samples above 8 bits, [`Deep`] numbers of two bytes: vector code of 8 lanes
//! of 16 bits where a benchmark showed a gain, written once over the few instructions [`neon`]
//! or [`sse2`] names ([`edges`], [`interp`], [`blocks`]), each beside the scalar twin the bytes'
//! kernels have, compiled for these samples.

#[cfg(target_arch = "aarch64")]
use super::aarch64::has_neon as has_vectors;
use super::weighted::put_mixed_twin_of;
#[cfg(target_arch = "x86_64")]
use super::x86::has_sse2 as has_vectors;
use super::{Edge, Mix};
use crate::mc::interp::{self as twins, Src};
use crate::sample::{Deep, Kernels, Sample};

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod blocks;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod edges;
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
mod interp;
#[cfg(target_arch = "aarch64")]
mod neon;
#[cfg(target_arch = "x86_64")]
mod sse2;
#[cfg(target_arch = "aarch64")]
use neon as ops;
#[cfg(target_arch = "x86_64")]
use sse2 as ops;

/// Whether the processor has the instructions [`ops`] is compiled for.
#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
fn has_vectors() -> bool {
    false
}

/// `$vector` where the processor has vectors, which is what its `unsafe` needs, else `$twin`.
macro_rules! either {
    ($vector:expr, $twin:expr) => {{
        #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
        if has_vectors() {
            // SAFETY: the function is compiled for the instructions `has_vectors` has just said
            // the processor has, and asks for nothing else.
            return unsafe { $vector };
        }
        $twin
    }};
}

impl<const B: u32> Kernels for Deep<B> {
    #[inline(always)]
    fn idct4_add(d: &[i32; 16], px: &[[Self; 4]; 4]) -> [[Self; 4]; 4] {
        either!(blocks::idct4_add(d, px), super::idct4_add_twin(d, px))
    }

    #[inline(always)]
    fn idct8_add(d: &[i32; 64], px: &[[Self; 8]; 8]) -> [[Self; 8]; 8] {
        either!(blocks::idct8_add(d, px), super::idct8_add_twin(d, px))
    }

    #[inline(always)]
    fn luma_across(plane: &mut [Self], first: usize, stride: usize, e: &Edge) -> bool {
        either!(
            edges::luma_across(plane, first, stride, e),
            super::luma_across_twin(plane, first, stride, e)
        )
    }

    #[inline(always)]
    fn luma_along(plane: &mut [Self], first: usize, stride: usize, e: &Edge) -> bool {
        either!(
            edges::luma_along(plane, first, stride, e),
            super::luma_along_twin(plane, first, stride, e)
        )
    }

    #[inline(always)]
    fn chroma_across([cb, cr]: [&mut [Self]; 2], first: usize, stride: usize, e: &Edge) -> bool {
        either!(
            edges::chroma_across([cb, cr], first, stride, e),
            super::chroma_across_twin(cb, cr, first, stride, e)
        )
    }

    #[inline(always)]
    fn chroma_along([cb, cr]: [&mut [Self]; 2], first: usize, stride: usize, e: &Edge) -> bool {
        either!(
            edges::chroma_along([cb, cr], first, stride, e),
            super::chroma_along_twin(cb, cr, first, stride, e)
        )
    }

    #[inline(always)]
    fn luma_horizontal(src: Src<'_, Self>, r0: usize, wh: (usize, usize), out: &mut [Self; 256]) {
        either!(
            interp::luma_horizontal(src, r0, wh, out),
            twins::horizontal_twin(src, r0, wh, out)
        );
    }

    #[inline(always)]
    fn luma_vertical(src: Src<'_, Self>, c0: usize, wh: (usize, usize), out: &mut [Self; 256]) {
        either!(
            interp::luma_vertical(src, c0, wh, out),
            twins::vertical_twin(src, c0, wh, out)
        );
    }

    #[inline(always)]
    fn luma_centre(src: Src<'_, Self>, wh: (usize, usize), out: &mut [Self; 256]) {
        either!(
            interp::luma_centre(src, wh, out),
            twins::centre_twin(src, wh, out)
        );
    }

    #[inline(always)]
    fn average(out: &mut [Self; 256], other: &[Self; 256], wh: (usize, usize)) {
        // The compiler's own vectors do as well: a benchmark showed no gain from written ones.
        twins::average_twin(out, other, wh);
    }

    #[inline(always)]
    fn chroma_bilinear(
        src: Src<'_, Self>,
        weights: [u16; 4],
        wh: (usize, usize),
        out: &mut [Self; 64],
    ) {
        either!(
            interp::chroma_bilinear(src, weights, wh, out),
            twins::chroma_twin(src, weights, wh, out)
        );
    }

    #[inline(always)]
    fn means<const W: usize>(a: &[Self; W], b: &[Self; W]) -> [Self; W] {
        let mut out = [Self::default(); W];
        for ((o, &x), &z) in out.iter_mut().zip(a).zip(b) {
            *o = x.mean(z);
        }
        out
    }

    fn stream(from: &[Self], to: &mut [Self]) {
        super::stream::deep(from, to);
    }

    #[inline(always)]
    fn put_mixed<const W: usize, const P: usize>(
        plane: &mut [Self],
        (first, stride): (usize, usize),
        p: (&[Self], &[Self]),
        m: &Mix,
    ) {
        either!(
            blocks::put_mixed::<B, W, P>(plane, (first, stride), p, m),
            put_mixed_twin_of::<Self, W, P>(plane, first, stride, p, m)
        );
    }
}

#[cfg(test)]
mod tests;
