//! The part of a FLAC file being decoded: frames have no length field, so the decoder is given
//! the bytes ahead and says how many a frame took. The window keeps enough ahead for any usual
//! frame and grows, within the limits, for one that isn't.

use std::io;

use pieria_core::{Error, Limits, Source};

/// How many bytes to keep ahead before decoding a frame, at first: far more than a frame of
/// common audio takes, so a frame rarely has to be started again once the window grows.
const AHEAD: usize = 256 * 1024;

/// How many bytes to read at once when the window runs low.
const CHUNK: usize = 1024 * 1024;

/// A window onto `source`, moving forward from some byte.
pub(crate) struct Window<'a, S: ?Sized> {
    source: &'a S,
    limits: &'a Limits,
    bytes: Vec<u8>,
    /// The first byte of `bytes` not yet used.
    start: usize,
    /// Where `bytes` starts in the source.
    offset: u64,
    /// Whether the source has nothing past `bytes`.
    end: bool,
    /// How many bytes [`Window::fill`] keeps ahead.
    ahead: usize,
}

impl<'a, S: Source + ?Sized> Window<'a, S> {
    /// A window starting at byte `from` of `source`, within `limits`.
    pub(crate) fn new(source: &'a S, from: u64, limits: &'a Limits) -> Self {
        Self {
            source,
            limits,
            bytes: Vec::new(),
            start: 0,
            offset: from,
            end: false,
            ahead: AHEAD,
        }
    }

    /// The bytes ahead.
    pub(crate) fn data(&self) -> &[u8] {
        self.bytes.get(self.start..).unwrap_or_default()
    }

    /// Where the bytes ahead start in the source.
    pub(crate) fn position(&self) -> u64 {
        self.offset.saturating_add(self.start as u64)
    }

    /// Whether the bytes ahead run to the end of the source.
    pub(crate) fn at_end(&self) -> bool {
        self.end
    }

    /// Moves past `n` bytes.
    pub(crate) fn advance(&mut self, n: usize) {
        self.start = self.start.saturating_add(n).min(self.bytes.len());
    }

    /// Reads on until at least the window's size is ahead, or the source ends.
    pub(crate) fn fill(&mut self) -> Result<(), Error> {
        let held = self.bytes.len() - self.start;
        if self.end || held >= self.ahead {
            return Ok(());
        }
        self.bytes.drain(..self.start);
        self.offset = self.position();
        self.start = 0;
        let want = self.ahead.saturating_add(CHUNK);
        let size = self.limits.allocation(want as u64, self.offset)?;
        let mut have = self.bytes.len();
        self.bytes.resize(size, 0);
        while have < size {
            let at = self.offset.saturating_add(have as u64);
            let rest = self.bytes.get_mut(have..).unwrap_or_default();
            match self.source.read_at(at, rest) {
                Ok(0) => {
                    self.end = true;
                    break;
                }
                Ok(n) => have += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(Error::Read { at, kind: e.kind() }),
            }
        }
        self.bytes.truncate(have);
        Ok(())
    }

    /// Doubles what the window keeps ahead, for a frame longer than what it holds.
    pub(crate) fn grow(&mut self) -> Result<(), Error> {
        let held = self.bytes.len() - self.start;
        self.ahead = held.max(AHEAD).saturating_mul(2);
        self.limits
            .allocation(self.ahead.saturating_add(CHUNK) as u64, self.position())?;
        self.fill()
    }
}
