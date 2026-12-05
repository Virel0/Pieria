//! Reading pages one after another from a source, stepping over bytes that aren't pages: a
//! damaged page, or data before the first, is skipped up to the next capture pattern that starts
//! a page whose CRC matches (RFC 3533, 6).

use pieria_core::{Buffered, Error, Source};

use crate::page::{CAPTURE, HEADER_LEN, Page, crc_matches, fields, page_len};

/// How much is searched at a time for the next capture pattern.
const SEARCH: usize = 4096;

/// Reads the pages of a source in order, from a given offset.
pub struct PageReader<'a, S: Source + ?Sized> {
    source: Buffered<'a, S>,
    at: u64,
    /// Where the next page doesn't go past, if the reader was given an end.
    end: Option<u64>,
    page: Vec<u8>,
    skipped: u64,
}

impl<'a, S: Source + ?Sized> PageReader<'a, S> {
    /// A reader of `source`'s pages from byte `at`.
    pub fn new(source: &'a S, at: u64) -> Self {
        Self {
            source: Buffered::new(source),
            at,
            end: None,
            page: Vec::new(),
            skipped: 0,
        }
    }

    /// Stops the reader at byte `end`: no page that would go past it is read.
    pub fn stop_at(&mut self, end: u64) {
        self.end = Some(end);
    }

    /// Goes on from byte `at`.
    pub fn seek(&mut self, at: u64) {
        self.at = at;
    }

    /// Where the next page is looked for.
    pub fn position(&self) -> u64 {
        self.at
    }

    /// Bytes stepped over so far, before and between pages, because they weren't part of a sound
    /// page.
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    /// The next page and where it starts, or `None` at the end of the source (or of the range
    /// it was stopped at). A page cut short by the end is counted as skipped. Only a failing read
    /// is an error.
    pub fn next_page(&mut self) -> Result<Option<(u64, Page<'_>)>, Error> {
        loop {
            let Some(found) = self.find_capture()? else {
                return Ok(None);
            };
            self.skipped += found - self.at;
            self.at = found;
            match self.load(found)? {
                Some(len) => {
                    self.at = found + len as u64;
                    return Ok(Some((found, fields(&self.page))));
                }
                None => {
                    self.skipped += 1;
                    self.at = found + 1;
                }
            }
        }
    }

    /// Reads the page at `at` into `self.page` and says how long it is, or `None` if no sound
    /// page starts there.
    fn load(&mut self, at: u64) -> Result<Option<usize>, Error> {
        self.page.resize(HEADER_LEN + 255, 0);
        let got = self.read(at, 0)?;
        let Ok(len) = page_len(self.page.get(..got).unwrap_or_default()) else {
            return Ok(None);
        };
        if self.end.is_some_and(|end| at + len as u64 > end) {
            return Ok(None);
        }
        self.page.resize(len, 0);
        if len > got && self.read(at, got)? < len {
            return Ok(None);
        }
        Ok(crc_matches(&self.page).then_some(len))
    }

    /// Fills `self.page` from byte `from` of it on, from the source at `at`, as far as the source
    /// goes, and says how much of it is filled.
    fn read(&mut self, at: u64, from: usize) -> Result<usize, Error> {
        let mut have = from;
        while let Some(rest) = self.page.get_mut(have..).filter(|r| !r.is_empty()) {
            let offset = at + have as u64;
            match self.source.read_at(offset, rest) {
                Ok(0) => break,
                Ok(n) => have += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    return Err(Error::Read {
                        at: offset,
                        kind: e.kind(),
                    });
                }
            }
        }
        Ok(have)
    }

    /// Where the next capture pattern at or after `self.at` starts, if there is one.
    fn find_capture(&mut self) -> Result<Option<u64>, Error> {
        // Pages follow each other, so the next one nearly always starts right here.
        let mut start = [0u8; 4];
        if self
            .end
            .is_none_or(|end| self.at + HEADER_LEN as u64 <= end)
            && self
                .source
                .read_at(self.at, &mut start)
                .is_ok_and(|n| n == 4)
            && start == CAPTURE
        {
            return Ok(Some(self.at));
        }
        let mut chunk = [0u8; SEARCH];
        let mut at = self.at;
        loop {
            if self.end.is_some_and(|end| at + HEADER_LEN as u64 > end) {
                return Ok(None);
            }
            let got = loop {
                match self.source.read_at(at, &mut chunk) {
                    Ok(n) => break n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(Error::Read { at, kind: e.kind() }),
                }
            };
            let held = chunk.get(..got).unwrap_or_default();
            if let Some(i) = held.windows(4).position(|w| w == CAPTURE) {
                return Ok(Some(at + i as u64));
            }
            if got < CAPTURE.len() {
                return Ok(None);
            }
            // The last three bytes may start a pattern the next chunk finishes.
            at += (got - (CAPTURE.len() - 1)) as u64;
        }
    }
}

#[cfg(test)]
mod tests;
