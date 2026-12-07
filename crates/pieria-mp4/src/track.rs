//! A track: its header, edits, media header, handler, language and sample descriptions
//! (QuickTime File Format, "Track atoms" and "Media atoms").

use pieria_core::{Error, Limits};

use crate::atom::{FourCc, Reader, as_u64, children};
use crate::entry::{self, Entry};
use crate::tables::{self, SampleTables};

/// One track of an MP4 or QuickTime file.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// Its ID, unique in the file.
    pub id: u32,
    /// Whether it's enabled (flag 0x0001).
    pub enabled: bool,
    /// Whether it's used in the movie (flag 0x0002).
    pub in_movie: bool,
    /// How long it lasts, in ticks of the movie's time scale.
    pub duration: u64,
    /// Its width in pixels, for a visual track (the header's 16.16 fixed-point value, rounded
    /// down).
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Its edit list: how the media's time maps onto the movie's. Empty if it has none.
    pub edits: Vec<Edit>,
    /// Its references to other tracks (`tref`), such as `chap` for a chapter list. Empty if it
    /// has none.
    pub references: Vec<Reference>,
    /// Ticks per second of the media's own time.
    pub timescale: u32,
    /// How long the media lasts, in its ticks.
    pub media_duration: u64,
    /// The language the media header gives.
    pub language: Language,
    /// The extended language tag (BCP 47), if the media has one; it's preferred over
    /// [`Track::language`].
    pub language_tag: Option<String>,
    /// The kind of media, from the handler: `vide`, `soun`, `sbtl`, `text`, `subt`, `clcp`…
    pub handler: FourCc,
    /// The handler's name, if it has one.
    pub handler_name: Option<String>,
    /// How the samples are coded, one entry per description.
    pub entries: Vec<Entry>,
    /// When each sample plays and where it is; [`keyframes`](crate::keyframes) walks them.
    pub sample_tables: SampleTables,
}

/// An edit: a stretch of the movie's time and the media it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edit {
    /// How long it lasts, in ticks of the movie's time scale.
    pub duration: u64,
    /// Where in the media it starts, in the media's ticks; None for an empty edit (a gap).
    pub media_time: Option<u64>,
    /// The playback rate, 16.16 fixed point (0x10000 is normal speed).
    pub rate: i32,
}

/// A track's references of one type (QuickTime File Format, "Track reference type atom").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// The type: `chap` for a chapter list, `tmcd` for time code, `forc` for forced subtitles…
    pub kind: FourCc,
    /// The IDs of the tracks referred to; 0 refers to none.
    pub tracks: Vec<u32>,
}

/// A media header's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Language {
    /// An ISO 639-2/T code, such as `jpn`.
    Iso639(String),
    /// A Macintosh language code (below 0x400): 0 is English, 1 French, 11 Japanese…
    Macintosh(u16),
    /// No language given (0x7FFF).
    Unspecified,
}

pub(crate) fn parse(body: &[u8], at: u64, limits: &Limits) -> Result<Track, Error> {
    let mut t = Track {
        id: 0,
        enabled: false,
        in_movie: false,
        duration: 0,
        width: 0,
        height: 0,
        edits: Vec::new(),
        references: Vec::new(),
        timescale: 0,
        media_duration: 0,
        language: Language::Unspecified,
        language_tag: None,
        handler: FourCc(*b"    "),
        handler_name: None,
        entries: Vec::new(),
        sample_tables: SampleTables::default(),
    };
    let mut seen = (false, false);
    for child in children(body, at) {
        let child = child?;
        match &child.kind {
            b"tkhd" => {
                header(&mut t, child.body, child.at)?;
                seen.0 = true;
            }
            b"edts" => t.edits = edits(child.body, child.at, limits)?,
            b"tref" => t.references = references(child.body, child.at, limits)?,
            b"mdia" => {
                media(&mut t, child.body, child.at, limits)?;
                seen.1 = true;
            }
            _ => {}
        }
    }
    if seen != (true, true) || t.timescale == 0 {
        return Err(Error::Invalid {
            at,
            what: "a track without a track header, a media header or a time scale",
        });
    }
    Ok(t)
}

/// The track header (`tkhd`): flags, ID, duration, and size.
fn header(t: &mut Track, body: &[u8], at: u64) -> Result<(), Error> {
    let mut r = Reader::new(body, at);
    let (version, flags) = r.version_and_flags()?;
    let long = long_times(version, at)?;
    t.enabled = flags & 0x0001 != 0;
    t.in_movie = flags & 0x0002 != 0;
    r.skip(if long { 16 } else { 8 })?; // creation and modification times
    t.id = r.u32()?;
    r.skip(4)?; // reserved
    t.duration = if long { r.u64()? } else { u64::from(r.u32()?) };
    r.skip(8 + 2 + 2 + 2 + 2 + 36)?; // reserved, layer, alternate group, volume, reserved, matrix
    t.width = r.u32()? >> 16;
    t.height = r.u32()? >> 16;
    Ok(())
}

/// The track references (`tref`): one atom per type, holding the referred tracks' IDs.
fn references(body: &[u8], at: u64, limits: &Limits) -> Result<Vec<Reference>, Error> {
    let mut out = Vec::new();
    for child in children(body, at) {
        let child = child?;
        limits.elements(as_u64(out.len()).saturating_add(1), child.at)?;
        let mut r = Reader::new(child.body, child.at);
        let count = child.body.len() / 4;
        limits.elements(as_u64(count), child.at)?;
        let mut tracks = Vec::with_capacity(count);
        for _ in 0..count {
            tracks.push(r.u32()?);
        }
        out.push(Reference {
            kind: FourCc(child.kind),
            tracks,
        });
    }
    Ok(out)
}

/// The edit list (`edts` holding `elst`). Version 1 gives each edit's duration and media time
/// in 64 bits.
fn edits(body: &[u8], at: u64, limits: &Limits) -> Result<Vec<Edit>, Error> {
    let mut out = Vec::new();
    for child in children(body, at) {
        let child = child?;
        if &child.kind != b"elst" {
            continue;
        }
        let mut r = Reader::new(child.body, child.at);
        let (version, _) = r.version_and_flags()?;
        let long = long_times(version, child.at)?;
        let count = r.u32()?;
        limits.elements(u64::from(count), child.at)?;
        for _ in 0..count {
            let (duration, media_time) = if long {
                (r.u64()?, i64::from_be_bytes(r.bytes()?))
            } else {
                (u64::from(r.u32()?), i64::from(r.i32()?))
            };
            let rate = r.i32()?;
            out.push(Edit {
                duration,
                media_time: u64::try_from(media_time).ok(),
                rate,
            });
        }
    }
    Ok(out)
}

/// The media atom (`mdia`): its header, handler, extended language tag and sample table. The
/// sample descriptions are read last, as their layout depends on the handler, whatever order
/// the file puts them in.
fn media(t: &mut Track, body: &[u8], at: u64, limits: &Limits) -> Result<(), Error> {
    let mut information = None;
    for child in children(body, at) {
        let child = child?;
        match &child.kind {
            b"mdhd" => media_header(t, child.body, child.at)?,
            b"hdlr" => handler(t, child.body, child.at)?,
            b"elng" => t.language_tag = language_tag(child.body, child.at)?,
            b"minf" => information = Some(child),
            _ => {}
        }
    }
    if let Some(minf) = information {
        sample_table(t, minf.body, minf.at, limits)?;
    }
    Ok(())
}

/// The sample descriptions and tables in the media information's sample table (`minf` holding
/// `stbl`).
fn sample_table(t: &mut Track, body: &[u8], at: u64, limits: &Limits) -> Result<(), Error> {
    for child in children(body, at) {
        let child = child?;
        if &child.kind == b"stbl" {
            t.entries = entry::descriptions(child.body, child.at, t.handler, limits)?;
            t.sample_tables = tables::parse(child.body, child.at, limits)?;
        }
    }
    Ok(())
}

/// The media header (`mdhd`): time scale, duration and language.
fn media_header(t: &mut Track, body: &[u8], at: u64) -> Result<(), Error> {
    let mut r = Reader::new(body, at);
    let (version, _) = r.version_and_flags()?;
    let long = long_times(version, at)?;
    r.skip(if long { 16 } else { 8 })?; // creation and modification times
    t.timescale = r.u32()?;
    t.media_duration = if long { r.u64()? } else { u64::from(r.u32()?) };
    t.language = language(r.u16()?);
    Ok(())
}

/// A 16-bit language code: below 0x400 a Macintosh code, 0x7FFF unspecified, otherwise three
/// lowercase letters packed five bits each, less 0x60.
fn language(code: u16) -> Language {
    if code == 0x7FFF {
        return Language::Unspecified;
    }
    if code < 0x400 {
        return Language::Macintosh(code);
    }
    let letter = |shift: u16| char::from(u8::try_from((code >> shift) & 0x1F).unwrap_or(0) + 0x60);
    Language::Iso639([letter(10), letter(5), letter(0)].iter().collect())
}

/// The handler (`hdlr`): the media type, and the name if there is one. QuickTime writes the
/// name as a counted string, MP4 as a zero-terminated one; either is read.
fn handler(t: &mut Track, body: &[u8], at: u64) -> Result<(), Error> {
    let mut r = Reader::new(body, at);
    r.version_and_flags()?;
    r.skip(4)?; // component type
    t.handler = FourCc(r.bytes()?);
    r.skip(12)?; // manufacturer, flags, flags mask
    let (rest, _) = r.rest();
    let counted = rest
        .split_first()
        .filter(|(n, text)| usize::from(**n) == text.len())
        .map(|(_, text)| text);
    let text = counted.unwrap_or(rest);
    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    t.handler_name = text
        .get(..end)
        .and_then(|name| std::str::from_utf8(name).ok())
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    Ok(())
}

/// The extended language tag (`elng`): a zero-terminated BCP 47 tag after the version and
/// flags.
fn language_tag(body: &[u8], at: u64) -> Result<Option<String>, Error> {
    let mut r = Reader::new(body, at);
    r.version_and_flags()?;
    let (rest, rest_at) = r.rest();
    let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    let tag = rest.get(..end).unwrap_or(&[]);
    if !tag.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-') {
        return Err(Error::Invalid {
            at: rest_at,
            what: "an extended language tag that isn't BCP 47",
        });
    }
    Ok((!tag.is_empty()).then(|| tag.iter().map(|&b| char::from(b)).collect()))
}

/// Whether a header with this version gives its times in 64 bits (version 1) rather than 32
/// (version 0). Later versions aren't defined, so they're refused.
pub(crate) fn long_times(version: u8, at: u64) -> Result<bool, Error> {
    match version {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Unsupported {
            at,
            what: "a header version above 1",
        }),
    }
}

#[cfg(test)]
pub(crate) mod tests;
