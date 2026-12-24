//! The restoration of whole planes against the specification's listing, a stripe after
//! another in place, on random samples and units.

use pieria_core::Limits;

use super::*;
use crate::craft::test_frame_with;

/// Pseudorandom numbers, the same on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn unit(&mut self) -> LrUnit {
        let mut within =
            |low: i64, high: i64| (low + self.below((high - low + 1) as u64) as i64) as i8;
        LrUnit {
            kind: within(0, 2) as u8,
            wiener: [(); 2].map(|()| [within(-5, 10), within(-23, 8), within(-17, 46)]),
            sgr_set: within(0, 15) as u8,
            sgr_xqd: [within(-96, 31), within(-32, 95)],
        }
    }

    fn plane(&mut self, w: usize, h: usize, depth: u32) -> Plane {
        let mut plane = Plane::new(w, h, 0, &Limits::default()).unwrap();
        // Whole rows of extremes now and then, else noise about a level.
        for y in 0..h {
            let (level, spread) = (self.below(1 << depth), self.below(1 << depth) + 1);
            for s in plane.row_mut(0, y, w) {
                *s = (level + self.below(spread)).min((1 << depth) - 1) as u16;
            }
        }
        plane
    }
}

/// Restores a frame of `width` by `height` in place and by the listing, its units random.
fn both_ways(random: &mut Random, [width, height]: [usize; 2], depth: u32, size: u16) {
    let change = |hdr: &mut pieria_headers::av1::FrameHeader| {
        (hdr.size.frame_width, hdr.size.upscaled_width) = (width as u32, width as u32);
        hdr.size.frame_height = height as u32;
        (hdr.size.mi_cols, hdr.size.mi_rows) = (
            2 * ((width as u32 + 7) >> 3),
            2 * ((height as u32 + 7) >> 3),
        );
        hdr.loop_restoration.frame_restoration_type = [3; 3];
        hdr.loop_restoration.loop_restoration_size = [size, size / 2, size / 2];
    };
    test_frame_with(change, |f| {
        let limits = Limits::default();
        let mut f = *f;
        f.bit_depth = depth;
        let mut units = LrUnits::new(&f, &limits).unwrap();
        let mut cdef = Picture::new(width, height, depth, false, &limits).unwrap();
        let mut deblocked = cdef.clone();
        for plane in 0..3 {
            let grid = &mut units.planes[plane];
            let (across, down) = (grid.width, grid.height);
            for (x, y) in (0..across).flat_map(|x| (0..down).map(move |y| (x, y))) {
                let unit = random.unit();
                grid.each(x, y, 1, 1, |u| *u = unit);
            }
            let (w, h) = (cdef.planes[plane].width, cdef.planes[plane].height);
            cdef.planes[plane] = random.plane(w, h, depth);
            deblocked.planes[plane] = random.plane(w, h, depth);
        }
        let mut out = cdef.clone();
        let mut restoration = Restoration::new(&f, &limits).unwrap();
        for number in 0..height.div_ceil(64) + 1 {
            restoration.keep(&f, number, |plane, y, to| {
                to.copy_from_slice(deblocked.planes[plane].row(0, y, to.len()));
            });
            restoration.stripe(&f, &units, &mut out, number, &mut Tools::default());
        }
        for plane in 0..3 {
            let want = listed(&f, &units, [&cdef, &deblocked], plane);
            assert_eq!(out.planes[plane], want, "plane {plane}, {width} x {height}");
        }
    });
}

/// Plane `plane` restored by the listing, 4 by 2 samples at a time.
fn listed(f: &FrameCtx<'_>, units: &LrUnits, frames: [&Picture; 2], plane: usize) -> Plane {
    let [cdef, deblocked] = frames.map(|p| &p.planes[plane]);
    let (_, sub_y) = f.sub(plane);
    let [plane_w, plane_h] = f.upscaled_plane_size(plane);
    let [unit_cols, unit_rows] = f.restoration_units(plane);
    let size = f.restoration_size(plane);
    let mut out = cdef.clone();
    let mut work = Work::default();
    for y in (0..plane_h).step_by(2) {
        let luma_y = (y << sub_y) + 8;
        let stripe = (luma_y / 64) as i32;
        let stripe_start = (-8 + stripe * 64) >> sub_y;
        for x in (0..plane_w).step_by(4) {
            let src = Source {
                cdef,
                deblocked,
                end_x: plane_w as i32 - 1,
                end_y: plane_h as i32 - 1,
                stripe_start,
                stripe_end: stripe_start + (64 >> sub_y) - 1,
            };
            let area = Area {
                x,
                y,
                w: 4.min(plane_w - x),
                h: 2.min(plane_h - y),
            };
            let row = (unit_rows - 1).min((luma_y >> sub_y) / size);
            let unit = units.planes[plane].get((unit_cols - 1).min(x / size), row);
            match unit.kind {
                WIENER => wiener(&src, &unit, area, f.bit_depth, &mut out, &mut work),
                SGRPROJ => self_guided(&src, &unit, area, f.bit_depth, &mut out, &mut work),
                _ => {}
            }
        }
    }
    out
}

#[test]
fn a_frame_restored_in_place_is_the_one_the_specification_lists() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    // Frames that end inside a stripe, at its end, and a row or two past it; and units of
    // each size, the last of a row wider than the others.
    let sizes = [
        [8, 8],
        [70, 57],
        [130, 56],
        [101, 58],
        [166, 121],
        [200, 131],
        [34, 64],
    ];
    for size in sizes {
        for depth in [8, 10] {
            both_ways(&mut random, size, depth, 64);
        }
    }
    both_ways(&mut random, [300, 150], 8, 128);
    both_ways(&mut random, [421, 70], 10, 256);
}
