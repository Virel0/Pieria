//! What a session does with decoded pictures: waiting for them, reading them out, lending them, and
//! copying one slot's surface into another's.

use std::sync::Arc;

use super::{Session, Surface};
use crate::error::DecodeError;
use crate::ffi::Status;
use crate::readback::Crop;
use crate::sys::{Display, ProcessSession};

fn synced(result: Result<(), Status>) -> Result<(), DecodeError> {
    result.map_err(|status| DecodeError::Va("vaSyncSurface", status))
}

/// A picture processed: its surface, how much of it is written, from the top left, and the surface
/// it's made from, if that is to be held.
pub(crate) type Processed = (Arc<Surface>, [u32; 2], Option<Arc<Surface>>);

impl Session {
    fn surface(&self, slot: usize) -> Result<&Arc<Surface>, DecodeError> {
        self.slots
            .get(slot)
            .ok_or(DecodeError::Internal("a slot past the surfaces"))
    }

    /// Readies `slot` to be written: gives it a surface nobody else holds, waited for if the
    /// last picture in it went on unwaited.
    pub(crate) fn renew(&mut self, slot: usize) -> Result<(), DecodeError> {
        if !self.slots.renew(slot) {
            return Err(DecodeError::Internal("no surface free to decode into"));
        }
        let surface = self.surface(slot)?;
        let id = surface.id();
        synced(surface.settle())?;
        if let Some(entry) = self.ids.get_mut(slot) {
            *entry = id;
        }
        Ok(())
    }

    /// Waits for every picture that went on unwaited.
    pub(crate) fn settle_all(&self) -> Result<(), DecodeError> {
        self.slots.all().try_for_each(|s| synced(s.settle()))
    }

    /// Notes that the picture in `slot` goes on without being waited for.
    pub(crate) fn leave_unwaited(&self, slot: usize) -> Result<(), DecodeError> {
        self.surface(slot)?.leave_unwaited();
        Ok(())
    }

    /// The surface of the picture in `slot`, lent and not waited for, while there are enough
    /// spare ones ([`crate::slots::Slots::lend`]).
    pub(crate) fn lend(&mut self, slot: usize) -> Option<Arc<Surface>> {
        let surface = self.slots.lend(slot)?;
        surface.leave_unwaited();
        Some(surface)
    }

    /// Processes the part `crop` names of the picture in `slot` with `to`, a session of this one's
    /// display. While there are spare surfaces for the slot to move on to, the picture's own is to
    /// be held until the one made was waited for; without, that was waited for here.
    pub(crate) fn process(
        &mut self,
        slot: usize,
        crop: &Crop,
        to: &mut ProcessSession,
    ) -> Result<Processed, DecodeError> {
        let lent = self.lend(slot);
        let source = lent.as_ref().map_or_else(|| self.surface(slot), Ok)?;
        let (surface, written) = to.run(source, crop)?;
        if lent.is_none() {
            synced(surface.wait())?;
        }
        Ok((surface, written, lent))
    }

    pub(crate) fn display(&self) -> &Arc<Display> {
        &self.display
    }

    /// Waits for the picture in `slot`, then copies the part `crop` names to `out`, as NV12 or
    /// P010 with no padding.
    pub(crate) fn read(
        &mut self,
        slot: usize,
        crop: &Crop,
        out: &mut Vec<u8>,
    ) -> Result<(), DecodeError> {
        let surface = self.surface(slot)?;
        let id = surface.id();
        synced(surface.wait())?;
        self.reader.read(id, crop, out)
    }

    /// Copies the picture in slot `from` into slot `to`, readied for it ([`Session::renew`]).
    pub(crate) fn copy(&mut self, from: usize, to: usize) -> Result<(), DecodeError> {
        let (source, target) = (self.surface(from)?, self.surface(to)?);
        synced(source.wait())?;
        synced(target.wait())?;
        let (source, target) = (source.id(), target.id());
        self.reader.copy(source, target)
    }
}
