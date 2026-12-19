//! A Matroska file's tags about the whole file, named as ffmpeg's Matroska demuxer names them
//! (`docs/observations/matroska-tags.md`): the segment's title as `title`, then the simple tags
//! of every tag that targets no track, edition, chapter or attachment, whatever its level, each
//! later one taking the place of an earlier one of the same name in any letter case. A tag's
//! name is followed by `-` and its language unless that is `und`, and a nested tag's by its
//! parent's name and `/`; `PART_NUMBER` is `track` and `LEAD_PERFORMER` `performer`. The
//! encoder's name isn't a tag, nor is a value in bytes.

use pieria_mkv::{Matroska, SimpleTag, TagValue};

/// Names ffmpeg gives some of Matroska's.
const RENAMED: [(&str, &str); 2] = [("PART_NUMBER", "track"), ("LEAD_PERFORMER", "performer")];

/// The file's tags in `mkv`, as (name, value) pairs in the order they apply.
pub(crate) fn file_tags(mkv: &Matroska) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(title) = &mkv.title {
        out.push(("title".to_owned(), title.clone()));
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
                add(simple, None, &mut out);
            }
        }
    }
    out
}

/// Adds `simple` and the tags nested in it under `parent`'s name. Their depth is bounded by the
/// limits the file was read within.
fn add(simple: &SimpleTag, parent: Option<&str>, out: &mut Vec<(String, String)>) {
    if simple.name.is_empty() {
        return;
    }
    let own = match parent {
        None => RENAMED
            .iter()
            .find(|(from, _)| *from == simple.name)
            .map_or(simple.name.as_str(), |(_, to)| to),
        Some(_) => simple.name.as_str(),
    };
    let mut name = parent.map_or_else(String::new, |p| format!("{p}/"));
    name.push_str(own);
    if simple.language != "und" && !simple.language.is_empty() {
        name.push('-');
        name.push_str(&simple.language);
    }
    if let TagValue::String(value) = &simple.value {
        out.push((name.clone(), value.clone()));
    }
    for child in &simple.children {
        add(child, Some(&name), out);
    }
}
