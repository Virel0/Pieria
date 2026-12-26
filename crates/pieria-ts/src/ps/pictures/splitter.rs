//! A video stream's bytes, as its packets bring them, cut into coded pictures.

use std::collections::VecDeque;

use super::Picture;
use crate::ps::Chunk;

/// The start codes (ITU-T H.262, table 6-1) a frame can begin with, and an extension's.
const PICTURE: u8 = 0x00;
pub(super) const SEQUENCE: u8 = 0xB3;
const EXTENSION: u8 = 0xB5;
const GROUP: u8 = 0xB8;
/// The first and last codes of slices, which come after a picture's headers.
const SLICES: std::ops::RangeInclusive<u8> = 0x01..=0xAF;
/// More than a picture header after its start code, and the coding extension after that, take.
const HEADERS: usize = 32;

/// Where a packet's data starts in the stream, and what it says of the first picture in it.
pub(super) struct Mark {
    at: u64,
    offset: u64,
    pts: Option<i64>,
    dts: Option<i64>,
}

/// Cuts the stream's bytes into pictures.
#[derive(Default)]
pub(super) struct Splitter {
    pub(super) data: Vec<u8>,
    /// Where `data` starts in the stream.
    gone: u64,
    /// Where in `data` the picture being gathered starts, once a header has.
    start: Option<usize>,
    /// How far `data` has been searched.
    searched: usize,
    /// The packet the picture being gathered has its header in, once it has come.
    header: Option<Mark>,
    /// Where in `data` that header, and the coding extension right after it, have ended.
    headers_end: usize,
    pub(super) marks: VecDeque<Mark>,
}

impl Splitter {
    /// Takes in a packet's data. One without any starts no picture, so its time is of none.
    pub(super) fn push(&mut self, chunk: &Chunk<'_>) {
        if chunk.data.is_empty() {
            return;
        }
        // Pictures cut off already leave what follows them.
        let done = self.start.unwrap_or(self.searched);
        if done > 0 {
            self.data.drain(..done);
            self.gone += done as u64;
            self.searched -= done;
            self.headers_end = self.headers_end.saturating_sub(done);
            self.start = self.start.map(|_| 0);
        }
        self.marks.push_back(Mark {
            at: self.gone + self.data.len() as u64,
            offset: chunk.offset,
            pts: chunk.pts,
            dts: chunk.dts,
        });
        self.data.extend_from_slice(chunk.data);
    }

    /// The next whole picture: up to the header after it, or at the stream's `end` what's left.
    pub(super) fn next(&mut self, end: bool) -> Option<Coded> {
        while let Some((at, code)) = next_code(&self.data, self.searched) {
            self.searched = at + 4;
            if !matches!(code, PICTURE | SEQUENCE | GROUP) {
                continue;
            }
            let place = self.gone + at as u64;
            let cut = match (&self.header, self.start) {
                (Some(own), Some(start)) => {
                    let own = own.offset;
                    self.leave_marks(place);
                    let shared = self.marks.front().is_some_and(|m| m.offset == own);
                    self.cut(start, at).map(|c| Coded { shared, ..c })
                }
                (None, None) => {
                    self.start = Some(at);
                    None
                }
                _ => None,
            };
            if code == PICTURE {
                self.header = Some(self.mark(place));
                self.headers_end = self.searched + HEADERS;
            }
            if cut.is_some() {
                return cut;
            }
        }
        // The last three bytes may begin a code.
        self.searched = self.data.len().saturating_sub(3).max(self.searched);
        self.leave_marks(self.gone + self.searched as u64);
        match (end, self.start) {
            (true, Some(start)) if self.header.is_some() => self.cut(start, self.data.len()),
            _ => None,
        }
    }

    /// Lets go of what has come of the picture being gathered but for its headers, and the last
    /// bytes, which may begin a start code.
    pub(super) fn drop_slices(&mut self) {
        let end = self.data.len().saturating_sub(3);
        if self.header.is_some() && self.headers_end < end {
            self.data.drain(self.headers_end..end);
            let dropped = end - self.headers_end;
            self.gone += dropped as u64;
            self.searched -= dropped.min(self.searched);
        }
    }

    /// Takes the picture from `start` to `end` out, leaving what follows it.
    fn cut(&mut self, start: usize, end: usize) -> Option<Coded> {
        let mark = self.header.take()?;
        let own = self.data.get(start..end)?;
        // Where most of the bytes held aren't its own, it's copied out: handing it the buffer
        // would move the others each time and leave it holding their room.
        if self.data.len() - own.len() > own.len() {
            let own = own.to_vec();
            self.start = Some(end);
            return Some(Coded::new(mark, own));
        }
        self.start = Some(0);
        let mut rest = Vec::with_capacity(self.data.len());
        rest.extend_from_slice(self.data.get(end..)?);
        let mut data = std::mem::replace(&mut self.data, rest);
        data.truncate(end);
        data.drain(..start);
        self.gone += end as u64;
        self.searched = self.searched.saturating_sub(end);
        Some(Coded::new(mark, data))
    }

    /// Forgets the packets before the one that holds the stream's byte `at`.
    fn leave_marks(&mut self, at: u64) {
        while self.marks.get(1).is_some_and(|m| m.at <= at) {
            self.marks.pop_front();
        }
    }

    /// The packet that holds the stream's byte `at`, its times given once.
    fn mark(&mut self, at: u64) -> Mark {
        self.leave_marks(at);
        let own = self.marks.front_mut();
        Mark {
            at,
            offset: own.as_ref().map_or(0, |m| m.offset),
            pts: own.as_ref().and_then(|m| m.pts),
            dts: own.and_then(|m| {
                m.pts = None;
                m.dts.take()
            }),
        }
    }
}

/// How many places are searched for a start code at once.
const BLOCK: usize = 32;

/// Where the next start code (00 00 01 and a byte) in `data` from `from` on is, and its byte.
pub(super) fn next_code(data: &[u8], from: usize) -> Option<(usize, u8)> {
    let mut at = from;
    // Every place of a block at once, which compilers turn into vector instructions.
    while let Some(block) = data
        .get(at..)
        .and_then(|d| d.first_chunk::<{ BLOCK + 2 }>())
    {
        let (first, second, third) = (block.iter(), block.iter().skip(1), block.iter().skip(2));
        let found = first
            .zip(second)
            .zip(third)
            .fold(false, |found, ((&a, &b), &c)| {
                found | (a | b | (c ^ 1) == 0)
            });
        if found {
            break;
        }
        at += BLOCK;
    }
    let rest = data.get(at..)?;
    rest.windows(4)
        .enumerate()
        .find_map(|(skip, window)| match *window {
            [0, 0, 1, code] => Some((at + skip, code)),
            _ => None,
        })
}

/// One coded picture: a frame or a field.
pub(super) struct Coded {
    pub(super) picture: Picture,
    /// 1 I, 2 P, 3 B.
    pub(super) kind: u8,
    /// Its place in its group's order of showing.
    pub(super) reference: u16,
    /// 1 a top field, 2 a bottom field, 3 a frame.
    pub(super) structure: u8,
    pub(super) repeat: bool,
    pub(super) top_first: bool,
    /// Whether what follows it starts in the packet its header does.
    pub(super) shared: bool,
}

impl Coded {
    fn new(mark: Mark, data: Vec<u8>) -> Self {
        let mut coded = Self {
            picture: Picture {
                offset: mark.offset,
                pts: mark.pts,
                dts: mark.dts,
                keyframe: false,
                data: Vec::new(),
            },
            kind: 0,
            reference: 0,
            structure: 3,
            repeat: false,
            top_first: false,
            shared: false,
        };
        let mut at = 0;
        let mut header = false;
        while let Some((code_at, code)) = next_code(&data, at) {
            at = code_at + 4;
            let body = data.get(at..).unwrap_or_default();
            match (code, body) {
                (PICTURE, [a, b, ..]) => {
                    header = true;
                    coded.reference = u16::from(*a) << 2 | u16::from(b >> 6);
                    coded.kind = b >> 3 & 7;
                }
                // The picture coding extension (ITU-T H.262, 6.2.3.1).
                (EXTENSION, [a, _, c, d, ..]) if header && a >> 4 == 8 => {
                    coded.structure = c & 3;
                    coded.top_first = d & 0x80 != 0;
                    coded.repeat = d & 2 != 0;
                    break;
                }
                (code, _) if SLICES.contains(&code) => break,
                _ => {}
            }
        }
        coded.picture.keyframe = coded.kind == 1;
        coded.picture.data = data;
        coded
    }

    pub(super) fn is_field(&self) -> bool {
        matches!(self.structure, 1 | 2)
    }

    /// Whether `second` is the other field of this one's frame.
    pub(super) fn pairs_with(&self, second: &Self) -> bool {
        self.is_field()
            && self.structure ^ second.structure == 3
            && self.reference == second.reference
    }
}
