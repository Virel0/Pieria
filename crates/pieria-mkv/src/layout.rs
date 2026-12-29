//! What each stretch of a file holds, for a reader that wants to know what's in it rather than
//! play it: the elements after one another, the blocks in the clusters, and the bytes that
//! belong to no element. Only headers are read.

use std::ops::ControlFlow;

use pieria_core::{Buffered, Error, Limits, Source, read_exact_at};

use crate::blocks::{block_group, is_top_level, simple_block};
use crate::cut::TAIL;
use crate::ebml::{Header, as_u64, read_header, uint};
use crate::{Matroska, ids};

/// How much is searched at once for the next cluster.
const BLOCK: usize = 64 * 1024;

/// A stretch of the file, by the bytes it starts and ends at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Where it starts.
    pub at: u64,
    /// Where it ends.
    pub end: u64,
    /// What it holds.
    pub holds: Holds,
}

/// What a [`Span`] holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    /// An element RFC 9559 puts there, other than a block or padding.
    Element,
    /// A Void element, which is there to be skipped.
    Padding {
        /// Where its data starts.
        data_at: u64,
    },
    /// An element RFC 9559 doesn't put there.
    Unknown,
    /// A block, whole in the file.
    Block {
        /// Its track's number, which the file may not list.
        track: u64,
        /// When it's shown, in the segment's timestamp units.
        timestamp: i64,
        /// How long it lasts, in the same units, where it says.
        duration: Option<u64>,
    },
    /// Bytes that are no element, up to the next cluster or the segment's end.
    Lost,
}

impl Matroska {
    /// Where the segment ends by its own size, which a file cut short doesn't reach; `None` if it
    /// gives none.
    pub fn segment_end(&self) -> Option<u64> {
        self.segment_end
    }
}

/// Calls `each` with every stretch of the segment in order from its first element, or from the
/// cluster at byte `from`, until the segment or the file ends or `each` says to stop. An element
/// that a file cut short ends in isn't given. Within `limits`.
pub fn each_span<S: Source + ?Sized>(
    source: &S,
    mkv: &Matroska,
    from: Option<u64>,
    limits: &Limits,
    mut each: impl FnMut(Span) -> ControlFlow<()>,
) -> Result<(), Error> {
    let source = Buffered::new(source);
    let size = source.size().unwrap_or(u64::MAX);
    let mut walk = Walk {
        source: &source,
        end: mkv.segment_end.unwrap_or(u64::MAX).min(size),
        limits,
        step: 0,
        each: &mut each,
    };
    match walk.segment(from.unwrap_or(mkv.segment_at)) {
        Err(Stop::Failed(e)) => Err(e),
        _ => Ok(()),
    }
}

/// Why a walk stops before its end.
enum Stop {
    /// It was asked to, or the file ends inside an element.
    Asked,
    Failed(Error),
}

impl From<Error> for Stop {
    fn from(e: Error) -> Self {
        Self::Failed(e)
    }
}

struct Walk<'a, S: Source> {
    source: &'a S,
    /// Where the segment, or the file cut short, ends.
    end: u64,
    limits: &'a Limits,
    step: u64,
    each: &'a mut dyn FnMut(Span) -> ControlFlow<()>,
}

impl<S: Source> Walk<'_, S> {
    fn give(&mut self, at: u64, end: u64, holds: Holds) -> Result<(), Stop> {
        self.step = self.step.saturating_add(1);
        self.limits.elements(self.step, at)?;
        match (self.each)(Span { at, end, holds }) {
            ControlFlow::Continue(()) => Ok(()),
            ControlFlow::Break(()) => Err(Stop::Asked),
        }
    }

    /// The segment's children from the one at `at`.
    fn segment(&mut self, mut at: u64) -> Result<(), Stop> {
        while at < self.end {
            let Some(header) = self.header(at)? else {
                at = self.lost(at)?;
                continue;
            };
            at = match (header.id, header.end()) {
                (ids::CLUSTER, end) => self.cluster(at, &header, end)?,
                (_, Some(end)) if end <= self.end => {
                    let holds = match header.id {
                        ids::VOID => padding(&header),
                        ids::CRC_32 => Holds::Element,
                        id if is_top_level(id) => Holds::Element,
                        // Any bytes start some element: a real one has another after it.
                        _ if end == self.end || self.is_known(end)? => Holds::Unknown,
                        _ => {
                            at = self.lost(at)?;
                            continue;
                        }
                    };
                    self.give(at, end, holds)?;
                    end
                }
                (ids::VOID | ids::CRC_32, _) => self.past_the_end(at)?,
                (id, _) if is_top_level(id) => self.past_the_end(at)?,
                _ => self.lost(at)?,
            };
        }
        Ok(())
    }

    /// The children of the cluster at `at`; where the element after it starts.
    fn cluster(&mut self, start: u64, header: &Header, end: Option<u64>) -> Result<u64, Stop> {
        let stop = end.unwrap_or(self.end).min(self.end);
        self.give(start, header.data_at, Holds::Element)?;
        let (mut at, mut timestamp) = (header.data_at, None);
        while at < stop {
            let child = self.header(at)?;
            if end.is_none() && child.is_some_and(|c| is_top_level(c.id)) {
                return Ok(at);
            }
            let Some((child, next)) = child.and_then(|c| Some((c, c.end()?))) else {
                return self.lost(at);
            };
            if next > stop {
                // A cluster of a file cut short, or damage.
                return match child.id {
                    ids::VOID | ids::SIMPLE_BLOCK | ids::BLOCK_GROUP => self.past_the_end(at),
                    _ => self.lost(at),
                };
            }
            let holds = match child.id {
                ids::VOID => padding(&child),
                ids::CLUSTER_TIMESTAMP => {
                    timestamp = self.uint(&child);
                    Holds::Element
                }
                ids::SIMPLE_BLOCK | ids::BLOCK_GROUP => self.block(&child, timestamp)?,
                ids::CRC_32
                | ids::CLUSTER_POSITION
                | ids::CLUSTER_PREV_SIZE
                | ids::SILENT_TRACKS
                | ids::ENCRYPTED_BLOCK => Holds::Element,
                _ if next == stop || self.is_known(next)? => Holds::Unknown,
                _ => return self.lost(at),
            };
            self.give(at, next, holds)?;
            at = next;
        }
        Ok(at)
    }

    /// What the block in `child` says of itself; a block that can't be read is unknown data.
    fn block(&self, child: &Header, timestamp: Option<u64>) -> Result<Holds, Stop> {
        let block = if child.id == ids::SIMPLE_BLOCK {
            simple_block(self.source, child, timestamp).map(Some)
        } else {
            block_group(self.source, child, timestamp, self.limits)
        };
        match block {
            Ok(Some(b)) => Ok(Holds::Block {
                track: b.track,
                timestamp: b.timestamp,
                duration: b.duration,
            }),
            Err(e @ Error::Read { .. }) => Err(e.into()),
            _ => Ok(Holds::Unknown),
        }
    }

    fn uint(&self, child: &Header) -> Option<u64> {
        let mut body = [0; 8];
        let body = body.get_mut(..usize::try_from(child.size?).ok()?)?;
        read_exact_at(self.source, child.data_at, body).ok()?;
        uint(body, child.data_at).ok()
    }

    /// The element header at `at`; `None` where there is none.
    fn header(&self, at: u64) -> Result<Option<Header>, Stop> {
        match read_header(self.source, at) {
            Ok(header) => Ok(Some(header)),
            Err(e @ Error::Read { .. }) => Err(e.into()),
            Err(_) => Ok(None),
        }
    }

    /// Whether an element that can follow another starts at `at`.
    fn is_known(&self, at: u64) -> Result<bool, Stop> {
        Ok(self.header(at)?.is_some_and(|h| {
            is_top_level(h.id)
                || matches!(
                    h.id,
                    ids::VOID
                        | ids::CRC_32
                        | ids::CLUSTER_TIMESTAMP
                        | ids::SIMPLE_BLOCK
                        | ids::BLOCK_GROUP
                )
        }))
    }

    /// An element at `at` that runs past what holds it: in a file cut short its last, else damage.
    fn past_the_end(&mut self, at: u64) -> Result<u64, Stop> {
        if self.source.size() == Some(self.end) && self.end.saturating_sub(at) <= TAIL {
            return Err(Stop::Asked);
        }
        self.lost(at)
    }

    /// Gives the bytes from `at` to the next cluster, which starts where this says.
    fn lost(&mut self, at: u64) -> Result<u64, Stop> {
        let next = self.next_cluster(at.saturating_add(1))?;
        self.give(at, next, Holds::Lost)?;
        Ok(next)
    }

    /// Where the next cluster's ID is from `from` on, or the end.
    fn next_cluster(&self, mut from: u64) -> Result<u64, Error> {
        let id = ids::CLUSTER.to_be_bytes();
        let mut block = vec![0; BLOCK];
        while from.saturating_add(as_u64(id.len())) <= self.end {
            let left = usize::try_from(self.end - from).unwrap_or(BLOCK);
            let block = block.get_mut(..left.min(BLOCK)).unwrap_or_default();
            read_exact_at(self.source, from, block)?;
            if let Some(i) = block.windows(id.len()).position(|w| w == id) {
                return Ok(from.saturating_add(as_u64(i)));
            }
            from = from.saturating_add(as_u64(block.len() - (id.len() - 1)));
        }
        Ok(self.end)
    }
}

fn padding(header: &Header) -> Holds {
    Holds::Padding {
        data_at: header.data_at,
    }
}

#[cfg(test)]
mod tests;
