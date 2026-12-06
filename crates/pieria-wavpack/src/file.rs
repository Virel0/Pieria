//! Reading WavPack's own files, a run of blocks with tags or other data around them (the
//! document's section 1.0), and Matroska's blocks, which hold a frame's blocks with their
//! headers cut down (`docs/observations/wavpack-blocks.md`).

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source, read_exact_at};

use crate::decoder::{Decoder, Frame};
use crate::header::{HEADER, Header, flag};

/// How far ahead to look for the next block's marker past data that isn't one.
const SEARCH: usize = 64 * 1024;

/// Decodes every frame of the WavPack file in `source`, calling `each` with it in order until
/// the file ends or `each` says to stop, within `limits`. Data between blocks is stepped over;
/// a block that doesn't decode is stepped over with the rest of its frame, and a file in which
/// none decodes gives the first block's error. Gives the frames decoded.
pub fn each_frame<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    mut each: impl FnMut(&Frame<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<u64, Error> {
    let mut decoder = Decoder::new(*limits);
    let mut tally = Tally::default();
    walk(source, limits, |header, body| {
        let decoded = decoder.block(header, body);
        tally.frame(decoded, &mut each)
    })?;
    tally.verdict()
}

/// Frames handed on, and the first error of a block that didn't decode.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    decoded: u64,
    first_error: Option<Error>,
}

impl Tally {
    /// Hands a block's frame, if it completed one, to `each`; keeps a damaged block's error,
    /// and gives up on what Pieria can't go on past.
    pub(crate) fn frame<'a>(
        &mut self,
        decoded: Result<Option<Frame<'a>>, Error>,
        each: &mut impl FnMut(&Frame<'a>) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        match decoded {
            Ok(Some(frame)) => {
                self.decoded += 1;
                each(&frame)
            }
            Ok(None) => Ok(ControlFlow::Continue(())),
            Err(e @ (Error::TooLarge { .. } | Error::Unsupported { .. } | Error::Read { .. })) => {
                Err(e)
            }
            Err(e) => {
                self.first_error.get_or_insert(e);
                Ok(ControlFlow::Continue(()))
            }
        }
    }

    /// The frames decoded, or the first error where none did.
    pub(crate) fn verdict(self) -> Result<u64, Error> {
        match self.first_error {
            Some(e) if self.decoded == 0 => Err(e),
            _ => Ok(self.decoded),
        }
    }
}

/// Calls `each` with every block of the file in `source`, its header and body, in order, until
/// the file ends or `each` says to stop, stepping over data that isn't a block.
pub(crate) fn walk<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    mut each: impl FnMut(&Header, &[u8]) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let mut body = Vec::new();
    let mut head = [0u8; HEADER];
    let mut at = 0u64;
    while let Some(start) = next_block(source, at, &mut head)? {
        let header = match Header::parse(&head) {
            Ok(h) => h,
            Err(e @ Error::Unsupported { .. }) => return Err(e),
            Err(_) => {
                at = start + 1;
                continue;
            }
        };
        let size = limits.allocation((header.size - HEADER) as u64, start)?;
        body.resize(size, 0);
        if read_exact_at(source, start + HEADER as u64, &mut body).is_err() {
            break;
        }
        at = start + header.size as u64;
        if each(&header, &body)?.is_break() {
            break;
        }
    }
    Ok(())
}

/// Where the next block's marker is, from `at` on, its header read into `head`; `None` at the
/// end of the file.
fn next_block<S: Source + ?Sized>(
    source: &S,
    mut at: u64,
    head: &mut [u8; HEADER],
) -> Result<Option<u64>, Error> {
    if read_at(source, at, head)? < HEADER {
        return Ok(None);
    }
    if head.starts_with(b"wvpk") {
        return Ok(Some(at));
    }
    let mut window = vec![0u8; SEARCH];
    loop {
        let got = read_at(source, at, &mut window)?;
        let seen = window.get(..got).unwrap_or_default();
        if let Some(i) = seen.windows(4).position(|w| w == b"wvpk") {
            let start = at + i as u64;
            return Ok((read_at(source, start, head)? == HEADER).then_some(start));
        }
        if got < SEARCH {
            return Ok(None);
        }
        at += (SEARCH - 3) as u64;
    }
}

/// Reads what there is at `at` into `buf`, up to its length.
fn read_at<S: Source + ?Sized>(source: &S, at: u64, buf: &mut [u8]) -> Result<usize, Error> {
    let mut got = 0;
    while let Some(rest) = buf.get_mut(got..).filter(|r| !r.is_empty()) {
        let offset = at + got as u64;
        match source.read_at(offset, rest) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(Error::Read {
                    at: offset,
                    kind: e.kind(),
                });
            }
        }
    }
    Ok(got)
}

/// The blocks of a Matroska block of a WavPack track whose codec private data gives `version`:
/// the samples per channel once, then for each block its flags and checksum, its size where
/// the frame has more than one block, and its sub-blocks.
pub fn matroska_blocks(
    data: &[u8],
    version: u16,
) -> impl Iterator<Item = Result<(Header, &[u8]), Error>> {
    let mut rest = data;
    let mut samples = None;
    let mut done = false;
    std::iter::from_fn(move || {
        if done || rest.is_empty() {
            return None;
        }
        let item = next_matroska(&mut rest, &mut samples, version);
        done = item.as_ref().map_or(true, |(h, _)| h.last());
        Some(item)
    })
}

fn next_matroska<'a>(
    rest: &mut &'a [u8],
    samples: &mut Option<u32>,
    version: u16,
) -> Result<(Header, &'a [u8]), Error> {
    let cut = || Error::Truncated { at: 0 };
    let word = |rest: &mut &[u8]| {
        let (w, after) = rest.split_first_chunk::<4>().ok_or_else(cut)?;
        *rest = after;
        Ok::<u32, Error>(u32::from_le_bytes(*w))
    };
    let n = match samples {
        Some(n) => *n,
        None => *samples.insert(word(rest)?),
    };
    let flags = word(rest)?;
    let crc = word(rest)?;
    let single = flags & (flag::INITIAL | flag::FINAL) == flag::INITIAL | flag::FINAL;
    let body = if single {
        std::mem::take(rest)
    } else {
        let size = word(rest)? as usize;
        let (body, after) = rest.split_at_checked(size).ok_or_else(cut)?;
        *rest = after;
        body
    };
    let header = Header {
        size: HEADER + body.len(),
        version,
        block_index: 0,
        total_samples: None,
        samples: n,
        flags,
        crc,
    };
    Ok((header, body))
}

#[cfg(test)]
mod tests;
