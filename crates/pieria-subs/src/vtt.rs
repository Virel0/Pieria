//! WebVTT files (W3C, "WebVTT: The Web Video Text Tracks Format"): the `WEBVTT` line and its
//! header, then blocks separated by blank lines. A block whose first or second line holds
//! `-->` is a cue: an optional identifier, the timing line and its settings, then the cue's
//! text up to a blank line or a line holding `-->`. Other blocks (`NOTE`, `STYLE`, `REGION`)
//! are skipped, as are cue identifiers and settings, which ASS has no place for.

mod markup;

use crate::lines::Line;
use crate::{Event, Subtitles, in_start_order, time};

/// Whether `line` is a WebVTT file's first line: `WEBVTT`, alone or followed by a space or tab.
pub(crate) fn is_signature(line: &str) -> bool {
    line.strip_prefix("WEBVTT")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
}

/// A timing line's start and end, in nanoseconds.
fn timing(line: &str) -> Option<(i64, i64)> {
    let (start, rest) = time::vtt(line)?;
    let rest = rest.trim_start_matches([' ', '\t']).strip_prefix("-->")?;
    let (end, _) = time::vtt(rest.trim_start_matches([' ', '\t']))?;
    Some((start, end))
}

/// The cues of a WebVTT file, by start time. A cue with a line that isn't UTF-8, or whose
/// timing line can't be read, is left out.
pub(crate) fn parse(lines: &[Line<'_>]) -> Subtitles {
    let arrow = |i: usize| lines.get(i).is_some_and(|l| l.text.contains("-->"));
    let blank = |i: usize| lines.get(i).is_some_and(|l| l.text.is_empty());
    let mut i = lines
        .iter()
        .position(|l| is_signature(l.text.trim_start()))
        .map_or(lines.len(), |at| at.saturating_add(1));
    // The header runs to a blank line, or to a line that already starts a cue.
    while i < lines.len() && !blank(i) && !arrow(i) {
        i += 1;
    }
    let mut events = Vec::new();
    while i < lines.len() {
        if blank(i) {
            i += 1;
            continue;
        }
        let timing_at = if arrow(i) {
            i
        } else if arrow(i + 1) {
            i + 1
        } else {
            // Not a cue: skip the block.
            while i < lines.len() && !blank(i) {
                i += 1;
            }
            continue;
        };
        let first_text = timing_at + 1;
        i = first_text;
        while i < lines.len() && !blank(i) && !arrow(i) {
            i += 1;
        }
        let text = lines.get(first_text..i).unwrap_or_default();
        let Some(timing_line) = lines.get(timing_at).filter(|l| l.valid) else {
            continue;
        };
        // A cue without text shows nothing, and ffmpeg leaves it out.
        if let Some((start, end)) = timing(&timing_line.text)
            && text.iter().all(|l| l.valid)
            && !text.is_empty()
        {
            let text: Vec<&str> = text.iter().map(|l| l.text.as_ref()).collect();
            let text = markup::to_ass(&text.join("\n"));
            events.push(Event::plain(start, end.saturating_sub(start), text));
        }
    }
    Subtitles {
        script: None,
        events: in_start_order(events),
    }
}

/// The ASS markup for the text of a Matroska `S_TEXT/WEBVTT` block: a cue's text alone.
pub(crate) fn block_text(text: &str) -> String {
    markup::to_ass(
        text.replace("\r\n", "\n")
            .replace('\r', "\n")
            .trim_end_matches('\n'),
    )
}

#[cfg(test)]
mod tests;
