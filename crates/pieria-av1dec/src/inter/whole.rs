//! Blocks predicted from one reference at whole samples: copied, as no filter changes them.

use super::{Geometry, InterCall, SCALE_SUBPEL_BITS, Scaled, Warp};
use crate::consts::imode;
use crate::frame::Mi;
use crate::painter::Painter;
use crate::picture::{Either, Picture};
use crate::plane::{Lines, Sample};
use crate::tape::Plan;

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

impl Painter<'_> {
    /// Copies the block `call` describes from the first reference of `cand`, if its prediction
    /// is the samples there as they are and nothing else goes into it. Says whether it is.
    pub(super) fn copy_whole(
        &mut self,
        b: &Plan,
        warp: Option<Warp>,
        call: &InterCall,
        cand: &Mi,
    ) -> bool {
        let (reference, mv) = (cand.ref_frame[0], cand.mv[0]);
        let global = usize::from(b.y_mode) == imode::GLOBALMV && self.f.gm_type(reference) > 1;
        let parts = (mv[0] | mv[1]) & 7 != 0;
        if parts || global || warp.is_some() || b.use_intrabc {
            return false;
        }
        let Some(from) = self.f.reference(reference) else {
            return false;
        };
        let size = from.size();
        let sub = self.f.sub(call.plane);
        let g = Geometry::of(call, sub, size);
        let start = self.f.scale_mv(call.plane, size, call.x, call.y, mv);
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
        let from = from.picture.first(start.reach(&g) << sub.1);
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
}

#[cfg(test)]
mod tests;
