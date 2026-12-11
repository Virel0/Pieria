//! A stream's RPUs followed in decoding order: the sequence information holds until the next
//! RPU sends its own, a mapping sent with a `vdr_rpu_id` can be used again by a later RPU that
//! names it (`use_prev_vdr_rpu_flag`), and the display management data holds until the next
//! RPU that sends some.

use pieria_core::Error;
use pieria_headers::dolby_vision::rpu::{Dm, Frame, Prediction, Rpu, Sequence};

use crate::{Composer, Conversion, Mastering};

/// The most `vdr_rpu_id` values (0 to 15, US 10,701,399 B2, A-2.3).
const IDS: usize = 16;

/// What one picture's RPU gives.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Its composer.
    pub composer: Composer,
    /// Its colour conversion.
    pub conversion: Conversion,
    /// Its mastering display, for HDR10's metadata and for tone mapping.
    pub mastering: Mastering,
}

/// What the RPUs read so far leave in force.
#[derive(Debug, Clone, Default)]
pub struct Rpus {
    sequence: Option<Sequence>,
    frames: [Option<Box<Frame>>; IDS],
    dm: Option<Dm>,
}

impl Rpus {
    /// Nothing read yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the next picture's RPU from `rbsp` (its NAL unit's payload after the NAL header,
    /// emulation prevention removed) and gives what it says.
    pub fn next(&mut self, rbsp: &[u8]) -> Result<Step, Error> {
        let rpu = Rpu::parse(rbsp, self.sequence.as_ref())?;
        self.take(&rpu)
    }

    /// Takes the next picture's RPU, already read, and gives what it says. An RPU before any
    /// sequence information or display management data, or naming an earlier mapping that
    /// wasn't sent, is refused.
    pub fn take(&mut self, rpu: &Rpu) -> Result<Step, Error> {
        if let Some(sequence) = rpu.sequence {
            self.sequence = Some(sequence);
        }
        if let Some(dm) = &rpu.dm {
            self.dm = Some(dm.clone());
        }
        let id = match &rpu.prediction {
            Prediction::Sent(frame) => {
                let id = frame.vdr_rpu_id;
                let slot = self.slot(id)?;
                *slot = Some(frame.clone());
                id
            }
            Prediction::Previous(id) => *id,
        };
        let sequence = self
            .sequence
            .as_ref()
            .ok_or(invalid("an RPU before any sequence information"))?;
        let frame = self
            .frames
            .get(usize::try_from(id).unwrap_or(usize::MAX))
            .and_then(Option::as_deref)
            .ok_or(invalid("an RPU naming a mapping that wasn't sent"))?;
        let dm = self
            .dm
            .as_ref()
            .ok_or(invalid("an RPU before any display management data"))?;
        let composer = Composer::new(sequence, frame)?;
        let conversion = Conversion::new(dm, composer.hdr_bit_depth())?;
        Ok(Step {
            composer,
            conversion,
            mastering: Mastering::of(dm),
        })
    }

    fn slot(&mut self, id: u64) -> Result<&mut Option<Box<Frame>>, Error> {
        usize::try_from(id)
            .ok()
            .and_then(|i| self.frames.get_mut(i))
            .ok_or(invalid("an RPU ID over 15"))
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
