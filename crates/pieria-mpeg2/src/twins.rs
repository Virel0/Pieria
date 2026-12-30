//! The code compiled for wider instructions beside its twin, and the inverse DCT's faster ways
//! beside the transform they replace, for the `mpeg2_twins` fuzz target and the tests to compare
//! (see `docs/decisions/simd.md`). Not part of the crate's interface.

use crate::block::Block;
pub use crate::predict::{Halves, Planes, PlanesMut};
use crate::predict::{Target, View};
pub use crate::quarter::Quarter;
use crate::reconstruct::{add, residual};
use crate::simd::{self, Dest};

/// Whether this processor runs the code for wider instructions.
pub fn wide() -> bool {
    simd::wide()
}

/// What adding a block's inverse DCT to a prediction gave, each the 8 × 8 samples, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    /// By the code for wider instructions, where this processor has them: `None` inside where
    /// it left the block to the exact way.
    pub wide: Option<Option<[u8; 64]>>,
    /// By its twin, `None` where it left the block to the exact way.
    pub twin: Option<[u8; 64]>,
    /// As the decoder does it: the faster way, or where it can't settle a sample, the exact one.
    pub decoder: [u8; 64],
    /// By the transform the faster ways replace.
    pub reference: [u8; 64],
}

/// Adds the inverse DCT of `coefficients` (each a place and a value, as
/// `Block::from_coefficients` takes them) to `prediction`, or for an `intra` block puts it there,
/// every way there is.
pub fn idct_add(coefficients: &[(usize, i32)], prediction: &[u8; 64], intra: bool) -> Added {
    let block = Block::from_coefficients(coefficients);
    let run = |f: &mut dyn FnMut(&mut Dest<'_>) -> bool| {
        let mut data = *prediction;
        let mut dest = Dest {
            data: &mut data,
            offset: 0,
            stride: 8,
            intra,
        };
        f(&mut dest).then_some(data)
    };
    let wide = simd::wide().then(|| run(&mut |d| simd::idct_add(&block, d)));
    let twin = run(&mut |d| simd::idct_add_twin(&block, d));
    let mut samples = [0; 64];
    let decoder = run(&mut |d| {
        residual(&block, &mut samples, d);
        true
    });
    let mut reference = *prediction;
    crate::idct::reference::idct(&block.f, block.rows, block.cols, block.sum, &mut samples);
    add(&mut reference, 0, 8, &samples, intra);
    Added {
        wide,
        twin,
        decoder: decoder.unwrap_or(reference),
        reference,
    }
}

/// A prediction to form: from `plane`, `width` samples a line (`height` lines), or its field
/// `field`, at (`x`, `y`) of it, a block `size` (8 or 16) samples wide and `lines` lines, with
/// the half-sample flags and averaging in `flags`, into `out`, `stride` samples a line, at
/// `offset`.
#[derive(Debug, Clone)]
pub struct Prediction<'a> {
    pub plane: &'a [u8],
    pub width: usize,
    pub height: usize,
    pub field: Option<usize>,
    pub x: usize,
    pub y: usize,
    pub size: usize,
    pub lines: usize,
    pub flags: (bool, bool, bool),
    pub out: Vec<u8>,
    pub offset: usize,
    pub stride: usize,
}

impl Prediction<'_> {
    fn view(&self) -> View<'_> {
        let frame = View::frame(self.plane, self.width, self.height);
        self.field
            .map_or(frame, |parity| View::field(frame, parity))
    }

    fn target<'b>(&self, out: &'b mut [u8]) -> Target<'b> {
        Target {
            data: out,
            offset: self.offset,
            stride: self.stride,
            width: self.size,
            height: self.lines,
        }
    }
}

/// The prediction `p` forms, by the code for wider instructions (where this processor has it;
/// else its twin again) and by its twin: `out` after each.
pub fn predict(p: &Prediction<'_>) -> (Vec<u8>, Vec<u8>) {
    both_ways::<false>(p)
}

/// [`predict`] with the half-sample means rounded down, as MPEG-4 Part 2 asks of some pictures.
pub fn predict_down(p: &Prediction<'_>) -> (Vec<u8>, Vec<u8>) {
    both_ways::<true>(p)
}

fn both_ways<const DOWN: bool>(p: &Prediction<'_>) -> (Vec<u8>, Vec<u8>) {
    let src = p.view();
    let (mut wide, mut twin) = (p.out.clone(), p.out.clone());
    let (x, y, flags) = (p.x, p.y, p.flags);
    if p.size == 16 {
        simd::lines::<16, DOWN>(&src, x, y, flags, &mut p.target(&mut wide));
        crate::predict::width::<16, DOWN>(&src, x, y, flags, &mut p.target(&mut twin));
    } else {
        simd::lines::<8, DOWN>(&src, x, y, flags, &mut p.target(&mut wide));
        crate::predict::width::<8, DOWN>(&src, x, y, flags, &mut p.target(&mut twin));
    }
    (wide, twin)
}

/// Lines `from` written over `out`, `stride` apart, `after` samples past a cache line's place, past
/// the caches where this processor can, and by the twin: `out` after each.
pub fn stream<const W: usize>(
    from: &[[u8; W]],
    out: &[u8],
    stride: usize,
    after: usize,
) -> [Vec<u8>; 2] {
    let run = |write: &dyn Fn(&mut [u8])| {
        let mut room = vec![0; 64 + after + out.len()];
        let at = room.as_ptr().align_offset(64).min(64) + after;
        let room = room.get_mut(at..at + out.len()).unwrap_or_default();
        room.iter_mut().zip(out).for_each(|(r, &o)| *r = o);
        write(room);
        room.to_vec()
    };
    [
        run(&|to| simd::stream(from, to, stride)),
        run(&|to| simd::stream_twin(from, to, stride)),
    ]
}

/// The prediction of a macroblock from `src` at `from`, each its luma's and its chroma's, over
/// `out`, planes of `stride` samples a line, from the start, by the code for wider instructions and
/// by its twin: whether it was formed and `out` after each.
pub fn macroblock(
    src: &Planes<'_>,
    by: Halves,
    out: &[Vec<u8>; 3],
    stride: [usize; 2],
) -> [(bool, [Vec<u8>; 3]); 2] {
    let run = |form: &dyn Fn(&mut PlanesMut<'_>) -> bool| {
        let mut out = out.clone();
        let planes = out.each_mut().map(Vec::as_mut_slice);
        let at = [0; 2];
        let formed = form(&mut PlanesMut { planes, at, stride });
        (formed, out)
    };
    [
        run(&|to| simd::macroblock(src, by, to)),
        run(&|to| crate::predict::macroblock(src, by, to)),
    ]
}

/// The prediction of `p`'s block moved `by` quarters of a sample, its flags unused, by the code for
/// wider instructions and by its twin.
pub fn quarter(p: &Prediction<'_>, by: Quarter) -> (Vec<u8>, Vec<u8>) {
    let src = p.view();
    let (mut wide, mut twin) = (p.out.clone(), p.out.clone());
    let at = (p.x, p.y);
    if p.size == 16 {
        simd::quarter::<16>(&src, at, by, &mut p.target(&mut wide));
        crate::quarter::predict::<16>(&src, at, by, &mut p.target(&mut twin));
    } else {
        simd::quarter::<8>(&src, at, by, &mut p.target(&mut wide));
        crate::quarter::predict::<8>(&src, at, by, &mut p.target(&mut twin));
    }
    (wide, twin)
}

/// The predictions `cb` and `cr` form, 8 samples wide, together by the code for wider
/// instructions (where this processor has it; else its twin again), and one by one by its
/// twin: their `out` after each, Cb's then Cr's. They are taken together only where they
/// have the same place and shape, as the decoder takes them; else each on its own.
pub fn predict_pair(cb: &Prediction<'_>, cr: &Prediction<'_>) -> [Vec<u8>; 4] {
    pair_both_ways::<false>(cb, cr)
}

/// [`predict_pair`] with the half-sample means rounded down.
pub fn predict_pair_down(cb: &Prediction<'_>, cr: &Prediction<'_>) -> [Vec<u8>; 4] {
    pair_both_ways::<true>(cb, cr)
}

fn pair_both_ways<const DOWN: bool>(cb: &Prediction<'_>, cr: &Prediction<'_>) -> [Vec<u8>; 4] {
    let (cb_src, cr_src) = (cb.view(), cr.view());
    let (mut wide_cb, mut wide_cr) = (cb.out.clone(), cr.out.clone());
    let (mut twin_cb, mut twin_cr) = (cb.out.clone(), cr.out.clone());
    let (x, y, flags) = (cb.x, cb.y, cb.flags);
    simd::lines_pair::<DOWN>(
        [&cb_src, &cr_src],
        x,
        y,
        flags,
        [&mut cb.target(&mut wide_cb), &mut cr.target(&mut wide_cr)],
    );
    crate::predict::width::<8, DOWN>(&cb_src, x, y, flags, &mut cb.target(&mut twin_cb));
    crate::predict::width::<8, DOWN>(&cr_src, x, y, flags, &mut cr.target(&mut twin_cr));
    [wide_cb, wide_cr, twin_cb, twin_cr]
}
