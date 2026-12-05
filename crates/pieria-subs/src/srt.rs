//! SubRip, which has no specification: read as players and ffmpeg read it. A cue is an index
//! line, a timing line (`00:00:01,000 --> 00:00:02,500`, anything after the end time ignored)
//! and lines of text; a blank line ends it only where the next cue's timing line follows, so a
//! blank line inside the text doesn't cut it short. The text's HTML-like tags become ASS
//! markup ([`markup`]).

mod markup;

use crate::lines::Line;
use crate::{Event, Subtitles, in_start_order, time};

/// A timing line's start and end, in nanoseconds.
pub(crate) fn timing(line: &str) -> Option<(i64, i64)> {
    let (start, rest) = time::srt(line)?;
    let rest = rest.trim_start_matches([' ', '\t']).strip_prefix("-->")?;
    let (end, _) = time::srt(rest)?;
    Some((start, end))
}

/// Whether `line` is a cue's index: digits alone.
fn is_index(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit())
}

/// A cue as read: its times and its lines of text.
struct Cue<'l> {
    start: i64,
    end: i64,
    text: Vec<&'l Line<'l>>,
}

/// The events of a SubRip file, by start time. A cue with a line that isn't UTF-8 is left out.
pub(crate) fn parse(lines: &[Line<'_>]) -> Subtitles {
    let mut cues: Vec<Cue<'_>> = Vec::new();
    for line in lines {
        let times = line.valid.then(|| timing(&line.text)).flatten();
        let Some((start, end)) = times else {
            if let Some(cue) = cues.last_mut() {
                cue.text.push(line);
            }
            continue;
        };
        // The line before a timing line is the next cue's index, not the last cue's text.
        if let Some(last) = cues.last_mut()
            && last.text.last().is_some_and(|l| is_index(&l.text))
        {
            last.text.pop();
        }
        cues.push(Cue {
            start,
            end,
            text: Vec::new(),
        });
    }
    let events = cues
        .into_iter()
        .filter(|cue| cue.text.iter().all(|l| l.valid))
        .filter_map(|cue| {
            let lines: Vec<&str> = cue.text.iter().map(|l| l.text.as_ref()).collect();
            let text = text_to_ass(&lines.join("\n"));
            let duration = cue.end.saturating_sub(cue.start);
            (!text.is_empty()).then(|| Event::plain(cue.start, duration, text))
        })
        .collect();
    Subtitles {
        script: None,
        events: in_start_order(events),
    }
}

/// The ASS markup for the text of a Matroska `S_TEXT/UTF8` block, which is SubRip's text alone.
pub(crate) fn block_text(text: &str) -> String {
    text_to_ass(&text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// A cue's text as ASS markup, as players show it: lines without the spaces around them, and
/// without blank lines, which a cue's text can't hold.
fn text_to_ass(text: &str) -> String {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| l.trim_matches(' '))
        .filter(|l| !l.trim().is_empty())
        .collect();
    let mut converted = markup::to_ass(&lines.join("\n"));
    // Tags dropped at the end leave the spaces before them.
    converted.truncate(converted.trim_end_matches(' ').len());
    converted
}

#[cfg(test)]
mod tests;
