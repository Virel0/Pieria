//! Matroska's text subtitle tracks (Matroska's subtitle specification, matroska.org): each
//! block is one event. `S_TEXT/UTF8` blocks hold SubRip's text alone, `S_TEXT/WEBVTT` a cue's
//! text alone (in WebM's `D_WEBVTT/SUBTITLES`, after lines for its identifier and settings),
//! and `S_TEXT/ASS` and `S_TEXT/SSA` blocks a dialogue line's fields from
//! ReadOrder on, the script's header being the track's CodecPrivate.

use pieria_core::{Error, Limits};

use crate::lines::count;
use crate::{Event, Subtitles, ass, in_start_order, srt, vtt};

/// One block of a subtitle track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block<'a> {
    /// When it's shown, in nanoseconds.
    pub start_ns: i64,
    /// For how long, in nanoseconds: its BlockDuration, or the track's default duration.
    pub duration_ns: i64,
    /// Its data.
    pub data: &'a [u8],
}

/// The subtitles of a Matroska track with codec ID `codec_id` and CodecPrivate `private`,
/// from its `blocks`, within `limits`. A block that isn't UTF-8, or an ASS block without its
/// fields, is left out.
pub fn from_matroska<'a>(
    codec_id: &str,
    private: &[u8],
    blocks: impl IntoIterator<Item = Block<'a>>,
    limits: &Limits,
) -> Result<Subtitles, Error> {
    let ass = is_ass(codec_id);
    let text = block_text(codec_id).ok_or(Error::Unsupported {
        at: 0,
        what: "a subtitle codec that isn't SubRip, ASS, SSA or WebVTT",
    })?;
    let mut events = Vec::new();
    for block in blocks {
        limits.elements(count(events.len()).saturating_add(1), 0)?;
        let Ok(data) = std::str::from_utf8(block.data) else {
            continue;
        };
        let event = if ass {
            ass::block(data, block.start_ns, block.duration_ns)
        } else {
            Some(Event::plain(block.start_ns, block.duration_ns, text(data)))
        };
        events.extend(event);
    }
    Ok(if ass {
        Subtitles {
            script: Some(ass::script(private, limits)?),
            events,
        }
    } else {
        Subtitles {
            script: None,
            events: in_start_order(events),
        }
    })
}

/// Whether [`from_matroska`] reads tracks of `codec_id`.
pub fn reads_matroska(codec_id: &str) -> bool {
    block_text(codec_id).is_some()
}

fn is_ass(codec_id: &str) -> bool {
    matches!(codec_id, "S_TEXT/ASS" | "S_TEXT/SSA" | "S_ASS" | "S_SSA")
}

/// How a block of a track of `codec_id` gives an event's text, if it's one Pieria reads.
fn block_text(codec_id: &str) -> Option<fn(&str) -> String> {
    Some(match codec_id {
        "S_TEXT/UTF8" => srt::block_text,
        "S_TEXT/WEBVTT" => vtt::block_text,
        "D_WEBVTT/SUBTITLES" | "D_WEBVTT/CAPTIONS" => webm_vtt,
        _ if is_ass(codec_id) => str::to_owned,
        _ => return None,
    })
}

/// How long each of a track's blocks lasts, given each block's start and its BlockDuration
/// where it has one, all in nanoseconds, the track's DefaultDuration, and when the segment
/// ends where it says. RFC 9559 makes a missing BlockDuration the track's DefaultDuration
/// where it has one, and otherwise the time to the next block in display order (section
/// 5.1.3.5.3). RFC 9559 doesn't say what "next" is for blocks that start together; Pieria takes
/// the next block that starts later, as blocks that start together are shown together. A block
/// with none of these, the last, has no next block: it lasts to the segment's end, or where
/// that isn't known or comes no later than the block's start, to the end of time. No duration
/// is below zero.
pub fn durations(
    blocks: &[(i64, Option<i64>)],
    default_ns: Option<i64>,
    end_ns: Option<i64>,
) -> Vec<i64> {
    let mut starts: Vec<i64> = blocks.iter().map(|&(start, _)| start).collect();
    starts.sort_unstable();
    starts.dedup();
    blocks
        .iter()
        .map(|&(start, given)| {
            let next = || {
                let later = starts.partition_point(|&s| s <= start);
                // An end at or before the block's start (a Duration counted from a first
                // timestamp past zero) says nothing about it.
                let end = starts.get(later).copied().or(end_ns.filter(|&e| e > start));
                let end = end.unwrap_or(i64::MAX);
                end.saturating_sub(start)
            };
            given.or(default_ns).unwrap_or_else(next).max(0)
        })
        .collect()
}

/// The text of a WebM WebVTT block (WebM's "WebVTT in WebM"): a cue's identifier and settings
/// lines, then its text.
fn webm_vtt(block: &str) -> String {
    let text = block.splitn(3, '\n').nth(2).unwrap_or_default();
    vtt::block_text(text)
}

#[cfg(test)]
mod tests;
