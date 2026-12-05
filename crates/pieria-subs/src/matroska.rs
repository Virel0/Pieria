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
    let ass = matches!(codec_id, "S_TEXT/ASS" | "S_TEXT/SSA" | "S_ASS" | "S_SSA");
    let text: fn(&str) -> String = match codec_id {
        "S_TEXT/UTF8" => srt::block_text,
        "S_TEXT/WEBVTT" => vtt::block_text,
        "D_WEBVTT/SUBTITLES" | "D_WEBVTT/CAPTIONS" => webm_vtt,
        _ if ass => str::to_owned,
        _ => {
            return Err(Error::Unsupported {
                at: 0,
                what: "a subtitle codec that isn't SubRip, ASS, SSA or WebVTT",
            });
        }
    };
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

/// The text of a WebM WebVTT block (WebM's "WebVTT in WebM"): a cue's identifier and settings
/// lines, then its text.
fn webm_vtt(block: &str) -> String {
    let text = block.splitn(3, '\n').nth(2).unwrap_or_default();
    vtt::block_text(text)
}

#[cfg(test)]
mod tests;
