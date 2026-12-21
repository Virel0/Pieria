//! A Matroska file's tags about the whole file, named as ffmpeg's Matroska demuxer names them
//! (`docs/observations/matroska-tags.md`): the segment's title as `title`, then the simple tags
//! of every tag that targets no track, edition, chapter or attachment, whatever its level, each
//! later one taking the place of an earlier one of the same name in any letter case. A tag in
//! a language other than `und` is named with `-` and the language after its name, and once more
//! without where it's marked as the default; a nested tag's name follows each of its parent's
//! and `/`. The language is the older element's: ffmpeg doesn't read the BCP 47 one. A whole
//! name of `PART_NUMBER` is `track` and of `LEAD_PERFORMER` `performer`. The encoder's name
//! isn't a tag, nor is a value in bytes.

use pieria_core::{Error, Limits};
use pieria_mkv::{Matroska, SimpleTag, TagValue};

/// Names ffmpeg gives some of Matroska's.
const RENAMED: [(&str, &str); 2] = [("PART_NUMBER", "track"), ("LEAD_PERFORMER", "performer")];

/// The file's tags in `mkv`, as (name, value) pairs in the order they apply, within `limits`.
pub(crate) fn file_tags(mkv: &Matroska, limits: &Limits) -> Result<Vec<(String, String)>, Error> {
    let mut out = Named {
        limits,
        bytes: 0,
        tags: Vec::new(),
    };
    if let Some(title) = &mkv.title {
        out.push("title", title)?;
    }
    let whole_file = mkv.tags.iter().filter(|t| {
        t.track_uids.is_empty()
            && t.edition_uids.is_empty()
            && t.chapter_uids.is_empty()
            && t.attachment_uids.is_empty()
    });
    for tag in whole_file {
        for simple in &tag.simple_tags {
            if !simple.name.eq_ignore_ascii_case("encoder") {
                out.add(simple, "")?;
            }
        }
    }
    Ok(out.tags)
}

/// The tags named so far. A nested tag comes once under each of its parent's names, twice as
/// many a level at worst, so the names built are counted against the limits as well as the
/// tags kept.
struct Named<'a> {
    limits: &'a Limits,
    /// The bytes of the names built and the values kept.
    bytes: u64,
    tags: Vec<(String, String)>,
}

impl Named<'_> {
    /// Adds `simple` and the tags nested in it, each named after `prefix`. Their depth is
    /// bounded by the limits the file was read within.
    fn add(&mut self, simple: &SimpleTag, prefix: &str) -> Result<(), Error> {
        if simple.name.is_empty() {
            return Ok(());
        }
        let language = simple
            .older_language
            .as_deref()
            .filter(|l| !l.is_empty() && *l != "und");
        if language.is_none() || simple.default_flag == Some(true) {
            self.add_as(simple, format!("{prefix}{}", simple.name))?;
        }
        if let Some(language) = language {
            self.add_as(simple, format!("{prefix}{}-{language}", simple.name))?;
        }
        Ok(())
    }

    /// Adds `simple` as `name`, and the tags nested in it after `name` and `/`.
    fn add_as(&mut self, simple: &SimpleTag, mut name: String) -> Result<(), Error> {
        self.count(name.len())?;
        if let TagValue::String(value) = &simple.value {
            let renamed = RENAMED
                .iter()
                .find(|(from, _)| from.eq_ignore_ascii_case(&name))
                .map_or(name.as_str(), |(_, to)| to);
            self.push(renamed, value)?;
        }
        name.push('/');
        simple
            .children
            .iter()
            .try_for_each(|child| self.add(child, &name))
    }

    fn push(&mut self, name: &str, value: &str) -> Result<(), Error> {
        self.count(name.len().saturating_add(value.len()))?;
        self.tags.push((name.to_owned(), value.to_owned()));
        Ok(())
    }

    /// Counts `bytes` more against the most the limits allow.
    fn count(&mut self, bytes: usize) -> Result<(), Error> {
        self.bytes = self.bytes.saturating_add(bytes as u64);
        self.limits.allocation(self.bytes, 0).map(drop)
    }
}

#[cfg(test)]
mod tests;
