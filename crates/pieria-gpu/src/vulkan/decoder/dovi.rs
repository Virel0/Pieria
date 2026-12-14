//! Dolby Vision profile 5 in a decoding session (the `dolby-vision-5` feature): each picture
//! put out is given its RPU's composer and conversion, from the tag of the units it came from,
//! and [`Dovi`]'s pass runs on it between the copy in and the picture shader.

use super::{FrontEnd, READBACKS, Session};
use crate::decode::DecodeError;
use crate::picture::dovi::{Reshaping, params};
use crate::vulkan::compute::dovi::Dovi;

/// A session's pass, made with its pipeline, and the parameters of the next picture put out.
#[derive(Default)]
pub(crate) struct DoviState {
    pass: Option<Dovi>,
    next: Option<Vec<u8>>,
}

impl DoviState {
    /// Destroys the pass.
    ///
    /// # Safety
    ///
    /// `device` is the session's, and nothing submitted uses the pass.
    pub(super) unsafe fn destroy(&mut self, device: &ash::Device) {
        if let Some(mut pass) = self.pass.take() {
            // SAFETY: as the caller promises.
            unsafe { pass.destroy(device) };
        }
    }
}

impl<'v, F: FrontEnd> super::Decoder<'v, F> {
    /// Asks `reshaping` for the composer and conversion of the picture from units tagged `tag`
    /// and gives them to the session for its next picture out. Refused where pictures aren't
    /// processed, as the pass runs only before the picture shader and the picture would come
    /// out as its base layer's IPT.
    pub(super) fn reshape(&mut self, tag: Option<u64>) -> Result<(), DecodeError> {
        let (Some(reshaping), Some(session)) =
            (self.reshaping.as_deref_mut(), self.session.as_mut())
        else {
            return Ok(());
        };
        let processing = session.processing.as_mut().ok_or_else(|| {
            DecodeError::Unsupported(
                "Dolby Vision profile 5 without processing the pictures".to_owned(),
            )
        })?;
        processing.dovi.next = Some(params(&reshaping.step(tag)?)?);
        Ok(())
    }

    /// Tells `reshaping` of the pictures the stream won't put out, whose RPUs it can let go.
    pub(super) fn forget_unshown(&mut self) {
        let unshown = self.stream.take_unshown(self.reshaping.is_some());
        if let Some(reshaping) = self.reshaping.as_deref_mut() {
            unshown.into_iter().for_each(|tag| reshaping.unshown(tag));
        }
    }

    /// Has `reshaping` give each picture's composer and conversion, which the pass before the
    /// picture shader applies; `None` turns it off. Pictures must be processed
    /// ([`super::Decoder::set_process`]) for it to run.
    pub(crate) fn set_reshaping(&mut self, reshaping: Option<Box<dyn Reshaping + 'v>>) {
        self.stream.take_unshown(reshaping.is_some());
        self.reshaping = reshaping;
    }
}

impl Session {
    /// Stages the next picture's parameters into parameter buffer `slot`, making the pass
    /// first if need be; whether there are any. No submission may be using buffer `slot`.
    pub(super) fn prepare_dovi(&mut self, slot: usize) -> Result<bool, DecodeError> {
        let device = self.device.clone();
        let memory = self.memory;
        let Some(processing) = self.processing.as_mut() else {
            return Ok(false);
        };
        let Some(next) = processing.dovi.next.take() else {
            return Ok(false);
        };
        if processing.dovi.pass.is_none() {
            let pipeline = processing
                .pipeline
                .as_ref()
                .ok_or(DecodeError::Internal("no pipeline"))?;
            processing.dovi.pass = Some(Dovi::new(&device, &memory, pipeline, READBACKS)?);
        }
        let pass = processing
            .dovi
            .pass
            .as_mut()
            .ok_or(DecodeError::Internal("no Dolby Vision pass"))?;
        // SAFETY: the caller promises no submission uses buffer `slot`.
        unsafe { pass.stage(slot, &next)? };
        Ok(true)
    }
}

/// Records the pass for the picture whose parameters are in `slot`, if the session made one;
/// gives whether it did.
pub(super) fn record(
    state: &DoviState,
    device: &ash::Device,
    commands: ash::vk::CommandBuffer,
    slot: Option<usize>,
) -> bool {
    if let (Some(pass), Some(slot)) = (state.pass.as_ref(), slot) {
        pass.record(device, commands, slot);
        return true;
    }
    false
}

#[cfg(test)]
mod tests;
