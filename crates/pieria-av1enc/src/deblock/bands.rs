//! The deblocking filter on several threads. Within a pass an edge reads and changes samples
//! only along its own direction: a vertical edge its own rows, a horizontal edge its own
//! columns. So a plane is cut into bands of rows for the vertical edges and bands of columns
//! for the horizontal ones, each band filtered apart in a copy and put back, which gives the
//! samples [`apply`] gives.

use std::ops::Range;

use super::{Area, LoopFilter, apply, filter_part, level};
use crate::frame::{Grid, SB4};
use crate::parallel;
use crate::plane::Plane;

/// [`apply`] on up to `threads` threads.
pub(crate) fn apply_on(
    planes: &mut [Plane; 3],
    grid: &Grid,
    area: Area,
    lf: LoopFilter,
    threads: usize,
) {
    if threads <= 1 {
        return apply(planes, grid, area, lf);
    }
    if lf.level[0] == 0 && lf.level[1] == 0 {
        return;
    }
    for (plane, p) in planes.iter_mut().enumerate() {
        for pass in 0..2 {
            if level(lf, plane, pass) == 0 {
                continue;
            }
            let all = if pass == 0 {
                area.mi_rows
            } else {
                area.mi_cols
            };
            let bands = bands(all, threads);
            let source: &Plane = p;
            let filtered = parallel::map(bands.len(), threads, |i| {
                let band = bands.get(i).cloned().unwrap_or(0..0);
                let part = if pass == 0 {
                    (band, 0..area.mi_cols)
                } else {
                    (0..area.mi_rows, band)
                };
                let mut copy = cut(source, plane, &part);
                filter_part(&mut copy, plane, pass, grid, area, lf, part);
                copy
            });
            for band in &filtered {
                band.copy_into(p, 0);
            }
        }
    }
}

/// `0..all` 4 × 4 rows or columns in at most `threads` bands of whole superblocks.
fn bands(all: usize, threads: usize) -> Vec<Range<usize>> {
    let each = all.div_ceil(SB4).div_ceil(threads.max(1)).max(1) * SB4;
    (0..all)
        .step_by(each)
        .map(|from| from..(from + each).min(all))
        .collect()
}

/// A copy of the samples of `p`, a plane subsampled as `plane` is, at the 4 × 4 luma rows
/// and columns of `part`, to the plane's right and bottom edges where the part ends past them.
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
