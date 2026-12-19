//! CDEF on several threads. A block is filtered from the deblocked frame alone and written
//! to the frame after CDEF, so blocks may be filtered in any order ([`super::apply`] goes through them one by one): each plane of the result
//! is split into bands of rows a superblock tall, each borrowed by one thread, which filters
//! the blocks in it. A plane whose strengths are all zero is left as it is, since such a
//! filter gives the sample back.

use std::sync::Mutex;

use super::inside::filter_inside;
use super::{At, Block, Cdef, Choices, chroma_strengths, direction, filter_with};
use super::{luma_strengths, skipped};
use crate::deblock::Area;
use crate::frame::{Grid, SB4};
use crate::parallel;
use crate::plane::{Plane, Samples};

/// The CDEF process (7.15) on the deblocked `planes` (`CurrFrame`), giving `CdefFrame`, on
/// up to `threads` threads: [`apply`]'s frame. None if a thread stopped part of the way.
pub(crate) fn apply_on(
    planes: &[Plane; 3],
    grid: &Grid,
    area: Area,
    (cdef, choices): (&Cdef, &Choices),
    threads: usize,
) -> Option<[Plane; 3]> {
    let sets = 1usize << cdef.bits;
    let idle = |s: &[super::Strength; 8]| s.iter().take(sets).all(|&s| s == (0, 0));
    let mut out = planes.clone();
    let mut jobs = Vec::new();
    for (plane, p) in out.iter_mut().enumerate() {
        if idle(if plane == 0 { &cdef.y } else { &cdef.uv }) {
            continue;
        }
        let tall = 64 >> plane.min(1);
        for (n, band) in p.bands_mut(tall, tall).into_iter().enumerate() {
            jobs.push(Mutex::new(Some((plane, n * SB4, band))));
        }
    }
    let [luma, ..] = planes;
    let filtered = parallel::map(jobs.len(), threads, |i| {
        let job = jobs.get(i).and_then(|job| job.lock().ok()?.take());
        let Some((plane, first, mut band)) = job else {
            return false;
        };
        let Some(input) = planes.get(plane) else {
            return false;
        };
        for r in (first..(first + SB4).min(area.mi_rows)).step_by(2) {
            for c in (0..area.mi_cols).step_by(2) {
                let Ok(idx) = usize::try_from(choices.at(r, c)) else {
                    continue;
                };
                if skipped(grid, r, c) {
                    continue;
                }
                let Block { dir, var } = direction(luma, c * 4, r * 4, area.bit_depth);
                let f = if plane == 0 {
                    let y = cdef.y.get(idx).copied().unwrap_or((0, 0));
                    luma_strengths(y, dir, var, cdef.damping, area.bit_depth)
                } else {
                    let uv = cdef.uv.get(idx).copied().unwrap_or((0, 0));
                    chroma_strengths(uv, dir, cdef.damping, area.bit_depth)
                };
                let b = At { r, c, area };
                if !filter_inside(input, &mut band, plane, b, f) {
                    filter_with(input, plane, b, f, |x, y, v| band.set(x, y, v as u16));
                }
            }
        }
        true
    });
    drop(jobs);
    filtered.iter().all(|&done| done).then_some(out)
}

#[cfg(test)]
mod tests;
