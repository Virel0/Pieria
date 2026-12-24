//! CABAC parsing (ITU-T H.265, 9.3): the arithmetic decoding engine, with the context
//! variables a slice segment's syntax elements adapt.
//!
//! Reading past the end of the data gives zero bits and is noticed, so damaged data ends its
//! slice segment at the next coding tree unit instead of running on.
//!
//! In tests a picker may answer in the engine's place (`craft/picker.rs`), so the parser writes
//! streams instead of reading them.

#[cfg(test)]
use crate::craft::picker;
use crate::error::Corrupt;

mod engine;
mod init;
pub(crate) mod tables;

pub(crate) use engine::Engine;
pub(crate) use init::{CONTEXTS, ctx, initial};

/// The context variables: each `pStateIdx << 1 | valMps`.
pub(crate) type Contexts = [u8; CONTEXTS];

/// The arithmetic decoder over one substream of a slice segment's data. What reads many bins in
/// a row copies the engine out and back, so its registers stay in the processor's.
#[derive(Debug, Clone)]
pub(crate) struct Cabac<'a> {
    pub(crate) engine: Engine<'a>,
    /// The context variables.
    pub(crate) contexts: Contexts,
}

impl<'a> Cabac<'a> {
    /// An engine over `data` with `contexts`, initialized as 9.3.2.6 says.
    pub(crate) fn new(data: &'a [u8], contexts: Contexts) -> Self {
        let mut c = Self {
            engine: Engine::new(data),
            contexts,
        };
        c.start(0);
        c
    }

    /// Initializes the engine at byte `at` of the data (9.3.2.6): after PCM samples, or where a
    /// substream starts.
    pub(crate) fn start(&mut self, at: usize) {
        #[cfg(test)]
        if picker::start(at) {
            return;
        }
        self.engine.start(at);
    }

    /// Refuses, before the first bin, a start that only damaged data makes: with an offset
    /// that is not below the range no bin means anything.
    pub(crate) fn check_start(&self) -> Result<(), Corrupt> {
        if self.engine.started() {
            Ok(())
        } else {
            Err(Corrupt)
        }
    }

    /// Whether the engine has read well past the end of its data, as only damaged data makes it.
    pub(crate) fn overrun(&self) -> bool {
        self.engine.overrun()
    }

    /// The byte of the data after the last bit the bit-serial engine of 9.3.4.3 has read: where
    /// PCM samples or the next substream start after a terminating bin.
    pub(crate) fn next_byte(&self) -> usize {
        #[cfg(test)]
        if picker::picking() {
            return 0;
        }
        self.engine.bits_read().div_ceil(8)
    }

    /// Decodes a bin with context `at` (9.3.4.3.2).
    #[inline]
    pub(crate) fn decision(&mut self, at: usize) -> bool {
        self.engine.decision(&mut self.contexts, at)
    }

    /// Decodes a bypass bin (9.3.4.3.4).
    #[inline]
    pub(crate) fn bypass(&mut self) -> bool {
        self.engine.bypass()
    }

    /// Decodes `n` bypass bins, at most 32, as a number, first bin highest.
    #[inline]
    pub(crate) fn bypass_bits(&mut self, n: u32) -> u32 {
        self.engine.bypass_bits(n)
    }

    /// Decodes a bin before termination (9.3.4.3.5). After a 1 the engine is finished: start
    /// it again at [`Cabac::next_byte`] to go on.
    pub(crate) fn terminate(&mut self) -> bool {
        #[cfg(test)]
        if let Some(bin) = picker::terminate() {
            return bin;
        }
        self.engine.terminate()
    }

    /// Ends a coding tree unit: damaged data that ran past its end stops the slice segment.
    pub(crate) fn check(&self) -> Result<(), Corrupt> {
        #[cfg(test)]
        if picker::unit_ends() {
            return Ok(());
        }
        if self.overrun() { Err(Corrupt) } else { Ok(()) }
    }

    /// The data the engine reads, for PCM samples.
    pub(crate) fn data(&self) -> &'a [u8] {
        #[cfg(test)]
        if let Some(samples) = picker::samples() {
            return samples;
        }
        self.engine.data()
    }
}

#[cfg(test)]
mod tests;
