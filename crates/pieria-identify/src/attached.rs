//! The files attached to a media file and its cover pictures: what each is by its own bytes,
//! next to the type and the name the file gives it.

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Container, Report};

use crate::kind::Kind;
use crate::part::Part;
use crate::report::Attached;
use crate::{signature, usable};

/// The most looked at.
const MOST: usize = 1000;

/// The attachments and pictures of the file in `source`, which the probe describes as `report`.
pub(crate) fn attachments<S: Source + ?Sized>(
    source: &S,
    report: &Report,
    limits: &Limits,
) -> Result<Vec<Attached>, Error> {
    if report.attachments.is_empty() {
        return Ok(Vec::new());
    }
    let mut kinds = Vec::new();
    if matches!(report.container, Container::Matroska | Container::WebM) {
        for a in pieria_mkv::read(source, limits)?
            .attachments
            .iter()
            .take(MOST)
        {
            let end = a.data_at().saturating_add(a.size);
            let data = Part::new(source, a.data_at(), end);
            kinds.push(signature::detect(&data, limits)?);
        }
    } else {
        for p in pieria_probe::tags::pictures(source, limits)?
            .iter()
            .take(MOST)
        {
            kinds.push(signature::detect(&p.head[..], limits)?);
        }
    }
    let listed = report.attachments.iter().zip(kinds);
    Ok(listed.map(|(a, kind)| described(a, kind)).collect())
}

fn described(a: &pieria_probe::Attachment, kind: Kind) -> Attached {
    // A picture's description is no file name.
    let extension = a.name.rsplit_once('.').and_then(|(_, e)| usable(e));
    Attached {
        index: a.index,
        name: a.name.clone(),
        claimed_type: a.media_type.clone(),
        size: a.size,
        kind,
        group: kind.group(),
        type_fits: kind.fits_type(&a.media_type),
        extension_fits: extension.and_then(|e| kind.fits(&e)),
    }
}

#[cfg(test)]
mod tests;
