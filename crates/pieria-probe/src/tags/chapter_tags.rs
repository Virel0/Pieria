//! The chapters a music file's tags hold: an MP3 file's ID3v2 `CHAP` frames, and the
//! `CHAPTERxxx` comments of a FLAC or Ogg file, as the Vorbis comment chapter extension writes
//! them: `CHAPTER001=00:00:00.000` for where chapter 1 starts and `CHAPTER001NAME=…` for its
//! title, names in any letter case. A number's later comments take the place of its earlier
//! ones, so a number given twice makes one chapter, as ffprobe reads them
//! (`docs/observations/tag-chapters.md`). Comment chapters run in the order of their starts,
//! each ending where the next starts and the last where the file does.

use std::collections::BTreeMap;

use pieria_core::{Error, Limits, Source, read_exact_at};

use super::{comment_fields, id3, read_up_to};
use crate::Chapter;

/// The chapters in the tags of the music file in `source`, within `limits`; the file lasts
/// `duration_ns`, where the last comment chapter ends. Damaged chapters, and tags larger than
/// the limits allow, give none; more chapters than the limits allow fail, as reading the file
/// can.
pub fn chapters<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    duration_ns: Option<u64>,
) -> Result<Vec<Chapter>, Error> {
    let mut head = [0u8; 10];
    let got = read_up_to(source, 0, &mut head)?;
    if let Some(size) = id3::tag_size(head.get(..got).unwrap_or_default()) {
        let mut marker = [0u8; 4];
        let flac = read_up_to(source, size, &mut marker)? == 4 && &marker == b"fLaC";
        if !flac {
            let Ok(len) = limits.allocation(size, 0) else {
                return Ok(Vec::new());
            };
            let mut tag = vec![0u8; len];
            read_exact_at(source, 0, &mut tag)?;
            return within(id3::chapters(&tag), limits);
        }
    }
    let fields = comment_fields(source, limits)?;
    within(from_comments(&fields, duration_ns), limits)
}

/// `chapters` if there are no more than `limits` allow. Gathering them held no more than the
/// tag they came from, which the limits bound.
fn within(chapters: Vec<Chapter>, limits: &Limits) -> Result<Vec<Chapter>, Error> {
    limits.elements(u64::try_from(chapters.len()).unwrap_or(u64::MAX), 0)?;
    Ok(chapters)
}

/// The chapters `CHAPTERxxx` comments give, the comments as the file holds them.
pub(crate) fn from_comments(tags: &[(String, String)], duration_ns: Option<u64>) -> Vec<Chapter> {
    let mut found: BTreeMap<u32, (Option<u64>, Option<String>)> = BTreeMap::new();
    for (name, value) in tags {
        let upper = name.to_ascii_uppercase();
        let Some(rest) = upper.strip_prefix("CHAPTER") else {
            continue;
        };
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (number, kind) = rest.split_at(digits);
        let Ok(number) = number.parse::<u32>() else {
            continue;
        };
        let entry = found.entry(number).or_default();
        match kind {
            "" => entry.0 = clock_ns(value),
            "NAME" => entry.1 = Some(value.clone()).filter(|t| !t.is_empty()),
            _ => {}
        }
    }
    let mut starts: Vec<(u64, Option<String>)> = found
        .into_values()
        .filter_map(|(start, title)| Some((start?, title)))
        .collect();
    // In time order, numbers breaking ties, as ffprobe lists them and ends them.
    starts.sort_by_key(|(start, _)| *start);
    let ends = starts
        .iter()
        .skip(1)
        .map(|(start, _)| Some(*start))
        .chain([duration_ns]);
    starts
        .iter()
        .zip(ends)
        .map(|((start_ns, title), end_ns)| Chapter {
            start_ns: *start_ns,
            end_ns: end_ns.filter(|end| end >= start_ns),
            title: title.clone(),
        })
        .collect()
}

/// `HH:MM:SS.sss` in nanoseconds, the hours of any length and the fraction of up to nine
/// digits read as a decimal fraction of a second; `None` for anything else.
fn clock_ns(text: &str) -> Option<u64> {
    let mut parts = text.split(':');
    let (hours, minutes, seconds) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (whole, fraction) = match seconds.split_once('.') {
        Some((whole, fraction)) if !fraction.is_empty() && fraction.len() <= 9 => (whole, fraction),
        Some(_) => return None,
        None => (seconds, ""),
    };
    let mut nanos = if fraction.is_empty() {
        0
    } else {
        number(fraction)?
    };
    for _ in fraction.len()..9 {
        nanos *= 10;
    }
    let minutes = number(minutes).filter(|m| *m < 60)?;
    let whole = number(whole).filter(|s| *s < 60)?;
    number(hours)?
        .checked_mul(3600)?
        .checked_add(minutes * 60 + whole)?
        .checked_mul(1_000_000_000)?
        .checked_add(nanos)
}

/// A run of ASCII digits as a number; `None` if empty, if anything else is in it, or if it
/// doesn't fit.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}
