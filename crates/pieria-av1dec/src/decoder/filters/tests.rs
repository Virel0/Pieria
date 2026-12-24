//! The filters in steps against each of them run over the whole frame in turn, as the
//! specification does.

use super::*;
use crate::craft::test_frame_with;
use crate::picture::Image;
use crate::restore::LrUnit;
use crate::superres::upscale;

/// Pseudorandom numbers, the same on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n) as usize
    }
}

/// A frame before its filters: random samples about a slope, blocks of one transform size in
/// each 64x64, lines of blocks skipped now and then, and restoration units of every kind.
fn canvas(random: &mut Random, f: &FrameCtx<'_>, limits: &Limits) -> Canvas {
    let size = &f.hdr.size;
    let (width, height) = (size.frame_width as usize, size.frame_height as usize);
    let mut picture = Picture::new(width, height, f.bit_depth, false, limits).unwrap();
    for plane in &mut picture.planes {
        let (across, spread) = (plane.width.max(1), 4 + random.below(60) as u64);
        for (i, s) in plane.data.iter_mut().enumerate() {
            *s = (60 + (i % across) / 8 + i / across / 8 + random.below(spread)) as u16;
        }
    }
    let mut mi: Grid<Mi> = Grid::new(f.mi_cols + 32, f.mi_rows + 32, limits).unwrap();
    let mut cdef_idx: Grid<i8> = Grid::new(f.mi_cols / 16 + 3, f.mi_rows / 16 + 3, limits).unwrap();
    for (x, y) in (0..f.mi_cols / 16 + 2).flat_map(|x| (0..f.mi_rows / 16 + 2).map(move |y| (x, y)))
    {
        let tx = random.below(5) as u8;
        let chroma = tx.saturating_sub(1).min(3);
        mi.each(x * 16, y * 16, 16, 16, |m| m.lf_tx = [tx, chroma, chroma]);
        let idx = random.below(9) as i8 - 1;
        cdef_idx.each(x, y, 1, 1, |i| *i = idx);
    }
    for y in (0..f.mi_rows).step_by(2) {
        let kept = random.below(3);
        for x in (0..f.mi_cols).step_by(2) {
            let skip = random.below(3) >= kept;
            mi.each(x, y, 2, 2, |m| m.skip = skip);
        }
    }
    let mut lr = LrUnits::new(f, limits).unwrap();
    for units in &mut lr.planes {
        let (across, down) = (units.width, units.height);
        for (x, y) in (0..across).flat_map(|x| (0..down).map(move |y| (x, y))) {
            let unit = LrUnit {
                kind: random.below(3) as u8,
                wiener: [[3, -7, 15], [-2, 5, 30]],
                sgr_set: random.below(16) as u8,
                sgr_xqd: [-32, 31],
            };
            units.each(x, y, 1, 1, |u| *u = unit);
        }
    }
    Canvas {
        picture: Image::Words(picture),
        mi,
        cdef_idx,
        lr,
    }
}

/// `picture`, of 8 bits, held in bytes.
fn bytes(picture: &Picture) -> Picture<u8> {
    let Picture { width, height, .. } = *picture;
    let mut out = Picture::<u8>::of(width, height, 8, false, &Limits::default()).unwrap();
    for (out, plane) in out.planes.iter_mut().zip(&picture.planes) {
        out.data = plane.data.iter().map(|&s| s as u8).collect();
    }
    out
}

/// Each filter over the whole frame before the next.
fn in_turn(f: &FrameCtx<'_>, canvas: &Canvas, before: &Picture, limits: &Limits) -> Picture {
    let tools = &mut Tools::default();
    let mut deblocked = before.clone();
    loop_filter(f, &canvas.mi, &mut deblocked, 0..f.mi_rows, tools);
    let mut picture = deblocked.clone();
    let mut cdef = Cdef::new(f, limits).unwrap();
    for line in 0..f.mi_rows / 2 {
        cdef.line(f, &canvas.mi, &canvas.cdef_idx, &mut picture, line, tools);
    }
    if f.hdr.size.use_superres {
        deblocked = upscale(f, &deblocked, limits).unwrap();
        picture = upscale(f, &picture, limits).unwrap();
    }
    let mut restoration = Restoration::new(f, limits).unwrap();
    for number in 0..f.mi_rows.div_ceil(STEP) + 1 {
        restoration.keep(f, number, |plane, y, to| {
            to.copy_from_slice(deblocked.planes[plane].row(0, y, to.len()));
        });
        restoration.stripe(f, &canvas.lr, &mut picture, number, tools);
    }
    picture
}

#[test]
fn the_filters_in_steps_give_what_each_over_the_whole_frame_gives() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let limits = Limits::default();
    for case in 0..60 {
        let width = 16 + random.below(180) as u32;
        let height = 1 + random.below(260) as u32;
        let superres = case % 3 == 0;
        let change = |hdr: &mut pieria_headers::av1::FrameHeader| {
            let size = &mut hdr.size;
            (size.frame_width, size.frame_height) = (width, height);
            size.use_superres = superres;
            size.upscaled_width = if superres { width * 3 / 2 } else { width };
            size.mi_cols = 2 * ((width + 7) >> 3);
            size.mi_rows = 2 * ((height + 7) >> 3);
            hdr.loop_filter.loop_filter_level = [30, 40, 20, 25];
            hdr.cdef.cdef_bits = 3;
            hdr.cdef.cdef_y_pri_strength = [0, 1, 2, 3, 4, 0, 9, 15];
            hdr.cdef.cdef_y_sec_strength = [1, 0, 2, 4, 0, 0, 1, 4];
            hdr.cdef.cdef_uv_pri_strength = [2, 0, 0, 3, 4, 0, 9, 15];
            hdr.cdef.cdef_uv_sec_strength = [0, 4, 0, 1, 2, 0, 1, 4];
            hdr.loop_restoration.frame_restoration_type = [3, 3, if case % 4 == 0 { 0 } else { 3 }];
            hdr.loop_restoration.loop_restoration_size = [64, 32, 32];
        };
        test_frame_with(change, |f| {
            let mut seq = f.seq.clone();
            seq.enable_cdef = true;
            let f = FrameCtx { seq: &seq, ..*f };
            assert!(cdef_runs(&f));
            let mut canvas = canvas(&mut random, &f, &limits);
            let Image::Words(before) = canvas.picture.clone() else {
                unreachable!();
            };
            let want = in_turn(&f, &canvas, &before, &limits);
            // In 16 bits, and in bytes.
            for (before, want) in [
                (Image::Words(before.clone()), Image::Words(want.clone())),
                (Image::Bytes(bytes(&before)), Image::Bytes(bytes(&want))),
            ] {
                canvas.picture = before;
                post_filter(&f, &mut canvas, &limits, &mut Tools::default()).unwrap();
                assert_eq!(canvas.picture, want, "{width} x {height}, case {case}");
            }
        });
    }
}
