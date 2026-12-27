//! Finding a file's segment and the top-level elements in it (RFC 9559, section 4.5).
//!
//! The segment's children are walked by their headers alone up to the first cluster (further, if
//! the info or the track list hasn't turned up yet). What's needed is then read; clusters and
//! everything else are stepped over by their size. What the walk doesn't reach, such as cues
//! and tags written after the clusters, or anything behind a cluster of unknown size (a live
//! recording), is found through the seek head's positions instead.

use pieria_core::{Error, Limits, Source};

use crate::ebml::{Header, as_u64, children, read_body, read_header, uint};
use crate::{Matroska, attachments, chapters, header, ids, info, tags, tracks};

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
    let chapters = match found.chapters {
        Some(h) => chapters::parse(&read_body(source, &h, limits)?, h.data_at, limits)?,
        None => Vec::new(),
    };
    let tags = match found.tags {
        Some(h) => tags::parse(&read_body(source, &h, limits)?, h.data_at, limits)?,
        None => Vec::new(),
    };
    let attachments = match found.attachments {
        Some(h) => attachments::list(source, &h, limits)?,
        None => Vec::new(),
    };
    let info_body = read_body(source, &info, limits)?;
    let about = info::about(&info_body, info.data_at)?;
    Ok(Matroska {
        doc_type,
        doc_type_version,
        info: info::parse(&info_body, info.data_at)?,
        title: about.title,
        date_utc_ns: about.date_utc_ns,
        segment_uuid: about.segment_uuid,
        prev_uuid: about.prev_uuid,
        next_uuid: about.next_uuid,
        tracks: tracks::parse(&read_body(source, &tracks, limits)?, tracks.data_at, limits)?,
        chapters,
        attachments,
        tags,
        segment_at: segment.data_at,
        segment_end: segment.end(),
        first_cluster: found.first_cluster,
        cues: found.cues,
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
    cues: Option<Header>,
    chapters: Option<Header>,
    attachments: Option<Header>,
    tags: Option<Header>,
    /// Where the first cluster's header starts.
    first_cluster: Option<u64>,
}

impl Found {
    /// Where an element with `id` goes, if it's one this reader needs.
    fn slot(&mut self, id: u32) -> Option<&mut Option<Header>> {
        match id {
            ids::INFO => Some(&mut self.info),
            ids::TRACKS => Some(&mut self.tracks),
            ids::CUES => Some(&mut self.cues),
            ids::CHAPTERS => Some(&mut self.chapters),
            ids::ATTACHMENTS => Some(&mut self.attachments),
            ids::TAGS => Some(&mut self.tags),
            _ => None,
        }
    }
}

/// Walks the segment's children up to the first cluster (or until the info and the track list
/// are found, if they come later), then turns to the seek heads for the rest.
fn walk<S: Source + ?Sized>(source: &S, segment: &Header, limits: &Limits) -> Result<Found, Error> {
    let end = segment.end().or(source.size()).unwrap_or(u64::MAX);
    let mut found = Found::default();
    let mut seeks = Vec::new();
    let mut at = segment.data_at;
    let mut step = 0;
    while at < end {
        step += 1;
        limits.elements(step, at)?;
        let header = match read_header(source, at) {
            // A segment of unknown size ends where the file does, even inside an element's
            // header, as in a file whose writing stopped part way.
            Err(Error::Truncated { .. }) if segment.size.is_none() => break,
            other => other?,
        };
        if header.id == ids::CLUSTER {
            found.first_cluster.get_or_insert(at);
            if found.info.is_some() && found.tracks.is_some() {
                break;
            }
        }
        if header.id == ids::SEEK_HEAD {
            seeks.extend(seek_head(source, &header, segment, limits)?);
        } else if let Some(slot) = found.slot(header.id) {
            slot.get_or_insert(header);
        }
        match header.end() {
            Some(next) => at = next,
            None => break,
        }
    }
    // A seek head may point at a second one; that one is followed, and no further.
    let second: Vec<u64> = seeks
        .iter()
        .filter(|(id, _)| *id == ids::SEEK_HEAD)
        .map(|(_, at)| *at)
        .collect();
    for at in second {
        match sought(source, ids::SEEK_HEAD, at) {
            Ok(header) if cut(source, &header) => {}
            Err(Error::Truncated { .. }) => {}
            header => seeks.extend(seek_head(source, &header?, segment, limits)?),
        }
    }
    for (id, position) in seeks {
        if let Some(slot) = found.slot(id)
            && slot.is_none()
        {
            *slot = match sought(source, id, position) {
                Ok(header) if needed(id) || !cut(source, &header) => Some(header),
                Err(e) if needed(id) || !matches!(e, Error::Truncated { .. }) => return Err(e),
                _ => None,
            };
        }
    }
    Ok(found)
}

/// Whether nothing can be read without the element. A file cut short, as a download that
/// stopped, has lost what its seek head says comes last; it reads without the others.
fn needed(id: u32) -> bool {
    matches!(id, ids::INFO | ids::TRACKS)
}

/// Whether the file ends before the element does.
fn cut<S: Source + ?Sized>(source: &S, header: &Header) -> bool {
    matches!((header.end(), source.size()), (Some(end), Some(size)) if end > size)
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
