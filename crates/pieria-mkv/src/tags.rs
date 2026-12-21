//! Tags (RFC 9559, section 5.1.8): named values about the whole file, a track, an edition, a
//! chapter or an attachment.

use pieria_core::{Error, Limits};

use crate::ebml::{Child, children, flag, string, uint, utf8};
use crate::ids;

/// A set of tags and what they're about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    /// How broad a thing they describe: 50 an album, movie or episode (the default), 30 a
    /// track, song or chapter, and so on.
    pub target_type_value: u64,
    /// The name of that level, such as `MOVIE`, `SEASON` or `CHAPTER`, if the file gives one.
    pub target_type: Option<String>,
    /// The tracks they're about, by UID; empty for all of them.
    pub track_uids: Vec<u64>,
    /// The editions they're about, by UID.
    pub edition_uids: Vec<u64>,
    /// The chapters they're about, by UID.
    pub chapter_uids: Vec<u64>,
    /// The attachments they're about, by UID.
    pub attachment_uids: Vec<u64>,
    /// The tags themselves.
    pub simple_tags: Vec<SimpleTag>,
}

/// One named value, maybe with tags about it. Two are equal when they say the same, whatever
/// elements they say it with ([`SimpleTag::older_language`] and [`SimpleTag::default_flag`]).
#[derive(Debug, Clone)]
pub struct SimpleTag {
    /// Its name, such as `TITLE` or `DURATION`.
    pub name: String,
    /// Its language as a BCP 47 tag, or Matroska's older code ("und" when unset).
    pub language: String,
    /// Matroska's older language element as written, if the tag has one, whatever its BCP 47
    /// tag says: ffprobe names tags by it alone. The writer goes by `language`.
    pub older_language: Option<String>,
    /// Whether it's the value to use when no language is preferred.
    pub default: bool,
    /// That flag as written, if the tag has one: ffprobe takes a tag without it as not default.
    /// The writer goes by `default`.
    pub default_flag: Option<bool>,
    /// Its value.
    pub value: TagValue,
    /// Tags about this one.
    pub children: Vec<SimpleTag>,
}

impl PartialEq for SimpleTag {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.language == other.language
            && self.default == other.default
            && self.value == other.value
            && self.children == other.children
    }
}

impl Eq for SimpleTag {}

/// A tag's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagValue {
    /// Text.
    String(String),
    /// Bytes.
    Binary(Vec<u8>),
    /// No value.
    None,
}

/// The tags in a Tags element's `body`.
pub(crate) fn parse(body: &[u8], at: u64, limits: &Limits) -> Result<Vec<Tag>, Error> {
    let mut count = 0;
    let mut tags = Vec::new();
    for tag in children(body, at) {
        let tag = tag?;
        if tag.id != ids::TAG {
            continue;
        }
        let mut t = Tag {
            target_type_value: 50,
            target_type: None,
            track_uids: Vec::new(),
            edition_uids: Vec::new(),
            chapter_uids: Vec::new(),
            attachment_uids: Vec::new(),
            simple_tags: Vec::new(),
        };
        for child in children(tag.body, tag.at) {
            let child = child?;
            match child.id {
                ids::TARGETS => targets(&mut t, child.body, child.at)?,
                ids::SIMPLE_TAG => t.simple_tags.push(simple(&child, 1, &mut count, limits)?),
                _ => {}
            }
        }
        tags.push(t);
    }
    Ok(tags)
}

/// Reads a tag's targets into `t`. A UID of zero means "all", so it isn't kept.
fn targets(t: &mut Tag, body: &[u8], at: u64) -> Result<(), Error> {
    for child in children(body, at) {
        let Child { id, body: b, at } = child?;
        let list = match id {
            ids::TARGET_TYPE_VALUE => {
                t.target_type_value = uint(b, at)?;
                continue;
            }
            // Not needed to read the file, so a name that isn't ASCII is dropped rather than
            // failing it.
            ids::TARGET_TYPE => {
                t.target_type = string(b, at).ok();
                continue;
            }
            ids::TAG_TRACK_UID => &mut t.track_uids,
            ids::TAG_EDITION_UID => &mut t.edition_uids,
            ids::TAG_CHAPTER_UID => &mut t.chapter_uids,
            ids::TAG_ATTACHMENT_UID => &mut t.attachment_uids,
            _ => continue,
        };
        let uid = uint(b, at)?;
        if uid != 0 {
            list.push(uid);
        }
    }
    Ok(())
}

/// A simple tag at nesting `depth`, counting it and every tag inside it against the limits.
fn simple(
    child: &Child<'_>,
    depth: u32,
    count: &mut u64,
    limits: &Limits,
) -> Result<SimpleTag, Error> {
    limits.depth(depth, child.at)?;
    *count = count.saturating_add(1);
    limits.elements(*count, child.at)?;
    let mut s = SimpleTag {
        name: String::new(),
        language: "und".to_owned(),
        older_language: None,
        default: true,
        default_flag: None,
        value: TagValue::None,
        children: Vec::new(),
    };
    let mut bcp47 = None;
    for inner in children(child.body, child.at) {
        let inner = inner?;
        let (b, at) = (inner.body, inner.at);
        match inner.id {
            ids::TAG_NAME => s.name = utf8(b, at)?,
            ids::TAG_LANGUAGE => s.older_language = Some(string(b, at)?),
            ids::TAG_LANGUAGE_BCP47 => bcp47 = Some(string(b, at)?),
            ids::TAG_DEFAULT => s.default_flag = Some(flag(b, at)?),
            ids::TAG_STRING => s.value = TagValue::String(utf8(b, at)?),
            ids::TAG_BINARY => s.value = TagValue::Binary(b.to_vec()),
            ids::SIMPLE_TAG => {
                let nested = simple(&inner, depth.saturating_add(1), count, limits)?;
                s.children.push(nested);
            }
            _ => {}
        }
    }
    if let Some(tag) = bcp47.or_else(|| s.older_language.clone()) {
        s.language = tag;
    }
    s.default = s.default_flag.unwrap_or(true);
    Ok(s)
}

#[cfg(test)]
mod tests;
