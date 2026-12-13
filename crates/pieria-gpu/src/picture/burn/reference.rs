//! The composite shader's maths done again on the CPU in 64-bit floats, straight from the
//! bitmaps rather than from the atlas and tile lists: what the tests compare the GPU's pictures
//! with, sample by sample.

use super::super::reference::{pack, unpack};
use super::super::{Layout, Transfer};
use super::hdr::{self, Target};
use super::{Bitmap, Coding, coded_as, rows};

/// What the bitmaps add to one luma sample's luma, Cb and Cr, and how much of what was there
/// they let through.
#[derive(Clone, Copy)]
struct Covered {
    added: [f64; 3],
    through: f64,
}

/// `picture` (NV12 or P010 of `layout`) with `bitmaps` laid over it in order, their colours
/// turned into Y'CbCr as `coding` says.
pub(crate) fn composite(
    layout: &Layout,
    coding: Coding,
    picture: &[u8],
    bitmaps: &[Bitmap],
) -> Vec<u8> {
    composite_onto(layout, coding, None, picture, bitmaps)
}

/// As [`composite`], onto pictures whose transfer is `hdr` where they are HDR: each colour
/// taken out of its alpha, placed at BT.2408's reference white ([`hdr::signal`], after the
/// script's coding as [`hdr::adjustment`] carries it over), coded with BT.2020's matrix in the
/// output's range and put back under its alpha, so it is laid over the picture's signal.
pub(crate) fn composite_onto(
    layout: &Layout,
    coding: Coding,
    hdr: Option<Transfer>,
    picture: &[u8],
    bitmaps: &[Bitmap],
) -> Vec<u8> {
    let covered = cover(layout, Target { coding, hdr }, bitmaps);
    let [w, h] = layout.size.map(|s| s as usize);
    let mut planes = unpack(layout, picture);
    let max = f64::from((1u32 << layout.bit_depth) - 1);
    let code = |v: f64| (v + 0.5).floor().clamp(0.0, max) as u16;
    for (luma, c) in planes[0].iter_mut().zip(&covered) {
        if c.through < 1.0 {
            *luma = code(c.added[0] + c.through * f64::from(*luma));
        }
    }
    let [cw, ch] = layout.chroma_size().map(|s| s as usize);
    for by in 0..ch {
        for bx in 0..cw {
            // The block's luma samples inside the picture.
            let block: Vec<Covered> = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .into_iter()
                .map(|(dx, dy)| (bx * 2 + dx, by * 2 + dy))
                .filter(|&(x, y)| x < w && y < h)
                .map(|(x, y)| covered[y * w + x])
                .collect();
            if block.iter().all(|c| c.through == 1.0) {
                continue;
            }
            let inside = block.len() as f64;
            let kept: f64 = block.iter().map(|c| c.through).sum();
            for plane in [1, 2] {
                let added: f64 = block.iter().map(|c| c.added[plane]).sum();
                let old = &mut planes[plane][by * cw + bx];
                *old = code((added + kept * f64::from(*old)) / inside);
            }
        }
    }
    pack(layout, &planes)
}

/// What `bitmaps` do to each luma sample of a picture of `layout`, row by row.
fn cover(layout: &Layout, target: Target, bitmaps: &[Bitmap]) -> Vec<Covered> {
    let [w, h] = layout.size.map(|s| s as usize);
    let rows = rows(layout, coded_as(layout, target));
    let adjust = hdr::adjustment(layout, target.coding);
    let blank = Covered {
        added: [0.0; 3],
        through: 1.0,
    };
    let mut covered = vec![blank; w * h];
    for bitmap in bitmaps {
        let (bw, bh) = (bitmap.width as usize, bitmap.height as usize);
        if bitmap.pixels.len() != bw * bh * 4 || bitmap.alpha == 0 {
            continue;
        }
        let opacity = f64::from(bitmap.alpha) / 255.0;
        for (n, p) in bitmap.pixels.chunks(4).enumerate() {
            let x = i64::from(bitmap.x) + (n % bw) as i64;
            let y = i64::from(bitmap.y) + (n / bw) as i64;
            let mut c = [p[0], p[1], p[2], p[3]].map(|v| f64::from(v) / 255.0 * opacity);
            if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 || c[3] == 0.0 {
                continue;
            }
            if let Some(transfer) = target.hdr {
                let straight = [0, 1, 2].map(|i| (f64::from(p[i]) / f64::from(p[3])).min(1.0));
                let sdr = adjust
                    .map(|r| r[0] * straight[0] + r[1] * straight[1] + r[2] * straight[2] + r[3]);
                let e = hdr::signal(transfer, sdr);
                c = [e[0] * c[3], e[1] * c[3], e[2] * c[3], c[3]];
            }
            let sample = &mut covered[y as usize * w + x as usize];
            for (added, r) in sample.added.iter_mut().zip(&rows) {
                let source = r[0] * c[0] + r[1] * c[1] + r[2] * c[2] + c[3] * r[3];
                *added = source + (1.0 - c[3]) * *added;
            }
            sample.through *= 1.0 - c[3];
        }
    }
    covered
}
