//! Putting packets back together from pages (RFC 3533, 5 and 6): a packet is the segments up to
//! the first lacing value below 255, and may run on across pages of its logical stream, which
//! interleave with other streams' pages in a grouped file and follow each other in a chained one.

use std::collections::HashMap;

use pieria_core::{Error, Limits};

use crate::page::Page;

/// A packet, borrowed from the reader that put it together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet<'a> {
    /// The serial number of its logical stream.
    pub serial: u32,
    /// Its bytes.
    pub data: &'a [u8],
    /// The granule position of the page it ends on, if it's the last packet to end there: the
    /// codec's position as of the packet's end. `None` for the packets before it on that page.
    pub granule: Option<u64>,
    /// Whether it's its logical stream's first packet, on the stream's first page: the one that
    /// names the codec. A first packet of a serial seen before starts a new stream, as in a
    /// chained file.
    pub first: bool,
    /// Whether it's its stream's last packet, the last to end on the stream's last page.
    pub last: bool,
    /// Where the page it ends on starts, in bytes from the start of the source.
    pub page_at: u64,
}

/// A logical stream's state between pages.
#[derive(Debug, Default)]
struct Stream {
    /// The start of a packet that runs on to a later page.
    partial: Vec<u8>,
    /// Whether a packet is open, its start in `partial`.
    open: bool,
    /// The sequence number the stream's next page should have.
    next_sequence: u32,
    /// Whether the stream was met after its first page, as after a seek, and no page of it has
    /// been taken in yet: its first page may well continue a packet the reader never saw.
    joined: bool,
}

/// A packet that's ready, as a range of the reassembler's buffer.
#[derive(Debug, Clone, Copy)]
struct Ready {
    serial: u32,
    start: usize,
    end: usize,
    granule: Option<u64>,
    first: bool,
    last: bool,
    page_at: u64,
}

/// Puts packets together from pages of any number of logical streams.
#[derive(Debug)]
pub struct Packets {
    limits: Limits,
    /// The streams with pages still to come, by serial number.
    streams: HashMap<u32, Stream>,
    /// The bytes of the packets that ended on the last page.
    bytes: Vec<u8>,
    ready: Vec<Ready>,
    next: usize,
    /// Packets dropped because a page of their stream was missing or out of order.
    dropped: u64,
}

impl Packets {
    /// A reassembler that holds packets within `limits`.
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            streams: HashMap::new(),
            bytes: Vec::new(),
            ready: Vec::new(),
            next: 0,
            dropped: 0,
        }
    }

    /// Forgets every packet in progress, as after a seek: the next page of each stream starts
    /// afresh, its leading piece of a packet dropped.
    pub fn reset(&mut self) {
        self.streams.clear();
        self.ready.clear();
        self.next = 0;
    }

    /// Packets, or pieces of them, dropped so far because a page of their stream went missing:
    /// a gap in its sequence numbers, a page that continues nothing, or a page that doesn't
    /// continue an open packet.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Whether a packet is ready for [`Packets::pop`].
    pub fn has_ready(&self) -> bool {
        self.next < self.ready.len()
    }

    /// The next packet that's ready, if any.
    pub fn pop(&mut self) -> Option<Packet<'_>> {
        let r = *self.ready.get(self.next)?;
        self.next += 1;
        Some(Packet {
            serial: r.serial,
            data: self.bytes.get(r.start..r.end).unwrap_or_default(),
            granule: r.granule,
            first: r.first,
            last: r.last,
            page_at: r.page_at,
        })
    }

    /// Takes in `page`, which starts at byte `at` of the source, dropping any packets still
    /// ready; the packets that end on it are ready after. Only going past the limits is an error:
    /// a packet longer than one allocation may be, or more streams than one table may hold.
    pub fn push(&mut self, page: &Page<'_>, at: u64) -> Result<(), Error> {
        self.bytes.clear();
        self.ready.clear();
        self.next = 0;
        self.make_room(page, at)?;
        let Some(stream) = self.streams.get_mut(&page.serial) else {
            return Ok(());
        };
        let mut lost = page.sequence != stream.next_sequence;
        stream.next_sequence = page.sequence.wrapping_add(1);
        // A page that doesn't continue an open packet means the packet's end was lost; one that
        // continues nothing starts with the end of a packet whose start was lost, or came before
        // the reader joined the stream.
        lost |= !page.continued && stream.open;
        let mut skip_first = page.continued && !stream.open;
        lost |= skip_first && !stream.joined;
        stream.joined = false;
        if lost {
            self.dropped += 1;
        }
        if lost && stream.open {
            stream.open = false;
            stream.partial.clear();
            skip_first = page.continued;
        }
        let ending = page.packets_ending();
        let (mut ended, mut body, mut first_packet) = (0, page.body, page.first);
        for &lace in page.lacing {
            let (segment, rest) = body.split_at(usize::from(lace).min(body.len()));
            body = rest;
            if !skip_first {
                let held = stream.partial.len() + segment.len();
                self.limits.allocation(held as u64, at)?;
                stream.partial.extend_from_slice(segment);
                stream.open = true;
            }
            if lace == 255 {
                continue;
            }
            ended += 1;
            if skip_first {
                skip_first = false;
                continue;
            }
            let start = self.bytes.len();
            self.bytes.extend_from_slice(&stream.partial);
            stream.partial.clear();
            stream.open = false;
            let last_here = ended == ending;
            self.ready.push(Ready {
                serial: page.serial,
                start,
                end: self.bytes.len(),
                granule: page.granule.filter(|_| last_here),
                first: first_packet,
                last: page.last && last_here,
                page_at: at,
            });
            first_packet = false;
        }
        if page.last {
            // The stream ends here: a packet left open is lost, and the serial may start afresh.
            self.dropped += u64::from(stream.open);
            self.streams.remove(&page.serial);
        }
        Ok(())
    }

    /// Makes sure `page`'s stream is held, made afresh on a first page.
    fn make_room(&mut self, page: &Page<'_>, at: u64) -> Result<(), Error> {
        if let Some(old) = self.streams.get_mut(&page.serial) {
            if page.first {
                self.dropped += u64::from(old.open);
                *old = fresh(page, false);
            }
            return Ok(());
        }
        let count = self.streams.len() as u64 + 1;
        self.limits.elements(count, at)?;
        self.limits
            .allocation(count.saturating_mul(size_of::<(u32, Stream)>() as u64), at)?;
        self.streams.insert(page.serial, fresh(page, !page.first));
        Ok(())
    }
}

/// A stream whose next page is `page`; `joined` if it isn't the stream's first.
fn fresh(page: &Page<'_>, joined: bool) -> Stream {
    Stream {
        partial: Vec::new(),
        open: false,
        next_sequence: page.sequence,
        joined,
    }
}

#[cfg(test)]
mod tests;
