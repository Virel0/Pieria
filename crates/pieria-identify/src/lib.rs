//! Saying what a file really is, for a host to look at before it keeps one: what its bytes are,
//! whether that fits its name, whether a media file is all there, what in one belongs to none
//! of its streams, what its attachments are, and what a text subtitle holds besides its text.
//!
//! [`identify`] reports facts and decides nothing (`docs/decisions/identify.md`): it knows no
//! malware and calls nothing safe. It takes the containers Pieria reads from
//! [`pieria_probe::probe`] and tells other files by their formats' signatures.

#![forbid(unsafe_code)]

mod attached;
mod frames;
mod kind;
mod part;
mod report;
mod search;
mod signature;
mod stray;
#[cfg(test)]
mod testing;
mod text;
mod timed;
mod whole;
mod zip;

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Codec, probe};

pub use kind::{Group, Kind};
pub use report::{
    Attached, Block, Command, Depth, Empty, Place, Report, SCHEMA, StreamEnd, Stretch, Text, Whole,
};

use part::Part;
use stray::Stray;

/// Says what the file in `source` is, reading as much of it as `depth` says, within `limits`.
/// `extension` is its name's, without the dot. Only a source that can't be read, or doesn't
/// know its size, is an error: anything else is something to report.
pub fn identify<S: Source + ?Sized>(
    source: &S,
    extension: Option<&str>,
    depth: Depth,
    limits: &Limits,
) -> Result<Report, Error> {
    let size = source.size().ok_or(Error::Unsupported {
        at: 0,
        what: "a source of unknown length",
    })?;
    let Found {
        mut kind,
        mut error,
        media,
    } = find(source, size, depth, limits)?;
    let extension = extension.and_then(usable);
    let named = extension.as_deref();
    // Most scripts sign nowhere: a system runs them by their name.
    if kind == Kind::Text && named.and_then(|e| Kind::Script.fits(e)) == Some(true) {
        kind = Kind::Script;
    }
    let (mut whole, mut unaccounted, mut empty, mut attachments) = (None, None, None, None);
    if let Some((at, report)) = &media {
        let file = Part::new(source, *at, size);
        let mut stray = Stray::new(&file, *at, depth, limits);
        let found = whole::whole(&file, report, depth, limits, &mut stray);
        whole = checked(found, &mut error)?.flatten();
        // Uncompressed sound has long silences.
        if !report.streams.iter().any(|s| s.codec == Codec::Pcm) {
            empty = Some(stray.empty()?);
        }
        if whole.is_some() {
            let mut before = Stray::new(source, 0, depth, limits);
            before.block(Place::Before, stray::tags_end(source, 0)?.min(*at), *at)?;
            unaccounted = Some([before.blocks(), stray.blocks()].concat());
        }
        let found = attached::attachments(&file, report, limits);
        attachments = checked(found, &mut error)?;
    } else if matches!(kind, Kind::Unknown) || kind.group() == Group::Media {
        // What a download has yet to fill in is often what the probe needed.
        empty = Some(Stray::new(source, 0, depth, limits).empty()?);
    }
    let claimed = named.and_then(kind::claimed);
    let text = timed::text(source, kind, claimed, depth)?;
    let (problem, unsupported) = match error {
        Some(e @ Error::Unsupported { .. }) => (None, Some(e.to_string())),
        e => (e.map(|e| e.to_string()), None),
    };
    Ok(Report {
        schema: SCHEMA,
        read: depth,
        size,
        kind,
        group: kind.group(),
        extension_group: claimed,
        extension_fits: named.and_then(|e| kind.fits(e)),
        extension,
        problem,
        unsupported,
        whole,
        unaccounted,
        empty,
        attachments,
        text,
    })
}

/// What a check found; where the file stopped it, `None`, and why in `error`. Only a source that
/// can't be read is an error.
fn checked<T>(found: Result<T, Error>, error: &mut Option<Error>) -> Result<Option<T>, Error> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(e @ Error::Read { .. }) => Err(e),
        Err(e) => {
            error.get_or_insert(e);
            Ok(None)
        }
    }
}

/// A name's extension as it's compared and reported, where it's one: a few letters and digits.
fn usable(extension: &str) -> Option<String> {
    let fits = (1..=16).contains(&extension.len());
    (fits && extension.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| extension.to_ascii_lowercase())
}

/// What a file is, and how its container's reader did.
struct Found {
    kind: Kind,
    /// Why the reader couldn't describe it.
    error: Option<Error>,
    /// Where the media in it starts, and what the probe says of it.
    media: Option<(u64, pieria_probe::Report)>,
}

impl Found {
    fn other(kind: Kind, error: Option<Error>) -> Self {
        Self {
            kind,
            error,
            media: None,
        }
    }

    fn media(at: u64, report: pieria_probe::Report) -> Self {
        Self {
            kind: kind::of_container(report.container),
            error: None,
            media: Some((at, report)),
        }
    }
}

/// Finds what `source` is: by the signature of a file that isn't media, else by the probe, and
/// where neither knows the file's start, by looking for media further in.
fn find<S: Source + ?Sized>(
    source: &S,
    size: u64,
    depth: Depth,
    limits: &Limits,
) -> Result<Found, Error> {
    let signed = signature::detect(source, limits)?;
    if signed != Kind::Unknown && signed.group() != Group::Media {
        return Ok(Found::other(signed, None));
    }
    let error = match probe(source, limits) {
        Ok(report) => return Ok(Found::media(0, report)),
        Err(e @ Error::Read { .. }) => return Err(e),
        Err(e) => e,
    };
    if signed != Kind::Unknown {
        // The probe reads none of these.
        let foreign = matches!(
            signed,
            Kind::Mp4Segment | Kind::VideoStream | Kind::Asf | Kind::Flv | Kind::Ivf
        );
        return Ok(Found::other(signed, (!foreign).then_some(error)));
    }
    Ok(match search::media(source, size, depth, limits)? {
        Some((at, report)) => Found::media(at, report),
        None => Found::other(Kind::Unknown, None),
    })
}

#[cfg(test)]
mod tests;
