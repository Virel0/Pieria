//! Dolby Vision profile 5's pass on pictures from the host (the `dolby-vision-5` feature).

use ash::vk;
use pieria_dolby_vision::Step;

use super::Processor;
use super::flight::IN_FLIGHT;
use crate::decode::DecodeError;
use crate::picture::dovi::params;
use crate::vulkan::compute::dovi::Dovi;

impl Processor<'_> {
    /// Has the pass turn the next pictures, each a 10-bit profile 5 base layer, into HDR10 as
    /// `step` says before the shader; `None` stops. The pictures on the GPU keep what they were
    /// given.
    pub(crate) fn set_reshaped(&mut self, step: Option<&Step>) -> Result<(), DecodeError> {
        let Some(step) = step else {
            if let Some((_, next)) = self.dovi.as_mut() {
                *next = None;
            }
            return Ok(());
        };
        self.refuse_broken()?;
        let bytes = params(step)?;
        if let Some((_, next)) = self.dovi.as_mut() {
            *next = Some(bytes);
            return Ok(());
        }
        let pass = Dovi::new(&self.device, &self.memory, &self.pipeline, IN_FLIGHT)?;
        self.dovi = Some((pass, Some(bytes)));
        Ok(())
    }

    /// Puts what the next picture's RPU says where the pass reads it for the picture in `slot`, one
    /// no picture on the GPU holds.
    pub(super) fn stage_dovi(&mut self, slot: usize) -> Result<(), DecodeError> {
        let Some((pass, Some(bytes))) = self.dovi.as_mut() else {
            return Ok(());
        };
        // SAFETY: no picture on the GPU holds the slot, its last submission having been waited for
        // before its picture was handed on, and only that slot's submissions read this buffer.
        unsafe { pass.stage(slot, bytes) }
    }

    /// Records the pass for the picture in `slot`, where it runs, after the picture is copied in;
    /// gives whether it does. Each slot has parameters of its own; the pass's images and queue are
    /// shared, as the pipeline's are, by pictures the GPU does one after another.
    pub(super) fn record_dovi(&self, commands: vk::CommandBuffer, slot: usize) -> bool {
        if let Some((pass, Some(_))) = &self.dovi {
            pass.record(&self.device, commands, slot);
            return true;
        }
        false
    }

    /// How many steep conversions the pass found in the last picture processed; 0 with pictures on
    /// the GPU, or once the processor has failed, as a submission may then still be pending.
    #[cfg(test)]
    pub(crate) fn steep(&self) -> u32 {
        if self.broken || !self.pending.is_empty() {
            return 0;
        }
        let Some((pass, _)) = self.dovi.as_ref() else {
            return 0;
        };
        // SAFETY: a picture leaves `pending` once its submission's fence is waited for, and one
        // that didn't finish marks the processor broken (both checked above), so no submission with the
        // pass in it is pending and the last one was waited for.
        unsafe { pass.steep() }
    }

    /// Destroys the pass.
    ///
    /// # Safety
    ///
    /// Nothing submitted uses it.
    pub(super) unsafe fn destroy_dovi(&mut self) {
        if let Some((mut pass, _)) = self.dovi.take() {
            // SAFETY: as the caller promises; the pass is this device's.
            unsafe { pass.destroy(&self.device) };
        }
    }
}

#[cfg(test)]
mod tests;
