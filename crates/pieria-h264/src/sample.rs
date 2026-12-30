//! A picture's samples: bytes at 8 bits, and [`Deep`] numbers of two bytes at 9 and 10. The
//! decoding is written once over [`Sample`] and compiled for each, so what the bit depth
//! changes (clipping, the QP range, the sizes of levels) is a constant wherever it is asked,
//! and the code for 8 bits is what it was before there was another
//! (`docs/decisions/h264-cpu-decoder.md`).

use std::fmt::Debug;
use std::sync::OnceLock;

use crate::frame::shared::Rest;
use crate::frame::{Frame, Shared, Spare};
use crate::mc::interp::{self, Src};
use crate::mc::{Preds, Scratch};
use crate::picture::Planes;
use crate::simd::{self, Edge, Mix};

/// The three planes of a picture, Y, Cb and Cr.
pub(crate) type Three<S> = [Rest<S>; 3];

/// A sample of a picture, and with it the picture's bit depth.
pub(crate) trait Sample:
    Copy + Default + Debug + PartialEq + Eq + Send + Sync + 'static
{
    /// `BitDepthY` and `BitDepthC`, which are the same in every stream decoded.
    const BITS: u32;
    /// The largest sample.
    const MAX: i32 = (1 << Self::BITS) - 1;
    /// The middle one, which prediction with nothing to predict from gives.
    const GREY: i32 = 1 << (Self::BITS - 1);
    /// `BitDepth - 8`: how far up the thresholds of 8 bits are shifted (8.4.2.3, 8.7.2.2).
    const UP: u32 = Self::BITS - 8;
    /// `QpBdOffsetY` and `QpBdOffsetC` (7.4.2.1.1): how far below 0 a QP goes.
    const QP_BD_OFFSET: i32 = 6 * Self::UP as i32;
    /// Where levels and scaled coefficients end: from `-COEFFS` to `COEFFS - 1` in a conformant
    /// stream (7.4.5.3.2, 8.5.12.1).
    const COEFFS: i32 = 1 << (Self::BITS + 7);

    /// The sample as a number.
    fn int(self) -> i32;
    /// `v`, which is a sample.
    fn of(v: i32) -> Self;
    /// `Clip1(v)` (5-8).
    #[inline(always)]
    fn clip(v: i32) -> Self {
        Self::of(v.clamp(0, Self::MAX))
    }
    /// The mean of two samples, rounded up.
    #[inline(always)]
    fn mean(self, other: Self) -> Self {
        Self::of((self.int() + other.int() + 1) >> 1)
    }
}

/// Where a picture and the decoder's buffers keep samples of one kind.
pub(crate) trait Kept: Kernels {
    /// The planes of `p` that hold these samples: empty where it holds others.
    fn planes(p: &Planes) -> [&Rest<Self>; 3];
    /// [`Kept::planes`], to write.
    fn planes_mut(p: &mut Planes) -> [&mut Rest<Self>; 3];
    /// The shared planes of `f` for these samples.
    fn shared(f: &Frame) -> &OnceLock<Shared<Self>>;
    /// The spare buffers of these samples.
    fn spare(s: &mut Spare) -> &mut Vec<[Vec<Self>; 3]>;
    /// The room for predictions of these samples.
    fn scratch(s: &mut Scratch) -> &mut Option<Box<Preds<Self>>>;
}

/// The kernels of the `simd` module for a kind of sample: [`simd`]'s functions for bytes, and
/// [`simd::deep`]'s for the rest.
pub(crate) trait Kernels: Sample {
    fn idct4_add(d: &[i32; 16], px: &[[Self; 4]; 4]) -> [[Self; 4]; 4];
    fn idct8_add(d: &[i32; 64], px: &[[Self; 8]; 8]) -> [[Self; 8]; 8];
    fn luma_across(plane: &mut [Self], first: usize, stride: usize, e: &Edge) -> bool;
    fn luma_along(plane: &mut [Self], first: usize, stride: usize, e: &Edge) -> bool;
    fn chroma_across(planes: [&mut [Self]; 2], first: usize, stride: usize, e: &Edge) -> bool;
    fn chroma_along(planes: [&mut [Self]; 2], first: usize, stride: usize, e: &Edge) -> bool;
    fn luma_horizontal(src: Src<'_, Self>, r0: usize, wh: (usize, usize), out: &mut [Self; 256]);
    fn luma_vertical(src: Src<'_, Self>, c0: usize, wh: (usize, usize), out: &mut [Self; 256]);
    fn luma_centre(src: Src<'_, Self>, wh: (usize, usize), out: &mut [Self; 256]);
    fn average(out: &mut [Self; 256], other: &[Self; 256], wh: (usize, usize));
    /// The samples at a quarter of a sample ([`simd::luma_quarter`]).
    #[inline(always)]
    fn luma_quarter(
        src: Src<'_, Self>,
        fractions: (i32, i32),
        wh: (usize, usize),
        out: &mut [Self; 256],
    ) {
        interp::quarter(src, fractions, wh, out);
    }
    fn chroma_bilinear(
        src: Src<'_, Self>,
        weights: [u16; 4],
        wh: (usize, usize),
        out: &mut [Self; 64],
    );
    /// Both components' chroma predictions at eighths of a sample ([`simd::chroma_pair`]).
    #[inline(always)]
    fn chroma_pair(
        srcs: [Src<'_, Self>; 2],
        eighths: (u16, u16),
        wh: (usize, usize),
        out: [&mut [Self; 64]; 2],
    ) {
        for (src, out) in srcs.into_iter().zip(out) {
            Self::chroma_bilinear(src, interp::weights(eighths), wh, out);
        }
    }
    /// A luma prediction written straight to its plane ([`simd::luma_put`]).
    #[inline(always)]
    fn luma_put(
        _: Src<'_, Self>,
        _: (i32, i32),
        _: (usize, usize),
        _: (&mut [Self], usize, usize),
        _: &mut [Self; 256],
    ) -> bool {
        false
    }
    /// Both components' chroma predictions written straight to their planes
    /// ([`simd::chroma_put`]).
    #[inline(always)]
    fn chroma_put(
        _: [Src<'_, Self>; 2],
        _: (u16, u16),
        _: (usize, usize),
        _: [&mut [Self]; 2],
        _: (usize, usize),
    ) -> bool {
        false
    }
    /// The means of two rows, each rounded up.
    fn means<const W: usize>(a: &[Self; W], b: &[Self; W]) -> [Self; W];
    fn put_mixed<const W: usize, const P: usize>(
        plane: &mut [Self],
        at: (usize, usize),
        p: (&[Self], &[Self]),
        m: &Mix,
    );
}

/// A sample of `BITS` bits, 9 or 10, in the low bits of two bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(transparent)]
pub(crate) struct Deep<const BITS: u32>(pub(crate) u16);

/// A sample of 9 bits.
pub(crate) type Nine = Deep<9>;

/// A sample of 10 bits.
pub(crate) type Ten = Deep<10>;

impl Sample for u8 {
    const BITS: u32 = 8;

    #[inline(always)]
    fn int(self) -> i32 {
        i32::from(self)
    }

    #[inline(always)]
    fn of(v: i32) -> Self {
        v as u8
    }
}

impl Kept for u8 {
    #[inline(always)]
    fn planes(p: &Planes) -> [&Rest<Self>; 3] {
        [&p.y, &p.cb, &p.cr]
    }

    #[inline(always)]
    fn planes_mut(p: &mut Planes) -> [&mut Rest<Self>; 3] {
        [&mut p.y, &mut p.cb, &mut p.cr]
    }

    #[inline(always)]
    fn shared(f: &Frame) -> &OnceLock<Shared<Self>> {
        &f.shared
    }

    fn spare(s: &mut Spare) -> &mut Vec<[Vec<Self>; 3]> {
        &mut s.planes
    }

    #[inline(always)]
    fn scratch(s: &mut Scratch) -> &mut Option<Box<Preds<Self>>> {
        &mut s.eight
    }
}

impl Kernels for u8 {
    #[inline(always)]
    fn idct4_add(d: &[i32; 16], px: &[[Self; 4]; 4]) -> [[Self; 4]; 4] {
        simd::idct4_add(d, px)
    }

    #[inline(always)]
    fn idct8_add(d: &[i32; 64], px: &[[Self; 8]; 8]) -> [[Self; 8]; 8] {
        simd::idct8_add(d, px)
    }

    #[inline(always)]
    fn luma_across(plane: &mut [Self], first: usize, stride: usize, e: &Edge) -> bool {
        simd::luma_across(plane, first, stride, e)
    }

    #[inline(always)]
    fn luma_along(plane: &mut [Self], first: usize, stride: usize, e: &Edge) -> bool {
        simd::luma_along(plane, first, stride, e)
    }

    #[inline(always)]
    fn chroma_across([cb, cr]: [&mut [Self]; 2], first: usize, stride: usize, e: &Edge) -> bool {
        simd::chroma_across(cb, cr, first, stride, e)
    }

    #[inline(always)]
    fn chroma_along([cb, cr]: [&mut [Self]; 2], first: usize, stride: usize, e: &Edge) -> bool {
        simd::chroma_along(cb, cr, first, stride, e)
    }

    #[inline(always)]
    fn luma_horizontal(src: Src<'_, Self>, r0: usize, wh: (usize, usize), out: &mut [Self; 256]) {
        simd::luma_horizontal(src, r0, wh, out);
    }

    #[inline(always)]
    fn luma_vertical(src: Src<'_, Self>, c0: usize, wh: (usize, usize), out: &mut [Self; 256]) {
        simd::luma_vertical(src, c0, wh, out);
    }

    #[inline(always)]
    fn luma_centre(src: Src<'_, Self>, wh: (usize, usize), out: &mut [Self; 256]) {
        simd::luma_centre(src, wh, out);
    }

    #[inline(always)]
    fn average(out: &mut [Self; 256], other: &[Self; 256], wh: (usize, usize)) {
        simd::average(out, other, wh);
    }

    #[inline(always)]
    fn luma_quarter(
        src: Src<'_, Self>,
        fractions: (i32, i32),
        wh: (usize, usize),
        out: &mut [Self; 256],
    ) {
        simd::luma_quarter(src, fractions, wh, out);
    }

    #[inline(always)]
    fn chroma_bilinear(
        src: Src<'_, Self>,
        weights: [u16; 4],
        wh: (usize, usize),
        out: &mut [Self; 64],
    ) {
        simd::chroma_bilinear(src, weights, wh, out);
    }

    #[inline(always)]
    fn chroma_pair(
        srcs: [Src<'_, Self>; 2],
        eighths: (u16, u16),
        wh: (usize, usize),
        out: [&mut [Self; 64]; 2],
    ) {
        simd::chroma_pair(srcs, eighths, wh, out);
    }

    #[inline(always)]
    fn luma_put(
        src: Src<'_, Self>,
        fractions: (i32, i32),
        wh: (usize, usize),
        to: (&mut [Self], usize, usize),
        room: &mut [Self; 256],
    ) -> bool {
        simd::luma_put(src, fractions, wh, to, room)
    }

    #[inline(always)]
    fn chroma_put(
        srcs: [Src<'_, Self>; 2],
        eighths: (u16, u16),
        wh: (usize, usize),
        planes: [&mut [Self]; 2],
        at: (usize, usize),
    ) -> bool {
        simd::chroma_put(srcs, eighths, wh, planes, at)
    }

    #[inline(always)]
    fn means<const W: usize>(a: &[Self; W], b: &[Self; W]) -> [Self; W] {
        simd::mean(a, b)
    }

    #[inline(always)]
    fn put_mixed<const W: usize, const P: usize>(
        plane: &mut [Self],
        (first, stride): (usize, usize),
        p: (&[Self], &[Self]),
        m: &Mix,
    ) {
        simd::put_mixed::<W, P>(plane, first, stride, p, m);
    }
}

impl<const B: u32> Sample for Deep<B> {
    const BITS: u32 = B;

    #[inline(always)]
    fn int(self) -> i32 {
        i32::from(self.0)
    }

    #[inline(always)]
    fn of(v: i32) -> Self {
        Self(v as u16)
    }
}

/// [`Kept`] for samples of `$bits` bits, in the fields `$field`.
macro_rules! deep {
    ($bits:literal, $field:ident) => {
        impl Kept for Deep<$bits> {
            #[inline(always)]
            fn planes(p: &Planes) -> [&Rest<Self>; 3] {
                p.$field.each_ref()
            }

            #[inline(always)]
            fn planes_mut(p: &mut Planes) -> [&mut Rest<Self>; 3] {
                p.$field.each_mut()
            }

            #[inline(always)]
            fn shared(f: &Frame) -> &OnceLock<Shared<Self>> {
                &f.$field
            }

            fn spare(s: &mut Spare) -> &mut Vec<[Vec<Self>; 3]> {
                &mut s.$field
            }

            #[inline(always)]
            fn scratch(s: &mut Scratch) -> &mut Option<Box<Preds<Self>>> {
                &mut s.$field
            }
        }
    };
}

deep!(9, nine);
deep!(10, ten);

/// Runs `$run` with `$S` the samples of a picture of `$bits` bits: 8, 9 or 10. The arms' order
/// places the code in the binary: with 8 second, what all depths share lies beside 8 bits' own.
/// With 8 last, 8-bit field pictures took 1.8 % longer on a small x86-64 core
/// (docs/benchmarks/2026-12-24-h264-cpu-ten-bits.md).
macro_rules! at_depth {
    ($bits:expr, $S:ident => $run:expr) => {
        match $bits {
            9 => {
                type $S = $crate::sample::Nine;
                $run
            }
            8 => {
                type $S = u8;
                $run
            }
            _ => {
                type $S = $crate::sample::Ten;
                $run
            }
        }
    };
}
pub(crate) use at_depth;
