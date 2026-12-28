//! Saying what a file really is, for a host to look at before it keeps one: what its bytes are,
//! and whether that fits its name.
//!
//! [`identify`] reports facts and decides nothing (`docs/decisions/identify.md`): it knows no
//! malware and calls nothing safe. It takes the containers Pieria reads from
//! [`pieria_probe::probe`] and tells other files by their formats' signatures.

#![forbid(unsafe_code)]

mod kind;
mod part;
mod report;
mod search;
mod signature;
mod text;
mod zip;

use pieria_core::{Error, Limits, Source};
use pieria_probe::probe;

pub use kind::{Group, Kind};
pub use report::{Depth, Report, SCHEMA};

use part::Part;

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
    let mut found = find(source, size, depth, limits)?;
    let extension = extension.and_then(usable);
    let named = extension.as_deref();
    // Most scripts sign nowhere: a system runs them by their name.
    if found.kind == Kind::Text && named.and_then(|e| Kind::Script.fits(e)) == Some(true) {
        found.kind = Kind::Script;
    }
    let (problem, unsupported) = match found.error {
        Some(e @ Error::Unsupported { .. }) => (None, Some(e.to_string())),
        e => (e.map(|e| e.to_string()), None),
    };
    Ok(Report {
        schema: SCHEMA,
        read: depth,
        size,
        kind: found.kind,
        group: found.kind.group(),
        extension_group: named.and_then(kind::claimed),
        extension_fits: named.and_then(|e| found.kind.fits(e)),
        extension,
        problem,
        unsupported,
    })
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
    let media = matches!(signed, Kind::Unknown) || signed.group() == Group::Media;
    if !media {
        return Ok(Found {
            kind: signed,
            error: None,
        });
    }
    let error = match probe(source, limits) {
        Ok(report) => {
            return Ok(Found {
                kind: kind::of_container(report.container),
                error: None,
            });
        }
        Err(e @ Error::Read { .. }) => return Err(e),
        Err(e) => e,
    };
    if signed != Kind::Unknown {
        // The probe reads none of these.
        let foreign = matches!(
            signed,
            Kind::Mp4Segment | Kind::VideoStream | Kind::Asf | Kind::Flv | Kind::Ivf
        );
        return Ok(Found {
            kind: signed,
            error: (!foreign).then_some(error),
        });
    }
    let start = search::media(source, size, depth, limits)?;
    let kind = match start {
        Some(at) => probe(&Part::new(source, at, size), limits)
            .map_or(Kind::Unknown, |r| kind::of_container(r.container)),
        None => Kind::Unknown,
    };
    Ok(Found { kind, error: None })
}

#[cfg(test)]
mod tests;
