//! How many samples a stream's packets play for, without decoding them.

use pieria_core::{Error, Limits};
use pieria_headers::vorbis::parse_identification;

use crate::bits::{Bits, ilog};
use crate::setup::Setup;

/// Counts the samples of a Vorbis stream's packets in order, each from its block size and the
/// one's before it (Vorbis I, 4.3.8).
#[derive(Debug, Clone)]
pub struct PacketLengths {
    sample_rate: u32,
    /// Each mode's block size.
    modes: Vec<u32>,
    /// The block size of the packet before.
    last: Option<u32>,
}

impl PacketLengths {
    /// Reads the block sizes of the stream with these identification and setup headers, within
    /// `limits`.
    pub fn new(identification: &[u8], setup: &[u8], limits: &Limits) -> Result<Self, Error> {
        let id = parse_identification(identification)?;
        let setup = Setup::read(setup, usize::from(id.channels), limits)?;
        let size = |long| if long { id.blocksize_1 } else { id.blocksize_0 };
        let modes = setup.modes.iter().map(|m| u32::from(size(m.long)));
        Ok(Self {
            sample_rate: id.sample_rate,
            modes: modes.collect(),
            last: None,
        })
    }

    /// The stream's sample rate, which isn't 0.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The samples per channel `packet`, the next one, adds: a quarter of its block and of the one's
    /// before it. The first adds none when decoded; here it counts for half its block, as if one
    /// of its size came before it, which is where a player that seeks to it starts. `None` for a
    /// packet that isn't audio or names a mode the stream doesn't have, which adds none.
    pub fn count(&mut self, packet: &[u8]) -> Option<u32> {
        let mut b = Bits::new(packet);
        if b.flag()? {
            return None;
        }
        let highest = u32::try_from(self.modes.len()).ok()?.checked_sub(1)?;
        let mode = usize::try_from(b.read(ilog(highest))?).ok()?;
        let size = *self.modes.get(mode)?;
        let before = self.last.replace(size).unwrap_or(size);
        Some(before / 4 + size / 4)
    }
}

#[cfg(test)]
mod tests;
