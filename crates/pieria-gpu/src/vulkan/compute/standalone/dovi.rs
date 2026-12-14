//! Dolby Vision profile 5's pass on pictures from the host (the `dolby-vision-5` feature).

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
        if self.broken {
            return Err(DecodeError::Unsupported(
                "the processor failed earlier".to_owned(),
            ));
        }
        let bytes = params(step)?;
        if self.dovi.is_none() {
            let pass = Dovi::new(&self.device, &self.memory, &self.pipeline, 1)?;
            self.dovi = Some((pass, false));
        }
        let (pass, on) = self
            .dovi
            .as_mut()
            .ok_or(DecodeError::Internal("no Dolby Vision pass"))?;
        // SAFETY: every submission was waited for (one picture is on the GPU at a time, and
        // the processor isn't broken), so none reads the parameter buffer.
        unsafe { pass.stage(0, &bytes)? };
        *on = true;
        Ok(())
    }

    /// Records the pass, where it runs, after the picture is copied in; gives whether it does.
    pub(super) fn record_dovi(&self) -> bool {
        if let Some((pass, true)) = &self.dovi {
            pass.record(&self.device, self.commands, 0);
            return true;
        }
        false
    }

    /// How many steep conversions the pass found in the last picture processed; 0 once the
    /// processor has failed, as a submission may then still be pending.
    #[cfg(test)]
    pub(crate) fn steep(&self) -> u32 {
        if self.broken {
            return 0;
        }
        let Some((pass, _)) = self.dovi.as_ref() else {
            return 0;
        };
        // SAFETY: `process` waits for its submission's fence before it returns, and one that
        // didn't finish marks the processor broken (checked above), so no submission with the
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
