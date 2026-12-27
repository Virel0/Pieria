//! Writing WebVTT, from events in ASS's markup, in the layout ffmpeg gives: `WEBVTT`, then each
//! cue's timing line and text after a blank line, by start time, without identifiers or
//! settings. Bold, italic and underline (from the event's style and from `\b`, `\i` and `\u`)
//! become `<b>`, `<i>` and `<u>`; line breaks stay; everything else ASS draws (positions,
//! colours, drawings) is left out, as WebVTT can't carry it. Text is escaped as the W3C
//! specification asks (`&amp;`, `&lt;`, `&gt;`), and blank lines, which would end a cue, are
//! dropped.

use crate::styles::{self, Flags};
use crate::time::{self, MS, round};
use crate::{Event, Subtitles};

/// `subtitles` as a WebVTT file.
pub fn to_webvtt(subtitles: &Subtitles) -> String {
    to_webvtt_limited(subtitles, usize::MAX).unwrap_or_default()
}

/// As [`to_webvtt`], returning `None` if the header and rendered cues would take more
/// than `max_bytes` bytes. Check while escaping the text so even a single cue can be stopped.
pub fn to_webvtt_limited(subtitles: &Subtitles, max_bytes: usize) -> Option<String> {
    let styles = subtitles
        .script
        .as_ref()
        .map(styles::read)
        .unwrap_or_default();
    let mut events: Vec<&Event> = subtitles.events.iter().collect();
    events.sort_by_key(|e| (e.start_ns, e.read_order));
    let mut out = String::from("WEBVTT\n");
    if out.len() > max_bytes {
        return None;
    }
    for event in events {
        let start = round(event.start_ns, MS);
        let end = start.saturating_add(round(event.duration_ns, MS));
        out.push('\n');
        time::write_vtt(&mut out, start);
        out.push_str(" --> ");
        time::write_vtt(&mut out, end);
        out.push('\n');
        cue_text(
            &event.text,
            styles::find(&styles, &event.style),
            &mut out,
            max_bytes,
        )?;
        out.push('\n');
        if out.len() > max_bytes {
            return None;
        }
    }
    Some(out)
}

/// Writes an event's text as a cue's, inside the tags its style's flags call for.
fn cue_text(text: &str, flags: Flags, out: &mut String, max_bytes: usize) -> Option<()> {
    let wrapper: Vec<char> = [
        ('b', flags.bold),
        ('i', flags.italic),
        ('u', flags.underline),
    ]
    .into_iter()
    .filter_map(|(tag, on)| on.then_some(tag))
    .collect();
    for tag in &wrapper {
        push_tag(out, *tag, false);
    }
    let mut cue = Cue {
        out,
        open: Vec::new(),
        wanted: Vec::new(),
        drawing: false,
        has_text: false,
        newline: false,
    };
    let mut rest = text;
    // Once no `}` is left, later braces don't search the rest of the text for one again.
    let mut closes = true;
    while let Some(c) = rest.chars().next() {
        if cue.out.len() > max_bytes {
            return None;
        }
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
        match c {
            '{' => match closes.then(|| rest.split_once('}')).flatten() {
                Some((block, after)) => {
                    rest = after;
                    cue.overrides(block);
                }
                None => {
                    closes = false;
                    cue.text('{');
                }
            },
            '\\' => {
                let next = rest.chars().next();
                let (shown, used) = match next {
                    Some('N' | 'n') => (None, true),
                    Some('h') => (Some('\u{A0}'), true),
                    Some(brace @ ('{' | '}')) => (Some(brace), true),
                    Some('\u{2060}') => (Some('\\'), true),
                    _ => (Some('\\'), false),
                };
                if let (true, Some(next)) = (used, next) {
                    rest = rest.get(next.len_utf8()..).unwrap_or_default();
                }
                match shown {
                    Some(shown) => cue.text(shown),
                    None => cue.newline = cue.has_text,
                }
            }
            // Left as they are, two in a row would end the cue and lose the rest of its text.
            // ffmpeg drops carriage returns too.
            '\r' => {}
            '\n' => cue.newline = cue.has_text,
            other => cue.text(other),
        }
    }
    for tag in cue.open.iter().rev() {
        push_tag(cue.out, *tag, true);
    }
    for tag in wrapper.iter().rev() {
        push_tag(out, *tag, true);
    }
    Some(())
}

fn push_tag(out: &mut String, tag: char, closing: bool) {
    out.push('<');
    if closing {
        out.push('/');
    }
    out.push(tag);
    out.push('>');
}

/// A cue's text as it's written: tags are opened and closed only where text follows, so no
/// line or tag is left empty.
struct Cue<'a> {
    out: &'a mut String,
    /// The tags written and still open, innermost last.
    open: Vec<char>,
    /// The tags the overrides so far turn on, in the order they were turned on.
    wanted: Vec<char>,
    /// Whether a drawing (`\p1`) is under way, whose commands aren't text.
    drawing: bool,
    has_text: bool,
    /// Whether a line break comes before the next text.
    newline: bool,
}

impl Cue<'_> {
    /// Applies the override tags of a `{…}` block; a block without any is a comment.
    fn overrides(&mut self, block: &str) {
        for tag in block.split('\\').skip(1).map(str::trim) {
            if tag.starts_with('r') {
                self.wanted.clear();
                continue;
            }
            let Some((name, value)) = tag.split_at_checked(1) else {
                continue;
            };
            let Some(value) = value
                .parse::<u32>()
                .ok()
                .filter(|_| value.bytes().all(|b| b.is_ascii_digit()))
            else {
                continue;
            };
            match (name, value) {
                ("p", v) => self.drawing = v > 0,
                ("i" | "b" | "u", 0 | 1) => {
                    let tag = name.chars().next().unwrap_or('i');
                    self.wanted.retain(|&t| t != tag);
                    if value == 1 {
                        self.wanted.push(tag);
                    }
                }
                _ => {}
            }
        }
    }

    fn text(&mut self, c: char) {
        // Spaces before a cue's first text are dropped, as ffmpeg drops them.
        if self.drawing || (c == ' ' && !self.has_text) {
            return;
        }
        // Close the tags no longer wanted, and any opened inside them.
        if let Some(first) = self.open.iter().position(|t| !self.wanted.contains(t)) {
            for tag in self.open.get(first..).unwrap_or_default().iter().rev() {
                push_tag(self.out, *tag, true);
            }
            self.open.truncate(first);
        }
        if self.newline {
            self.out.push('\n');
            self.newline = false;
        }
        for &tag in &self.wanted {
            if !self.open.contains(&tag) {
                push_tag(self.out, tag, false);
                self.open.push(tag);
            }
        }
        match c {
            '&' => self.out.push_str("&amp;"),
            '<' => self.out.push_str("&lt;"),
            '>' => self.out.push_str("&gt;"),
            other => self.out.push(other),
        }
        self.has_text = true;
    }
}

#[cfg(test)]
mod tests;
