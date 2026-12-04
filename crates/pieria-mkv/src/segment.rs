//! Finding a file's segment and the top-level elements in it (RFC 9559, section 4.5).
//!
//! The segment's children are walked by their headers alone until the info and the track list
//! are found. Those two are read whole; clusters and everything else are stepped over by their
//! size. A cluster of unknown size (a live recording) can't be stepped over, so then, as for
//! anything the walk doesn't reach, the seek head's positions are used instead.

use pieria_core::{Error, Limits, Source};

use crate::ebml::{Header, as_u64, children, read_body, read_header, uint};
use crate::{Matroska, header, ids, info, tracks};

pub(crate) fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Matroska, Error> {
    let head = read_header(source, 0)?;
    if head.id != ids::EBML {
        return Err(Error::Invalid {
            at: 0,
            what: "not an EBML file",
        });
    }
    let (doc_type, doc_type_version) =
        header::parse(&read_body(source, &head, limits)?, head.data_at)?;
    let segment = find_segment(source, &head, limits)?;
    let found = walk(source, &segment, limits)?;
    let info = found
        .info
        .ok_or(missing(segment.data_at, "no segment information"))?;
    let tracks = found
        .tracks
        .ok_or(missing(segment.data_at, "no track list"))?;
    Ok(Matroska {
        doc_type,
        doc_type_version,
        info: info::parse(&read_body(source, &info, limits)?, info.data_at)?,
        tracks: tracks::parse(&read_body(source, &tracks, limits)?, tracks.data_at, limits)?,
    })
}

/// The segment after the EBML header, stepping over any void elements between them.
fn find_segment<S: Source + ?Sized>(
    source: &S,
    head: &Header,
    limits: &Limits,
) -> Result<Header, Error> {
    let mut at = end_of(head)?;
    for step in 1.. {
        limits.elements(step, at)?;
        let header = read_header(source, at)?;
        match header.id {
            ids::SEGMENT => return Ok(header),
            ids::VOID => at = end_of(&header)?,
            _ => {
                return Err(Error::Invalid {
                    at,
                    what: "something other than a segment after the EBML header",
                });
            }
        }
    }
    Err(missing(at, "no segment"))
}

/// The top-level elements this reader needs, by their headers.
#[derive(Default)]
struct Found {
    info: Option<Header>,
    tracks: Option<Header>,
}

/// Walks the segment's children until the info and the track list are found, then turns to
/// the seek head for whichever the walk couldn't reach.
fn walk<S: Source + ?Sized>(source: &S, segment: &Header, limits: &Limits) -> Result<Found, Error> {
    let end = segment.end().or(source.size()).unwrap_or(u64::MAX);
    let mut found = Found::default();
    let mut seeks = Vec::new();
    let mut at = segment.data_at;
    let mut step = 0;
    while at < end && (found.info.is_none() || found.tracks.is_none()) {
        step += 1;
        limits.elements(step, at)?;
        let header = read_header(source, at)?;
        match header.id {
            ids::INFO => found.info = found.info.or(Some(header)),
            ids::TRACKS => found.tracks = found.tracks.or(Some(header)),
            ids::SEEK_HEAD => seeks.extend(seek_head(source, &header, segment, limits)?),
            _ => {}
        }
        match header.end() {
            Some(next) => at = next,
            None => break,
        }
    }
    for (id, position) in seeks {
        let slot = match id {
            ids::INFO => &mut found.info,
            ids::TRACKS => &mut found.tracks,
            _ => continue,
        };
        if slot.is_none() {
            *slot = Some(sought(source, id, position)?);
        }
    }
    Ok(found)
}

/// The header of the element a seek head entry points at, which must be the one it names.
fn sought<S: Source + ?Sized>(source: &S, id: u32, at: u64) -> Result<Header, Error> {
    let header = read_header(source, at)?;
    if header.id != id {
        return Err(Error::Invalid {
            at,
            what: "a seek head entry pointing at a different element",
        });
    }
    Ok(header)
}

/// The seek head's entries: each top-level element ID with its position in the file.
fn seek_head<S: Source + ?Sized>(
    source: &S,
    header: &Header,
    segment: &Header,
    limits: &Limits,
) -> Result<Vec<(u32, u64)>, Error> {
    let body = read_body(source, header, limits)?;
    let mut entries = Vec::new();
    for seek in children(&body, header.data_at) {
        let seek = seek?;
        if seek.id != ids::SEEK {
            continue;
        }
        limits.elements(as_u64(entries.len()).saturating_add(1), seek.at)?;
        let (mut id, mut position) = (None, None);
        for child in children(seek.body, seek.at) {
            let child = child?;
            match child.id {
                ids::SEEK_ID => id = u32::try_from(uint(child.body, child.at)?).ok(),
                ids::SEEK_POSITION => position = Some(uint(child.body, child.at)?),
                _ => {}
            }
        }
        if let (Some(id), Some(position)) = (id, position) {
            let at = segment
                .data_at
                .checked_add(position)
                .ok_or(Error::Invalid {
                    at: seek.at,
                    what: "a seek position past any possible file",
                })?;
            entries.push((id, at));
        }
    }
    Ok(entries)
}

fn end_of(header: &Header) -> Result<u64, Error> {
    header.end().ok_or(Error::Invalid {
        at: header.data_at,
        what: "an element of unknown size that has to be stepped over",
    })
}

fn missing(at: u64, what: &'static str) -> Error {
    Error::Invalid { at, what }
}

#[cfg(test)]
mod tests;
