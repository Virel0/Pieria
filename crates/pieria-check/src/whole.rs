//! Whether a file holds all that it says it does: one that was cut off, or whose chain of parts
//! breaks, may be read as a shorter film that is whole.

use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_mkv::Matroska;
use pieria_mp4::Movie;
use pieria_probe::Container;

use crate::bounded::Bounded;
use crate::listen::source_failed;
use crate::report::Reason;

/// Why not all of the file is there, if its container says so. A transport or program stream, and
/// most files of one stream, don't say how long they should be. Fails only as the source does.
pub(crate) fn lacks<S: Source + ?Sized>(
    source: &Bounded<'_, S>,
    container: Container,
    mkv: Option<&Matroska>,
    movie: Option<&Movie>,
    limits: &Limits,
) -> Result<Option<Reason>, Error> {
    let size = source.size().unwrap_or(u64::MAX);
    let over = match container {
        Container::Matroska | Container::WebM => {
            let end = mkv.and_then(Matroska::segment_end);
            return Ok(end.filter(|&end| end > size).map(|_| Reason::Missing));
        }
        Container::Mp4 | Container::QuickTime => match atoms(source, size, limits) {
            // Tables at one place name every sample, whatever lies between them.
            Err(Error::Invalid { .. }) if movie.is_some_and(|m| !m.fragmented) => Ok(false),
            over => over,
        },
        Container::Avi => pieria_avi::read(source, limits).map(|avi| avi.cut_short),
        _ => return Ok(None),
    };
    match over {
        Ok(over) => Ok(over.then_some(Reason::Missing)),
        Err(e) => source_failed(source.stopped(), e).map(Some),
    }
}

/// Whether the last of an MP4 file's atoms ends past its `size`; an error if they don't follow on
/// one another (ISO/IEC 14496-12, section 4.2).
fn atoms<S: Source + ?Sized>(source: &S, size: u64, limits: &Limits) -> Result<bool, Error> {
    let mut at = 0u64;
    let mut count = 0;
    while at < size {
        count += 1;
        limits.elements(count, at)?;
        let mut head = [0; 8];
        if size - at < 8 {
            return Ok(true);
        }
        read_exact_at(source, at, &mut head)?;
        let [a, b, c, d, kind @ ..] = head;
        let broken = Error::Invalid {
            at,
            what: "no atom where the one before ends",
        };
        if !kind
            .iter()
            .all(|&k| (b' '..=b'~').contains(&k) || k == 0xA9)
        {
            return Err(broken);
        }
        let length = match u32::from_be_bytes([a, b, c, d]) {
            // To the end of the file.
            0 => return Ok(false),
            1 => {
                let mut long = [0; 8];
                read_exact_at(source, at.saturating_add(8), &mut long)?;
                u64::from_be_bytes(long)
            }
            length => u64::from(length),
        };
        if length < 8 {
            return Err(broken);
        }
        at = at.saturating_add(length);
    }
    Ok(at > size)
}

#[cfg(test)]
mod tests;
