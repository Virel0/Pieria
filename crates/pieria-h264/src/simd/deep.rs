//! The kernels for samples above 8 bits, 16 bits a lane.

use super::weighted::put_mixed_twin_of;
use super::{Edge, Mix};
use crate::mc::interp::{self, Src};
use crate::sample::{Deep, Kernels, Sample};

impl<const B: u32> Kernels for Deep<B> {
    fn idct4_add(d: &[i32; 16], px: &[[Self; 4]; 4]) -> [[Self; 4]; 4] {
        super::idct4_add_twin(d, px)
    }
    fn idct8_add(d: &[i32; 64], px: &[[Self; 8]; 8]) -> [[Self; 8]; 8] {
        super::idct8_add_twin(d, px)
    }
    fn luma_across(plane: &mut [Self], first: usize, stride: usize, e: &Edge) -> bool {
        super::luma_across_twin(plane, first, stride, e)
    }
    fn luma_along(plane: &mut [Self], first: usize, stride: usize, e: &Edge) -> bool {
        super::luma_along_twin(plane, first, stride, e)
    }
    fn chroma_across([cb, cr]: [&mut [Self]; 2], first: usize, stride: usize, e: &Edge) -> bool {
        super::chroma_across_twin(cb, cr, first, stride, e)
    }
    fn chroma_along([cb, cr]: [&mut [Self]; 2], first: usize, stride: usize, e: &Edge) -> bool {
        super::chroma_along_twin(cb, cr, first, stride, e)
    }
    fn luma_horizontal(src: Src<'_, Self>, r0: usize, wh: (usize, usize), out: &mut [Self; 256]) {
        interp::horizontal_twin(src, r0, wh, out);
    }
    fn luma_vertical(src: Src<'_, Self>, c0: usize, wh: (usize, usize), out: &mut [Self; 256]) {
        interp::vertical_twin(src, c0, wh, out);
    }
    fn luma_centre(src: Src<'_, Self>, wh: (usize, usize), out: &mut [Self; 256]) {
        interp::centre_twin(src, wh, out);
    }
    fn average(out: &mut [Self; 256], other: &[Self; 256], wh: (usize, usize)) {
        interp::average_twin(out, other, wh);
    }
    fn chroma_bilinear(
        src: Src<'_, Self>,
        weights: [u16; 4],
        wh: (usize, usize),
        out: &mut [Self; 64],
    ) {
        interp::chroma_twin(src, weights, wh, out);
    }
    fn means<const W: usize>(a: &[Self; W], b: &[Self; W]) -> [Self; W] {
        let mut out = [Self::default(); W];
        for ((o, &x), &z) in out.iter_mut().zip(a).zip(b) {
            *o = x.mean(z);
        }
        out
    }
    fn put_mixed<const W: usize, const P: usize>(
        plane: &mut [Self],
        (first, stride): (usize, usize),
        p: (&[Self], &[Self]),
        m: &Mix,
    ) {
        put_mixed_twin_of::<Self, W, P>(plane, first, stride, p, m);
    }
}
