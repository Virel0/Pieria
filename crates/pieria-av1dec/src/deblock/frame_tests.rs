//! The loop filter over a frame of blocks and transform blocks of many shapes, whose edges are
//! filtered eight places at a time, against the edge loop filter process (7.14.2) for four
//! places at a time, in the order the specification takes them.

use pieria_core::Limits;

use super::*;
use crate::consts::{block_height, block_width, subsampled_size, tx_height, tx_width};
use crate::craft::{Rng, test_frame_with};

/// A size whose width and height, as `width` and `height` give them, are `w` and `h`.
fn sized(
    width: fn(usize) -> usize,
    height: fn(usize) -> usize,
    count: usize,
    [w, h]: [usize; 2],
) -> usize {
    let found = (0..count).find(|&size| [width(size), height(size)] == [w, h]);
    found.unwrap()
}

/// A transform size for `w` by `h` samples: often theirs, or less either way.
fn transform(rng: &mut Rng, size: [usize; 2]) -> u8 {
    loop {
        let [w, h] = size.map(|n| (n >> [0, 0, 1, 2][rng.below(4) as usize]).max(4));
        if w <= 4 * h && h <= 4 * w {
            return sized(tx_width, tx_height, 19, [w, h]) as u8;
        }
    }
}

/// Fills the frame's grid, a 64x64 after another, with blocks of every size up to that.
fn blocks(rng: &mut Rng, f: &FrameCtx<'_>, limits: &Limits) -> Grid<Mi> {
    let mut mi: Grid<Mi> = Grid::new(f.mi_cols + 32, f.mi_rows + 32, limits).unwrap();
    for (row, col) in (0..f.mi_rows)
        .step_by(16)
        .flat_map(|row| (0..f.mi_cols).step_by(16).map(move |col| (row, col)))
    {
        // Blocks of one size in the 64x64, in 4x4 blocks.
        let [w, h] = loop {
            let [w, h] = [1usize << rng.below(5), 1 << rng.below(5)];
            if w <= 4 * h && h <= 4 * w {
                break [w, h];
            }
        };
        let size = sized(block_width, block_height, 22, [w * 4, h * 4]) as u8;
        for (y, x) in (0..16)
            .step_by(h)
            .flat_map(|y| (0..16).step_by(w).map(move |x| (y, x)))
        {
            let luma = transform(rng, [w * 4, h * 4]);
            let chroma = transform(rng, [w * 2, h * 2].map(|n| n.max(4)));
            let levels = std::array::from_fn(|_| (rng.below(3) * rng.below(32)) as u8);
            let (skip, inter) = (rng.below(2) == 0, rng.below(3) > 0);
            mi.each(col + x, row + y, w, h, |m| {
                m.size = size;
                m.lf_tx = [luma, chroma, chroma];
                (m.levels, m.written) = (levels, true);
                (m.skip, m.is_inter) = (skip, inter);
                m.ref_frame = [i8::from(inter), -1];
            });
        }
    }
    mi
}

/// The edge loop filter process for the four places at luma sample (`x`, `y`): the size of the
/// filter and its level, if the edge there is filtered.
fn edge_at(
    f: &FrameCtx<'_>,
    mi: &Grid<Mi>,
    [plane, pass]: [usize; 2],
    [x, y]: [usize; 2],
) -> Option<(usize, usize)> {
    let (sub_x, sub_y) = f.sub(plane);
    let size = &f.hdr.size;
    if x >= size.frame_width as usize || y >= size.frame_height as usize || [x, y][pass] == 0 {
        return None;
    }
    let (row, col) = (y >> 2 | sub_y, x >> 2 | sub_x);
    let before = [
        (row, col.wrapping_sub(1 << sub_x)),
        (row.wrapping_sub(1 << sub_y), col),
    ];
    let (row_before, col_before) = before[pass];
    // `LoopfilterTxSizes`, held at the first luma block of each one of chroma's.
    let tx = |row: usize, col: usize| {
        let of = mi.get(col >> sub_x << sub_x, row >> sub_y << sub_y);
        usize::from(of.lf_tx[plane])
    };
    let length = |tx: usize| [tx_width(tx), tx_height(tx)][pass];
    let place = [x >> sub_x, y >> sub_y][pass];
    let (here, last) = (mi.get(col, row), mi.get(col_before, row_before));
    let block = subsampled_size(usize::from(here.size), sub_x, sub_y);
    let of_block = [block_width(block), block_height(block)][pass];
    let is_block_edge = place.is_multiple_of(of_block);
    let is_tx_edge = place.is_multiple_of(length(tx(row, col)));
    let is_intra = here.ref_frame[0] <= refs::INTRA;
    if !is_tx_edge || !(is_block_edge || !here.skip || is_intra) {
        return None;
    }
    let base = length(tx(row, col)).min(length(tx(row_before, col_before)));
    let i = if plane == 0 { pass } else { plane + 1 };
    let levels = [here.levels[i], last.levels[i]];
    let level = levels.into_iter().find(|&level| level != 0)?;
    let most = if plane == 0 { 16 } else { 8 };
    Some((base.min(most), usize::from(level)))
}

/// The loop filter process over the frame, a plane and a direction after another.
fn listed(f: &FrameCtx<'_>, mi: &Grid<Mi>, picture: &mut Picture) {
    for (plane, to) in picture.planes.iter_mut().enumerate() {
        let (sub_x, sub_y) = f.sub(plane);
        let stride = to.width;
        for pass in 0..2 {
            for (y, x) in (0..f.mi_rows * 4)
                .step_by(4 << sub_y)
                .flat_map(|y| (0..f.mi_cols * 4).step_by(4 << sub_x).map(move |x| (y, x)))
            {
                let Some((size, lvl)) = edge_at(f, mi, [plane, pass], [x, y]) else {
                    continue;
                };
                let strength = f.filter_strength(lvl as i32);
                for i in 0..4 {
                    let (x, y) = ((x >> sub_x) + i * pass, (y >> sub_y) + i * (1 - pass));
                    let mut a = Across {
                        data: &mut to.data,
                        at: y * stride + x,
                        step: [1, stride][pass],
                    };
                    filter_samples(&mut a, &strength, size, plane > 0, f.bit_depth);
                }
            }
        }
    }
}

#[test]
fn a_frame_of_many_blocks_is_filtered_as_the_specification_lists() {
    let (mut rng, limits) = (Rng::new(5), Limits::default());
    for case in 0..40 {
        let [width, height] = [(); 2].map(|()| 8 + rng.below(200) as u32);
        let change = |hdr: &mut pieria_headers::av1::FrameHeader| {
            let size = &mut hdr.size;
            (size.frame_width, size.frame_height) = (width, height);
            size.upscaled_width = width;
            size.mi_cols = 2 * ((width + 7) >> 3);
            size.mi_rows = 2 * ((height + 7) >> 3);
            hdr.loop_filter.loop_filter_level = [30, 40, 20, 25];
            hdr.loop_filter.loop_filter_sharpness = [0, 0, 3, 6][case % 4];
        };
        test_frame_with(change, |f| {
            let mi = blocks(&mut rng, f, &limits);
            let [w, h] = [width as usize, height as usize];
            let mut want = Picture::new(w, h, f.bit_depth, false, &limits).unwrap();
            // Smooth, so that the wide filters are used too, with a little noise; or flat but
            // for a sample now and then, which the widest filter changes even where no other
            // difference is.
            let noise = [0, 3, 5, 20][rng.below(4) as usize];
            for plane in &mut want.planes {
                let across = plane.width;
                for (i, s) in plane.data.iter_mut().enumerate() {
                    let slope = (i % across + 8) / 16 + (i / across + 8) / 16;
                    *s = 90 + slope as u16;
                    *s += match noise {
                        0 => u16::from(rng.one_in(30)),
                        _ => rng.below(noise) as u16,
                    };
                }
            }
            let mut got = want.clone();
            let mut bytes = Picture::<u8>::of(w, h, 8, false, &limits).unwrap();
            for (to, plane) in bytes.planes.iter_mut().zip(&want.planes) {
                to.data = plane.data.iter().map(|&s| s as u8).collect();
            }
            listed(f, &mi, &mut want);
            for rows in (0..f.mi_rows).step_by(16) {
                let rows = rows..(rows + 16).min(f.mi_rows);
                loop_filter(f, &mi, &mut got, rows.clone(), &mut Tools::default());
                loop_filter(f, &mi, &mut bytes, rows, &mut Tools::default());
            }
            for (plane, want) in want.planes.iter().enumerate() {
                let bytes = bytes.planes[plane].data.iter().map(|&s| u16::from(s));
                assert!(got.planes[plane] == *want, "case {case}, plane {plane}");
                assert!(bytes.eq(want.data.iter().copied()), "case {case}, bytes");
            }
        });
    }
}
