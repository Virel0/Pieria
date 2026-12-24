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
use crate::plane::{Band, Plane, Samples};

/// The CDEF process (7.15) on the deblocked `planes` (`CurrFrame`), giving `CdefFrame`, on
/// up to `threads` threads: [`apply`]'s frame. None if a thread stopped part of the way.
#[cfg(test)]
pub(crate) fn apply_on(
    planes: &[Plane; 3],
    grid: &Grid,
    area: Area,
    with: (&Cdef, &Choices),
    threads: usize,
) -> Option<[Plane; 3]> {
    let mut out = planes.clone();
    filter_on(&mut out, planes.clone(), grid, area, with, threads)?;
    Some(out)
}

/// [`apply`]'s frame in place of the deblocked `planes`, on up to `threads` threads, made
/// in `room`: three planes of the same sizes, whose samples may be anything. Gives back the
/// planes no longer in use, as room for a later frame; none if a thread stopped part of the
/// way, `planes` then being as they were.
pub(crate) fn filter_on(
    planes: &mut [Plane; 3],
    mut room: [Plane; 3],
    grid: &Grid,
    area: Area,
    (cdef, choices): (&Cdef, &Choices),
    threads: usize,
) -> Option<[Plane; 3]> {
    let sets = 1usize << cdef.bits;
    let idle = |plane: usize| {
        let s = if plane == 0 { &cdef.y } else { &cdef.uv };
        s.iter().take(sets).all(|&s| s == (0, 0))
    };
    let mut jobs = Vec::new();
    for (plane, p) in room.iter_mut().enumerate() {
        if idle(plane) {
            continue;
        }
        let tall = 64 >> plane.min(1);
        for (n, band) in p.bands_mut(tall, tall).into_iter().enumerate() {
            jobs.push(Mutex::new(Some((plane, n * SB4, band))));
        }
    }
    let input = &*planes;
    let [luma, ..] = input;
    let filtered = parallel::map(jobs.len(), threads, |i| {
        let job = jobs.get(i).and_then(|job| job.lock().ok()?.take());
        let Some((plane, first, mut band)) = job else {
            return false;
        };
        let Some(input) = input.get(plane) else {
            return false;
        };
        // Each thread copies its band's rows in: a block left alone keeps them.
        band.copy_from(input);
        let with = (cdef, choices);
        filter_band((input, luma), &mut band, plane, first, grid, area, with);
        true
    });
    drop(jobs);
    if !filtered.iter().all(|&done| done) {
        return None;
    }
    // A plane whose strengths are all zero stays; the others are those just made.
    for (plane, (p, made)) in planes.iter_mut().zip(&mut room).enumerate() {
        if !idle(plane) {
            std::mem::swap(p, made);
        }
    }
    Some(room)
}

/// Filters the blocks of the superblock row at 4 × 4 block row `first` of `plane` from
/// `input`, the deblocked plane, into `band`, which holds the row's samples as they are in
/// `input`; the blocks' directions are those of `luma`, the deblocked luma plane. Either may
/// be a window that holds the row and two samples more above and below it, where the frame
/// has them.
pub(crate) fn filter_band(
    (input, luma): (&Plane, &Plane),
    band: &mut Band<'_>,
    plane: usize,
    first: usize,
    grid: &Grid,
    area: Area,
    (cdef, choices): (&Cdef, &Choices),
) {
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
            if !filter_inside(input, band, plane, b, f) {
                filter_with(input, plane, b, f, |x, y, v| band.set(x, y, v as u16));
            }
        }
    }
}

#[cfg(test)]
mod tests;
