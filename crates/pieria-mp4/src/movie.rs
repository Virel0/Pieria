//! The file's top level and its movie atom (QuickTime File Format, "Movie atoms").

use pieria_core::{Error, Limits, Source};

use crate::atom::{FourCc, Header, Reader, children, read_body, read_header};
use crate::fragments::{self, FragmentDefaults};
use crate::gapless::{self, Gapless};
use crate::track::{self, Track};

/// What an MP4 or QuickTime file holds, as far as Pieria reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Movie {
    /// The file type's major brand (`isom`, `mp42`, `qt  `…), if it has a file type atom.
    pub major_brand: Option<FourCc>,
    /// The brands the file says it's compatible with.
    pub compatible_brands: Vec<FourCc>,
    /// Ticks per second of the movie's own time.
    pub timescale: u32,
    /// How long the movie lasts, in its ticks.
    pub duration: u64,
    /// Whether the samples come in fragments after the movie atom (fragmented MP4).
    pub fragmented: bool,
    /// The tracks, in the order the file lists them.
    pub tracks: Vec<Track>,
    /// What each track's fragments default to, from the movie extends atom.
    pub fragment_defaults: Vec<FragmentDefaults>,
    /// The encoder's priming and padding, from Apple's `iTunSMPB` note in the movie's user
    /// data, if it has one.
    pub gapless: Option<Gapless>,
}

pub(crate) fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Movie, Error> {
    let (ftyp, moov) = top_level(source, limits)?;
    let (major_brand, compatible_brands) = match ftyp {
        Some(header) => brands(&read_body(source, &header, limits)?, header.data_at)?,
        None => (None, Vec::new()),
    };
    let moov = moov.ok_or(Error::Invalid {
        at: 0,
        what: "no movie atom",
    })?;
    let body = read_body(source, &moov, limits)?;
    let mut movie = Movie {
        major_brand,
        compatible_brands,
        timescale: 0,
        duration: 0,
        fragmented: false,
        tracks: Vec::new(),
        fragment_defaults: Vec::new(),
        gapless: None,
    };
    let mut header_seen = false;
    for child in children(&body, moov.data_at) {
        let child = child?;
        match &child.kind {
            b"mvhd" => {
                (movie.timescale, movie.duration) = movie_header(child.body, child.at)?;
                header_seen = true;
            }
            b"trak" => {
                let count = u64::try_from(movie.tracks.len()).unwrap_or(u64::MAX);
                limits.elements(count.saturating_add(1), child.at)?;
                movie
                    .tracks
                    .push(track::parse(child.body, child.at, limits)?);
            }
            b"udta" => {
                let track = movie.tracks.last().map(|t| t.id);
                movie.gapless = gapless::read(child.body, child.at.saturating_add(8))
                    .map(|note| Gapless { track, ..note });
            }
            b"mvex" => {
                movie.fragmented = true;
                movie.fragment_defaults = fragments::defaults(child.body, child.at, limits)?;
            }
            _ => {}
        }
    }
    if !header_seen {
        return Err(Error::Invalid {
            at: moov.data_at,
            what: "a movie atom without a movie header",
        });
    }
    Ok(movie)
}

/// The file type and movie atoms among the top-level atoms, found by their headers alone.
pub(crate) fn top_level<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
) -> Result<(Option<Header>, Option<Header>), Error> {
    let (mut ftyp, mut moov) = (None, None);
    let mut at = 0;
    let mut step = 0;
    while source.size().is_none_or(|size| at < size) && moov.is_none() {
        step += 1;
        limits.elements(step, at)?;
        let header = read_header(source, at)?;
        match &header.kind {
            b"ftyp" if at == 0 => ftyp = Some(header),
            b"moov" => moov = Some(header),
            _ => {}
        }
        match header.end {
            Some(end) => at = end,
            None => break,
        }
    }
    Ok((ftyp, moov))
}

/// The major brand and compatible brands of a file type atom.
fn brands(body: &[u8], at: u64) -> Result<(Option<FourCc>, Vec<FourCc>), Error> {
    let mut r = Reader::new(body, at);
    let major = FourCc(r.bytes()?);
    r.skip(4)?;
    let (rest, _) = r.rest();
    let compatible = rest.as_chunks::<4>().0.iter().map(|b| FourCc(*b)).collect();
    Ok((Some(major), compatible))
}

/// A movie header's time scale and duration. Version 1 gives the times and the duration in 64
/// bits, as writers do for long files.
fn movie_header(body: &[u8], at: u64) -> Result<(u32, u64), Error> {
    let mut r = Reader::new(body, at);
    let (version, _) = r.version_and_flags()?;
    let long = crate::track::long_times(version, at)?;
    r.skip(if long { 16 } else { 8 })?; // creation and modification times
    let timescale = r.u32()?;
    let duration = if long { r.u64()? } else { u64::from(r.u32()?) };
    if timescale == 0 {
        return Err(Error::Invalid {
            at,
            what: "a movie time scale of zero",
        });
    }
    Ok((timescale, duration))
}

#[cfg(test)]
pub(crate) mod tests;
