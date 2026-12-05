//! Finding pages by granule position without reading the whole file: bisection over byte
//! offsets for a seek, and a walk back from the end for the last granule, which gives a stream's
//! length (RFC 3533, 6: granule positions rise through a logical stream).

use pieria_core::{Error, Source};

use crate::page::MAX_PAGE_LEN;
use crate::pages::PageReader;

/// Where reading should resume for stream `serial` to reach granule position `target`: the
/// start of the last page of the stream between `start` and `end` whose granule position is
/// below `target`, or `start` if there is none. Packets that end on that page end at or before
/// `target`, and the ones after it carry on from its granule position, so a decoder that needs
/// a packet of history before its first output (as Vorbis does) has one there; the first
/// piece on the page, the end of a packet begun earlier, is dropped by the reader.
///
/// Bisection reads a few pages at each of about log2((end − start) / page length) offsets.
pub fn seek_granule<S: Source + ?Sized>(
    source: &S,
    serial: u32,
    target: u64,
    start: u64,
    end: u64,
) -> Result<u64, Error> {
    let (mut lo, mut hi, mut best) = (start, end, start);
    let mut pages = PageReader::new(source, start);
    pages.stop_at(end);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        pages.seek(mid);
        let found = loop {
            match pages.next_page()? {
                None => break None,
                Some((at, _)) if at >= hi => break None,
                Some((at, p)) if p.serial == serial && p.granule.is_some() => {
                    break Some((at, p.len() as u64, p.granule.unwrap_or(0)));
                }
                Some(_) => {}
            }
        };
        match found {
            Some((at, len, granule)) if granule < target => {
                best = at;
                lo = at + len;
            }
            _ => hi = mid,
        }
    }
    Ok(best)
}

/// The last page of stream `serial` that has a granule position, at or after byte `start` and
/// before `end`: its granule position and where it starts. Looks back from `end` a stretch at a
/// time, so only the end of the file is read when the stream lasts to it.
pub fn last_granule<S: Source + ?Sized>(
    source: &S,
    serial: u32,
    start: u64,
    end: u64,
) -> Result<Option<(u64, u64)>, Error> {
    let stretch = 2 * MAX_PAGE_LEN as u64;
    let mut until = end;
    let mut pages = PageReader::new(source, start);
    while until > start {
        let from = until.saturating_sub(stretch).max(start);
        pages.seek(from);
        let mut last = None;
        while let Some((at, page)) = pages.next_page()? {
            if at >= until {
                break;
            }
            if let (true, Some(granule)) = (page.serial == serial, page.granule) {
                last = Some((granule, at));
            }
        }
        if last.is_some() {
            return Ok(last);
        }
        until = from;
    }
    Ok(None)
}

/// Where the chained link whose logical streams are `serials` ends, between `start`, where it
/// starts, and `end`: the start of the first page after it that belongs to none of them, or
/// `end` if there's none. Found by bisection, as a link's pages come before the next link's
/// (RFC 3533, 4); a later link reusing one of the serial numbers would hide where it starts.
pub fn link_end<S: Source + ?Sized>(
    source: &S,
    serials: &[u32],
    start: u64,
    end: u64,
) -> Result<u64, Error> {
    let (mut lo, mut hi, mut found) = (start, end, end);
    let mut pages = PageReader::new(source, start);
    pages.stop_at(end);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        pages.seek(mid);
        match pages.next_page()? {
            Some((at, page)) if serials.contains(&page.serial) => lo = at + page.len() as u64,
            Some((at, _)) => {
                // No page starts between `mid` and `at`, so the link ends at `at` or before.
                found = found.min(at);
                hi = mid;
            }
            None => hi = mid,
        }
    }
    Ok(found)
}
