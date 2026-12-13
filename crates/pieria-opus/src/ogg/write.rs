//! Writing Opus in Ogg (RFC 7845): the `OpusHead` alone on the first page, the `OpusTags` from
//! the second page and finishing its last, then the audio packets, a second of them to a page,
//! each page's granule position the samples up to its last packet, and the last page marked as
//! the end of the stream with the granule position that trims the padding off the end
//! (sections 3, 4 and 4.4).

use pieria_core::Error;
use pieria_ogg::write_page;

/// The `continued`, `first` and `last` page flags.
const CONTINUED: u8 = 1;
const FIRST: u8 = 2;
const LAST: u8 = 4;
/// Lacing values a page holds.
const MAX_LACING: usize = 255;
/// Samples an audio page holds at most: a second, as ffmpeg's Ogg muxer pages.
const PAGE_SAMPLES: u64 = 48_000;
/// The serial number of the one logical stream written.
const SERIAL: u32 = 0x5069_6572;

/// An `OpusHead` (5.1) for `channels` channels, 1 or 2 (mapping family 0), with `pre_skip`
/// samples to drop and the source's `input_rate`.
pub fn opus_head(channels: u8, pre_skip: u16, input_rate: u32) -> Vec<u8> {
    let mut h = b"OpusHead".to_vec();
    h.push(1);
    h.push(channels);
    h.extend_from_slice(&pre_skip.to_le_bytes());
    h.extend_from_slice(&input_rate.to_le_bytes());
    h.extend_from_slice(&0i16.to_le_bytes());
    h.push(0);
    h
}

/// An `OpusTags` (5.2) with the `vendor` string and `comments`, each `KEY=value`.
pub fn opus_tags(vendor: &str, comments: &[String]) -> Vec<u8> {
    let mut t = b"OpusTags".to_vec();
    let string = |t: &mut Vec<u8>, s: &str| {
        t.extend_from_slice(&u32::try_from(s.len()).unwrap_or(u32::MAX).to_le_bytes());
        t.extend_from_slice(s.as_bytes());
    };
    string(&mut t, vendor);
    t.extend_from_slice(
        &u32::try_from(comments.len())
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    for c in comments {
        string(&mut t, c);
    }
    t
}

/// Puts an Opus stream's packets into Ogg pages, handing each page to a callback as it is
/// made.
#[derive(Debug)]
pub struct Writer {
    sequence: u32,
    /// The page being filled: its lacing values and body, and whether it starts with the rest
    /// of a packet.
    lacing: Vec<u8>,
    body: Vec<u8>,
    continued: bool,
    /// Samples up to the end of the last packet added, counted as the granule position counts
    /// them: the pre-skip included.
    granule: u64,
    /// The granule position of the last page written.
    written: u64,
}

impl Writer {
    /// A writer whose stream starts with `head` and `tags` (an `OpusHead` and an `OpusTags`),
    /// written to `each` at once.
    pub fn new(
        head: &[u8],
        tags: &[u8],
        mut each: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<Self, Error> {
        let mut w = Self {
            sequence: 0,
            lacing: Vec::new(),
            body: Vec::new(),
            continued: false,
            granule: 0,
            written: 0,
        };
        w.add(head);
        w.flush(FIRST, Some(0), &mut each)?;
        w.add_spanning(tags, &mut each)?;
        w.flush(0, Some(0), &mut each)?;
        Ok(w)
    }

    /// Adds an audio packet of `samples` samples per channel, writing the page before it to
    /// `each` once that page holds a second of audio or has no room for it.
    pub fn packet(
        &mut self,
        packet: &[u8],
        samples: u64,
        mut each: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let room = MAX_LACING - self.lacing.len();
        let full = self.granule - self.written >= PAGE_SAMPLES;
        if !self.lacing.is_empty() && (full || laces(packet.len()) > room) {
            self.flush(0, Some(self.granule), &mut each)?;
        }
        self.add_spanning(packet, &mut each)?;
        self.granule += samples;
        Ok(())
    }

    /// Writes the last page, marked as the stream's end, with the granule position `end`:
    /// the pre-skip plus the samples the stream holds, which trims the padding of its last
    /// packets (4.4). `end` is raised to the page before's, as no page may go backwards.
    pub fn finish(
        mut self,
        end: u64,
        mut each: impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let end = end.clamp(self.written, self.granule.max(self.written));
        self.flush(LAST, Some(end), &mut each)
    }

    /// Adds `packet` to the page, writing out the pages it fills, which no packet completes,
    /// with no granule position. Audio packets never span pages: one that doesn't fit starts
    /// a page of its own, and the largest takes 6 lacing values.
    fn add_spanning(
        &mut self,
        packet: &[u8],
        each: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut rest = packet;
        loop {
            let free = MAX_LACING - self.lacing.len();
            if laces(rest.len()) <= free {
                self.add(rest);
                return Ok(());
            }
            let (now, later) = rest.split_at((free * 255).min(rest.len()));
            self.lacing.extend(std::iter::repeat_n(255, free));
            self.body.extend_from_slice(now);
            self.flush(0, None, each)?;
            self.continued = true;
            rest = later;
        }
    }

    /// Adds a whole packet's lacing values and bytes to the page.
    fn add(&mut self, packet: &[u8]) {
        self.lacing
            .extend(std::iter::repeat_n(255, packet.len() / 255));
        self.lacing.push((packet.len() % 255) as u8);
        self.body.extend_from_slice(packet);
    }

    /// Writes the page held, with `flags` and the granule position, to `each`, and starts
    /// another.
    fn flush(
        &mut self,
        mut flags: u8,
        granule: Option<u64>,
        each: &mut impl FnMut(&[u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if std::mem::take(&mut self.continued) {
            flags |= CONTINUED;
        }
        let page = write_page(
            flags,
            granule,
            SERIAL,
            self.sequence,
            &self.lacing,
            &self.body,
        );
        self.sequence += 1;
        if let Some(g) = granule {
            self.written = g;
        }
        self.lacing.clear();
        self.body.clear();
        each(&page)
    }
}

/// Lacing values a packet of `len` bytes takes.
fn laces(len: usize) -> usize {
    len / 255 + 1
}

#[cfg(test)]
mod tests;
