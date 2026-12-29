//! Blocks predicted from one reference at whole samples: copied, as no filter changes them.

use super::{Geometry, InterCall, SCALE_SUBPEL_BITS, Scaled, Warp};
use crate::consts::imode;
use crate::frame::Mi;
use crate::painter::Painter;
use crate::picture::{Either, ImageView, Picture};
use crate::plane::{Lines, Sample};
use crate::simd::ahead;
use crate::tape::Plan;
use crate::util::at;

/// The samples of a block a prediction takes as they are: one from a reference of the frame's
/// own size, at whole samples, all of them in the reference.
fn whole<'a, T: Sample>(
    reference: Lines<'a, T>,
    g: &Geometry,
    at: &Scaled,
) -> Option<impl Iterator<Item = &'a [T]>> {
    let unscaled = (at.step_x, at.step_y) == (1 << SCALE_SUBPEL_BITS, 1 << SCALE_SUBPEL_BITS);
    // The filters take sixteenths of a sample.
    if !unscaled || ((at.start_x | at.start_y) >> 6) & 15 != 0 {
        return None;
    }
    let [x, y] = [at.start_x, at.start_y].map(|start| usize::try_from(start >> SCALE_SUBPEL_BITS));
    let (x, y) = (x.ok()?, y.ok()?);
    let within = x + g.w <= (g.last_x + 1).min(reference.width)
        && y + g.h <= (g.last_y + 1).min(reference.height);
    let from = reference.data.get(y * reference.width + x..)?;
    if within {
        // The first row is read at once.
        ahead::rows(from, [reference.width, g.w], reference.width, g.h - 1);
    }
    within.then(|| from.chunks(reference.width))
}

/// Copies the first samples of `from` to `to`, a row of a block.
#[inline(always)]
fn copy_row<T: Copy>(to: &mut [T], from: &[T]) {
    macro_rules! of {
        ($($w:literal),*) => {
            match to.len() {
                $($w => {
                    if let (Some(to), Some(from)) = (to.first_chunk_mut::<$w>(), from.first_chunk()) {
                        *to = *from;
                    }
                })*
                _ => to.iter_mut().zip(from).for_each(|(to, &s)| *to = s),
            }
        };
    }
    of!(4, 8, 16, 32, 64);
}

/// Writes to `to`, a row of a block, the mean of the rows `first` and `second`, halves rounded
/// up. A compound's two predictions at whole samples are those samples times 16, less the
/// bias; their mean, the bias given back and the 16 rounded off, is this.
#[inline(always)]
fn mean_row<T: Sample>(to: &mut [T], first: &[T], second: &[T]) {
    /// `N` samples at once.
    #[inline(always)]
    fn of<T: Sample, const N: usize>(to: &mut [T], first: &[T], second: &[T]) {
        let rows = first
            .as_chunks::<N>()
            .0
            .iter()
            .zip(second.as_chunks::<N>().0);
        for (to, (first, second)) in to.as_chunks_mut::<N>().0.iter_mut().zip(rows) {
            // All of them worked out before any is written, as `N` lanes.
            *to = std::array::from_fn(|i| {
                let [a, b] = [first, second].map(|row| Into::<u32>::into(crate::util::at(row, i)));
                T::new(((a + b + 1) >> 1) as i32)
            });
        }
    }
    match to.len() {
        len if len % 16 == 0 => of::<T, 16>(to, first, second),
        len if len % 8 == 0 => of::<T, 8>(to, first, second),
        len if len % 4 == 0 => of::<T, 4>(to, first, second),
        _ => of::<T, 1>(to, first, second),
    }
}

/// A block's rows in the reference frame of one list, and all it took to find them.
struct Taken<'a> {
    from: ImageView<'a>,
    g: Geometry,
    start: Scaled,
}

impl<'a> Painter<'a> {
    /// Where the block `call` describes is predicted from in the reference of list `list` of
    /// `cand`, if a warp or an intra block copy can't change the prediction.
    fn taken(
        &self,
        b: &Plan,
        warp: Option<Warp>,
        call: &InterCall,
        (cand, list): (&Mi, usize),
    ) -> Option<Taken<'a>> {
        let (reference, mv) = (at(&cand.ref_frame, list), at(&cand.mv, list));
        let global = matches!(
            usize::from(b.y_mode),
            imode::GLOBALMV | imode::GLOBAL_GLOBALMV
        ) && self.f.gm_type(reference) > 1;
        let parts = (mv[0] | mv[1]) & 7 != 0;
        if parts || global || warp.is_some() || b.use_intrabc {
            return None;
        }
        let from = self.f.reference(reference)?;
        let size = from.size();
        let sub = self.f.sub(call.plane);
        let g = Geometry::of(call, sub, size);
        let start = self.f.scale_mv(call.plane, size, call.x, call.y, mv);
        let from = from.picture.first(start.reach(&g) << sub.1);
        Some(Taken { from, g, start })
    }

    /// Copies the block `call` describes from the first reference of `cand`, if its prediction
    /// is the samples there as they are and nothing else goes into it. Says whether it is.
    pub(super) fn copy_whole(
        &mut self,
        b: &Plan,
        warp: Option<Warp>,
        call: &InterCall,
        cand: &Mi,
    ) -> bool {
        let Some(Taken { from, g, start }) = self.taken(b, warp, call, (cand, 0)) else {
            return false;
        };
        fn copy<'a, T: Sample>(
            to: &mut Picture<T>,
            call: &InterCall,
            from: Option<impl Iterator<Item = &'a [T]>>,
        ) -> bool {
            let Some(from) = from else {
                return false;
            };
            to.block(call)
                .zip(from)
                .for_each(|(to, from)| copy_row(to, from));
            true
        }
        match (&mut *self.picture, from) {
            (Either::Bytes(to), Either::Bytes(from)) => {
                let from = from.planes.get(call.plane);
                copy(to, call, from.and_then(|&from| whole(from, &g, &start)))
            }
            (Either::Words(to), Either::Words(from)) => {
                let from = from.planes.get(call.plane);
                copy(to, call, from.and_then(|&from| whole(from, &g, &start)))
            }
            _ => false,
        }
    }

    /// Writes the block `call` describes as the mean of the samples its two references have
    /// there, if both of a compound's predictions are those samples as they are; the two
    /// weigh the same. Says whether it did.
    pub(super) fn mean_whole(
        &mut self,
        b: &Plan,
        warp: Option<Warp>,
        call: &InterCall,
        cand: &Mi,
    ) -> bool {
        let Some(first) = self.taken(b, warp, call, (cand, 0)) else {
            return false;
        };
        let Some(second) = self.taken(b, warp, call, (cand, 1)) else {
            return false;
        };
        fn mean<'a, T: Sample>(
            to: &mut Picture<T>,
            call: &InterCall,
            from: [Option<(&Lines<'a, T>, &Taken<'_>)>; 2],
        ) -> bool {
            let [Some(first), Some(second)] = from
                .map(|from| from.and_then(|(&plane, taken)| whole(plane, &taken.g, &taken.start)))
            else {
                return false;
            };
            let rows = to.block(call).zip(first.zip(second));
            rows.for_each(|(to, (first, second))| mean_row(to, first, second));
            true
        }
        match (&mut *self.picture, &first.from, &second.from) {
            (Either::Bytes(to), Either::Bytes(a), Either::Bytes(b)) => {
                let planes = [(a, &first), (b, &second)];
                let from = planes.map(|(p, taken)| p.planes.get(call.plane).map(|p| (p, taken)));
                mean(to, call, from)
            }
            (Either::Words(to), Either::Words(a), Either::Words(b)) => {
                let planes = [(a, &first), (b, &second)];
                let from = planes.map(|(p, taken)| p.planes.get(call.plane).map(|p| (p, taken)));
                mean(to, call, from)
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
