//! Reading a whole Ogg file packet by packet: pages from [`PageReader`], put together by
//! [`Packets`].

use pieria_core::{Error, Limits, Source};

use crate::packets::{Packet, Packets};
use crate::pages::PageReader;

/// Reads the packets of every logical stream of an Ogg source in the order they end, through
/// chained links one after another.
pub struct OggReader<'a, S: Source + ?Sized> {
    pages: PageReader<'a, S>,
    packets: Packets,
}

impl<'a, S: Source + ?Sized> OggReader<'a, S> {
    /// A reader of `source` from its start, holding packets within `limits`.
    pub fn new(source: &'a S, limits: Limits) -> Self {
        Self {
            pages: PageReader::new(source, 0),
            packets: Packets::new(limits),
        }
    }

    /// The next packet, or `None` at the end of the source. Damaged pages and the packets they
    /// held are stepped over and counted ([`OggReader::skipped`], [`OggReader::dropped`]);
    /// a failing read, or a packet or stream count past the limits, is an error.
    pub fn next_packet(&mut self) -> Result<Option<Packet<'_>>, Error> {
        while !self.packets.has_ready() {
            let Some((at, page)) = self.pages.next_page()? else {
                return Ok(None);
            };
            self.packets.push(&page, at)?;
        }
        Ok(self.packets.pop())
    }

    /// Goes on from byte `at`, such as a page [`seek_granule`](crate::seek_granule) found,
    /// forgetting every packet in progress.
    pub fn seek(&mut self, at: u64) {
        self.pages.seek(at);
        self.packets.reset();
    }

    /// Bytes stepped over so far because they weren't part of a sound page.
    pub fn skipped(&self) -> u64 {
        self.pages.skipped()
    }

    /// Packets, or pieces of them, dropped so far because a page of their stream was missing.
    pub fn dropped(&self) -> u64 {
        self.packets.dropped()
    }
}
