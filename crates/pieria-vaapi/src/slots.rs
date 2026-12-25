//! Which surface each slot of the decoded picture buffer stands for, where decoded pictures are
//! lent to an encoder. A slot is decoded into again as soon as the stream allows, while an encoder
//! may still read the picture put out from it, so a slot whose surface is lent moves to a spare
//! one first: the surface the encoder reads is never written, and the decoder never waits for it.
//!
//! What keeps the decoder from running dry is that a picture is lent only while the spares would
//! still give every slot lent a surface to move to ([`Slots::lend`]); past that it is read out, as
//! without lending. The holders are counted by [`Arc`]: only the decoder makes new ones, so a
//! surface nobody else holds stays so until the decoder lends it.

use std::sync::Arc;

use pieria_core::Limits;

/// How much the surfaces beyond those a stream needs may take together, as so many times
/// [`Limits::max_allocation`]: 256 MiB by default, ten 3840x2160 surfaces of 10-bit samples.
const SPARE_ALLOCATIONS: u64 = 4;

/// How many of `wanted` surfaces beyond those a stream needs may be made for 4:2:0 pictures of
/// `extent` with `sample_bytes` a sample: none where one alone goes past
/// [`Limits::max_allocation`], and no more than [`SPARE_ALLOCATIONS`] allows together.
pub(crate) fn spares(
    limits: &Limits,
    (extent, sample_bytes): ([u32; 2], u64),
    wanted: usize,
) -> usize {
    let [width, height] = extent.map(|v| u64::from(v.next_multiple_of(16)));
    let bytes = (width * height * 3 / 2).saturating_mul(sample_bytes);
    if bytes == 0 || limits.allocation(bytes, 0).is_err() {
        return 0;
    }
    let most = limits.max_allocation.saturating_mul(SPARE_ALLOCATIONS) / bytes;
    usize::try_from(most).map_or(wanted, |most| most.min(wanted))
}

/// The surfaces: one for each slot, and spares.
pub(crate) struct Slots<T> {
    held: Vec<Arc<T>>,
    spare: Vec<Arc<T>>,
}

impl<T> Slots<T> {
    /// The first `count` of `surfaces` for the slots, the rest spare.
    pub(crate) fn new(mut surfaces: Vec<Arc<T>>, count: usize) -> Self {
        let spare = surfaces.split_off(count.min(surfaces.len()));
        Self {
            held: surfaces,
            spare,
        }
    }

    /// The surface `slot` stands for.
    pub(crate) fn get(&self, slot: usize) -> Option<&Arc<T>> {
        self.held.get(slot)
    }

    /// Every surface, the slots' first.
    pub(crate) fn all(&self) -> impl Iterator<Item = &Arc<T>> + Clone {
        self.held.iter().chain(&self.spare)
    }

    /// Readies `slot` to be written: where its surface is lent, moves it to a spare nobody
    /// holds. Whether the slot has a surface to write.
    pub(crate) fn renew(&mut self, slot: usize) -> bool {
        let Some(held) = self.held.get_mut(slot) else {
            return false;
        };
        if Arc::get_mut(held).is_some() {
            return true;
        }
        for spare in &mut self.spare {
            if Arc::get_mut(spare).is_some() {
                std::mem::swap(held, spare);
                return true;
            }
        }
        false
    }

    /// Another holder of `slot`'s surface, unless the spares would then no longer give every
    /// slot whose surface is lent one to move to.
    pub(crate) fn lend(&mut self, slot: usize) -> Option<Arc<T>> {
        let free = count(&mut self.spare, true);
        let lent = count(&mut self.held, false);
        let held = self.held.get_mut(slot)?;
        let more = usize::from(Arc::get_mut(held).is_some());
        (lent + more <= free).then(|| Arc::clone(held))
    }
}

/// How many of `surfaces` nobody else holds (`free`), or somebody does.
fn count<T>(surfaces: &mut [Arc<T>], free: bool) -> usize {
    surfaces
        .iter_mut()
        .filter_map(|s| (Arc::get_mut(s).is_some() == free).then_some(()))
        .count()
}

#[cfg(test)]
mod tests;
