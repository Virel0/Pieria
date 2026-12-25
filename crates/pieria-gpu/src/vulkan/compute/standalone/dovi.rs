//! Dolby Vision profile 5's pass on pictures from the host (the `dolby-vision-5` feature).

use ash::vk;
use pieria_dolby_vision::Step;

use super::Processor;
use crate::decode::DecodeError;
use crate::picture::dovi::params;
use crate::vulkan::compute::dovi::Dovi;

impl Processor<'_> {
    /// Has the pass turn the next pictures, each a 10-bit profile 5 base layer, into HDR10 as
    /// `step` says before the shader; `None` stops.
    pub(crate) fn set_reshaped(&mut self, step: Option<&Step>) -> Result<(), DecodeError> {
        let Some(step) = step else {
            if let Some((_, on)) = self.dovi.as_mut() {
                *on = false;
            }
            return Ok(());
        };
        self.refuse_broken()?;
        self.wait_all()?;
        let bytes = params(step)?;
        if self.dovi.is_none() {
            let pass = Dovi::new(&self.device, &self.memory, &self.pipeline, 1)?;
            self.dovi = Some((pass, false));
        }
        let (pass, on) = self
            .dovi
            .as_mut()
            .ok_or(DecodeError::Internal("no Dolby Vision pass"))?;
        // SAFETY: every submission was just waited for (the wait fails if one didn't finish), so none reads the parameter buffer.
        unsafe { pass.stage(0, &bytes)? };
        *on = true;
        Ok(())
    }

    /// Records the pass, where it runs, after the picture is copied in; gives whether it does. The
    /// pictures on the GPU at once share its parameters, which change only between them
    /// ([`Processor::set_reshaped`]).
    pub(super) fn record_dovi(&self, commands: vk::CommandBuffer) -> bool {
        if let Some((pass, true)) = &self.dovi {
            pass.record(&self.device, commands, 0);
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
