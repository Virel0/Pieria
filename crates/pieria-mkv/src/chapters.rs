//! Chapters (RFC 9559, section 5.1.7): editions, each a tree of chapters with their titles.

use pieria_core::{Error, Limits};

use crate::ebml::{Child, children, flag, string, uint, utf8, uuid};
use crate::ids;

/// One edition: a way through the file, with its own chapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edition {
    /// Its unique ID, if the file gives one.
    pub uid: Option<u64>,
    /// Whether players should start with it.
    pub default: bool,
    /// Whether its chapters set the order the file plays in (ordered chapters).
    pub ordered: bool,
    /// Its chapters, in the file's order.
    pub chapters: Vec<Chapter>,
}

/// A chapter, maybe with chapters of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    /// Its unique ID.
    pub uid: u64,
    /// When it starts, in nanoseconds.
    pub start_ns: u64,
    /// When it ends, in nanoseconds, if the file says.
    pub end_ns: Option<u64>,
    /// Whether players should leave it out of their chapter list.
    pub hidden: bool,
    /// The segment it plays from instead of this one, by its SegmentUUID (linked segments), if
    /// the file says.
    pub segment_uuid: Option<[u8; 16]>,
    /// Its titles, one per language.
    pub titles: Vec<ChapterTitle>,
    /// The chapters inside it.
    pub chapters: Vec<Chapter>,
}

/// A chapter's title in one language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterTitle {
    /// The title.
    pub text: String,
    /// Its language as a BCP 47 tag, or Matroska's older ISO 639-2 code ("eng" when unset).
    pub language: String,
}

/// The editions in a Chapters element's `body`.
pub(crate) fn parse(body: &[u8], at: u64, limits: &Limits) -> Result<Vec<Edition>, Error> {
    let mut count = 0;
    let mut editions = Vec::new();
    for edition in children(body, at) {
        let edition = edition?;
        if edition.id != ids::EDITION_ENTRY {
            continue;
        }
        let mut e = Edition {
            uid: None,
            default: false,
            ordered: false,
            chapters: Vec::new(),
        };
        for child in children(edition.body, edition.at) {
            let child = child?;
            let (b, at) = (child.body, child.at);
            match child.id {
                ids::EDITION_UID => e.uid = Some(uint(b, at)?),
                ids::EDITION_FLAG_DEFAULT => e.default = flag(b, at)?,
                ids::EDITION_FLAG_ORDERED => e.ordered = flag(b, at)?,
                ids::CHAPTER_ATOM => e.chapters.push(atom(&child, 1, &mut count, limits)?),
                _ => {}
            }
        }
        editions.push(e);
    }
    Ok(editions)
}

/// A chapter atom at nesting `depth`, counting it and every chapter inside it against the
/// limits.
fn atom(child: &Child<'_>, depth: u32, count: &mut u64, limits: &Limits) -> Result<Chapter, Error> {
    limits.depth(depth, child.at)?;
    *count = count.saturating_add(1);
    limits.elements(*count, child.at)?;
    let mut c = Chapter {
        uid: 0,
        start_ns: 0,
        end_ns: None,
        hidden: false,
        segment_uuid: None,
        titles: Vec::new(),
        chapters: Vec::new(),
    };
    let mut start = None;
    for inner in children(child.body, child.at) {
        let inner = inner?;
        let (b, at) = (inner.body, inner.at);
        match inner.id {
            ids::CHAPTER_UID => c.uid = uint(b, at)?,
            ids::CHAPTER_TIME_START => start = Some(uint(b, at)?),
            ids::CHAPTER_TIME_END => c.end_ns = Some(uint(b, at)?),
            ids::CHAPTER_FLAG_HIDDEN => c.hidden = flag(b, at)?,
            ids::CHAPTER_SEGMENT_UUID => c.segment_uuid = uuid(b),
            ids::CHAPTER_DISPLAY => c.titles.push(title(b, at)?),
            ids::CHAPTER_ATOM => {
                let nested = atom(&inner, depth.saturating_add(1), count, limits)?;
                c.chapters.push(nested);
            }
            _ => {}
        }
    }
    c.start_ns = start.filter(|_| c.uid != 0).ok_or(Error::Invalid {
        at: child.at,
        what: "a chapter without an ID or a start",
    })?;
    Ok(c)
}

fn title(body: &[u8], at: u64) -> Result<ChapterTitle, Error> {
    let (mut text, mut language, mut bcp47) = (String::new(), None, None);
    for child in children(body, at) {
        let Child { id, body: b, at } = child?;
        match id {
            ids::CHAP_STRING => text = utf8(b, at)?,
            ids::CHAP_LANGUAGE => language = language.or(Some(string(b, at)?)),
            ids::CHAP_LANGUAGE_BCP47 => bcp47 = bcp47.or(Some(string(b, at)?)),
            _ => {}
        }
    }
    Ok(ChapterTitle {
        text,
        language: bcp47.or(language).unwrap_or_else(|| "eng".to_owned()),
    })
}

#[cfg(test)]
mod tests;
