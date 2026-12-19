//! The deblocking filter on several threads. Within a pass an edge reads and changes samples
//! only along its own direction: a vertical edge its own rows, a horizontal edge its own
//! columns, at most 7 samples each side of it. So each plane is split into bands of whole
//! rows, each borrowed by one thread, which filters the band's vertical edges and then the
//! horizontal edges inside it: those reach rows of the band alone, since the nearest lies 8
//! luma rows (4 chroma rows, reaching 3) from the band's first and last. The horizontal
//! edges along the bands' first rows, which reach into the band above, are filtered
//! afterwards on the calling thread; a band starts 8 luma rows below a superblock's first,
//! where only blocks of 8 × 8 have an edge, since along a superblock's first row every
//! block has one. Edges of one pass may be filtered in any order (7.14.1), so the
//! samples are those [`apply`] gives, with nothing copied.

use std::ops::Range;
use std::sync::Mutex;

use super::{Area, LoopFilter, apply, filter_part};
use crate::frame::{Grid, SB4};
use crate::parallel;
use crate::plane::Plane;

/// [`apply`] on up to `threads` threads. Gives whether every band was filtered: a band
/// whose thread stopped part of the way is not, and the planes are then of no use.
pub(crate) fn apply_on(
    planes: &mut [Plane; 3],
    grid: &Grid,
    area: Area,
    lf: LoopFilter,
    threads: usize,
) -> bool {
    if threads <= 1 {
        apply(planes, grid, area, lf);
        return true;
    }
    if lf.level[0] == 0 && lf.level[1] == 0 {
        return true;
    }
    let bands = bands(area.mi_rows, threads);
    let each = each(area.mi_rows, threads);
    let across = 0..area.mi_cols;
    let mut jobs = Vec::with_capacity(3 * bands.len());
    for (plane, p) in planes.iter_mut().enumerate() {
        let sub = usize::from(plane > 0);
        let sizes = (((each + BELOW) * 4) >> sub, (each * 4) >> sub);
        for (band, rows) in p.bands_mut(sizes.0, sizes.1).into_iter().zip(&bands) {
            jobs.push(Mutex::new(Some((plane, rows.clone(), band))));
        }
    }
    let filtered = parallel::map(jobs.len(), threads, |i| {
        let job = jobs.get(i).and_then(|job| job.lock().ok()?.take());
        let Some((plane, rows, mut band)) = job else {
            return false;
        };
        // The edge along the band's first row is left for later, but the frame's own top.
        let below = rows.start + (1 << usize::from(plane > 0));
        let inside = if rows.start == 0 { 0 } else { below }..rows.end;
        filter_part(&mut band, plane, 0, grid, area, lf, (rows, across.clone()));
        filter_part(
            &mut band,
            plane,
            1,
            grid,
            area,
            lf,
            (inside, across.clone()),
        );
        true
    });
    drop(jobs);
    for (plane, p) in planes.iter_mut().enumerate() {
        for rows in bands.iter().skip(1) {
            let first = rows.start..rows.start + 1;
            filter_part(p, plane, 1, grid, area, lf, (first, across.clone()));
        }
    }
    filtered.iter().all(|&done| done)
}

/// How far below a superblock's first row a band starts, in 4 × 4 rows: 8 luma rows, where
/// only the smallest blocks have an edge, so that little is left to filter afterwards.
const BELOW: usize = 2;

/// `0..all` 4 × 4 rows in at most `threads` bands of as many superblock rows each, every
/// band but the first starting [`BELOW`] a superblock's first row.
fn bands(all: usize, threads: usize) -> Vec<Range<usize>> {
    let each = each(all, threads);
    let starts = |k: usize| if k == 0 { 0 } else { k * each + BELOW };
    (0..all.div_ceil(each))
        .map(|k| starts(k).min(all)..starts(k + 1).min(all))
        .filter(|band| !band.is_empty())
        .collect()
}

/// How many 4 × 4 rows each of the bands of [`bands`] holds, but the first, which holds
/// [`BELOW`] more, and the last.
fn each(all: usize, threads: usize) -> usize {
    all.div_ceil(SB4).div_ceil(threads.max(1)).max(1) * SB4
}

/// A copy of the samples of `p`, a plane subsampled as `plane` is, at the 4 × 4 luma rows
/// and columns of `part`, to the plane's right and bottom edges where the part ends past them.
/// Nothing but its test uses it since bands are filtered in place.
#[cfg(test)]
fn cut(p: &Plane, plane: usize, (rows, cols): &(Range<usize>, Range<usize>)) -> Plane {
    let sub = usize::from(plane > 0);
    let (x0, y0) = ((cols.start * 4) >> sub, (rows.start * 4) >> sub);
    let (right, bottom) = p.end();
    let x1 = ((cols.end * 4) >> sub).min(right);
    let y1 = ((rows.end * 4) >> sub).min(bottom);
    let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    let mut copy = Plane::window(x0, y0, w, h);
    for y in y0..y0 + h {
        copy.row_mut(x0, y, w).copy_from_slice(p.row(x0, y, w));
    }
    copy
}

#[cfg(test)]
mod tests {
    use super::{Plane, cut};

    #[test]
    fn a_cut_ends_at_the_edges_of_a_plane_that_is_a_window() {
        // A window from column 8 and row 4, 24 samples wide and 12 rows: it ends at 32, 16.
        let mut window = Plane::window(8, 4, 24, 12);
        for y in 4..16 {
            for x in 8..32 {
                window.set(x, y, (x + 100 * y) as u16);
            }
        }
        // 4 × 4 columns 4 to 12 are samples 16 to 48, of which the window holds 16 to 32.
        let part = cut(&window, 0, &(1..8, 4..12));
        assert_eq!((part.width(), part.rows()), (16, 12));
        assert_eq!(part.end(), (32, 16));
        for y in 4..16 {
            for x in 16..32 {
                assert_eq!(part.at(x, y), (x + 100 * y) as i32);
            }
        }
    }
}
