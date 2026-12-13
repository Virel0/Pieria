//! Burning bitmaps in after the shader: which composite, if any, a [`Processor`] runs.

use super::Processor;
use crate::decode::DecodeError;
use crate::picture::burn::{Coding, Target};
use crate::vulkan::compute::burn::Overlay;

impl Processor<'_> {
    /// Burns bitmaps into each picture after the shader, their colours turned into Y'CbCr as
    /// `coding` says, or not with `None`.
    pub(crate) fn set_burn_in(&mut self, coding: Option<Coding>) -> Result<(), DecodeError> {
        self.set_burn_in_to(coding.map(|coding| Target { coding, hdr: None }))
    }

    /// As [`Processor::set_burn_in`], for output that may be HDR, as `target` says.
    /// Refused after a failure: a submission that timed out may still be running and using
    /// the composite's objects.
    pub(crate) fn set_burn_in_to(&mut self, target: Option<Target>) -> Result<(), DecodeError> {
        if self.broken {
            return Err(DecodeError::Unsupported(
                "the processor failed earlier".to_owned(),
            ));
        }
        if let Some(mut old) = self.overlay.take() {
            // SAFETY: this device's. The processor hasn't failed, so every submission was
            // waited for until its fence signalled (a timeout breaks it, refused above): none
            // is pending.
            unsafe { old.destroy(&self.device) };
        }
        if let Some(target) = target {
            let overlay = Overlay::new(
                &self.device,
                &self.pipeline,
                target,
                (1, self.max_range),
                &self.limits,
            )?;
            self.overlay = Some(overlay);
        }
        Ok(())
    }
}
