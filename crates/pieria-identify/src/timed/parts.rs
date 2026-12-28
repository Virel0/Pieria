//! Telling a subtitle file's lines apart: its cues' times and text, the format's other parts, and
//! what is neither.

use crate::kind::Kind;

/// What a line holds.
pub(super) enum Holds<'a> {
    /// A time, a cue's number or nothing.
    Nothing,
    /// A font's or picture's data in an ASS script.
    Attached,
    /// Text, shown or not: this much of the line.
    Text(&'a str),
}

/// Where in a file a line is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// In a cue's text.
    Cue,
    /// In another part of the format: a header, a comment or a style.
    Other,
    /// In an ASS script's events.
    Events,
    /// In an ASS script's fonts or pictures.
    Attached,
    /// In none.
    Outside,
}

/// The most lines a SubRip cue with a blank line in it is taken to have. Players show what follows
/// the blank line as the cue's text (`pieria-subs` does too), but no screen has room for more.
const CUE: u32 = 10;

/// Goes through a file's lines.
pub(super) struct Parts {
    format: Kind,
    state: State,
    /// How many lines of text the cue has had.
    lines: u32,
    /// Whether one of them was blank.
    broken: bool,
    /// A line that is the next cue's number or name if its times follow, and outside any cue
    /// otherwise.
    held: Option<u64>,
    untimed: [Option<u64>; 2],
}

impl Parts {
    pub(super) fn new(format: Kind) -> Self {
        let state = match format {
            Kind::SubRip => State::Outside,
            _ => State::Other,
        };
        Self {
            format,
            state,
            lines: 0,
            broken: false,
            held: None,
            untimed: [None; 2],
        }
    }

    /// The lines found, by the last call of [`Parts::next`], to be outside any part.
    pub(super) fn untimed(&mut self) -> impl Iterator<Item = u64> + use<> {
        std::mem::take(&mut self.untimed).into_iter().flatten()
    }

    /// The line left at the file's end.
    pub(super) fn end(&mut self) -> Option<u64> {
        self.held.take()
    }

    /// Takes the next line, `number`, and says what it holds.
    pub(super) fn next<'a>(&mut self, number: u64, line: &'a str) -> Holds<'a> {
        let text = line.trim();
        if self.format == Kind::Ass {
            return self.ass(number, text);
        }
        if is_timing(text) {
            self.held = None;
            self.state = State::Cue;
            (self.lines, self.broken) = (0, false);
            return Holds::Nothing;
        }
        let held = self.held.take();
        if text.is_empty() {
            self.untimed = [held, None];
            self.broken = true;
            if self.format != Kind::SubRip {
                self.state = State::Outside;
            }
            return Holds::Nothing;
        }
        self.lines = self.lines.saturating_add(1);
        if self.state == State::Cue && self.broken && self.lines > CUE {
            self.state = State::Outside;
        }
        let is_number = text.bytes().all(|b| b.is_ascii_digit());
        if self.state != State::Outside {
            return if is_number {
                Holds::Nothing
            } else {
                Holds::Text(line)
            };
        }
        let vtt = self.format == Kind::WebVtt;
        if vtt && held.is_none() && starts_block(text) {
            self.state = State::Other;
        } else if held.is_none() && (vtt || is_number) {
            self.held = Some(number);
        } else {
            self.untimed = [held, Some(number)];
        }
        if is_number {
            Holds::Nothing
        } else {
            Holds::Text(line)
        }
    }

    /// The same for a line of an ASS or SSA script: sections headed by a name in brackets, of
    /// `Name: value` lines, and comments after `;` or `!:`.
    fn ass<'a>(&mut self, number: u64, text: &'a str) -> Holds<'a> {
        if text.is_empty() {
            return Holds::Nothing;
        }
        if text.starts_with('[') && text.ends_with(']') {
            self.state = match text.to_ascii_lowercase().as_str() {
                "[events]" => State::Events,
                "[fonts]" | "[graphics]" => State::Attached,
                _ => State::Other,
            };
            return Holds::Text(text);
        }
        if text.starts_with([';', '!']) {
            return Holds::Text(text);
        }
        let named = text.split_once(':');
        match (self.state, named) {
            (State::Events, Some((name, fields))) if is_event(name) => {
                // Nine fields come before a line's text.
                let shown = fields.splitn(10, ',').nth(9);
                return Holds::Text(shown.unwrap_or(fields));
            }
            (State::Attached, _) if is_data(text) => return Holds::Attached,
            (State::Attached, Some(("fontname" | "filename", _))) => return Holds::Text(text),
            (State::Other, Some(_)) => return Holds::Text(text),
            _ => {}
        }
        self.untimed = [Some(number), None];
        Holds::Text(text)
    }
}

/// Whether `line` gives a cue's times: a time, an arrow and another time.
fn is_timing(line: &str) -> bool {
    line.split_once("-->").is_some_and(|(start, end)| {
        let start = start.trim();
        let clock = |c: char| c.is_ascii_digit() || matches!(c, ':' | ',' | '.' | ' ');
        start.starts_with(|c: char| c.is_ascii_digit())
            && start.chars().all(clock)
            && end.trim_start().starts_with(|c: char| c.is_ascii_digit())
    })
}

/// Whether `line` starts a WebVTT block that is no cue.
fn starts_block(line: &str) -> bool {
    ["NOTE", "STYLE", "REGION"].iter().any(|name| {
        line.strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
    })
}

/// Whether an ASS script's events section has lines of this name.
fn is_event(name: &str) -> bool {
    [
        "Format", "Dialogue", "Comment", "Picture", "Sound", "Movie", "Command",
    ]
    .iter()
    .any(|n| name.eq_ignore_ascii_case(n))
}

/// Whether `line` is one of a font's or picture's data: up to 80 characters from `!` to a
/// backquote.
fn is_data(line: &str) -> bool {
    line.len() <= 80 && line.bytes().all(|b| (b'!'..=b'`').contains(&b))
}

/// How many of `text`'s characters are shown: in an ASS script, not what's in braces, nor a
/// drawing, which is written in numbers after `\p1`.
pub(super) fn shown_len(text: &str, format: Kind) -> usize {
    if format != Kind::Ass {
        return text.chars().count();
    }
    let (mut shown, mut drawing) = (0_usize, false);
    let mut rest = text;
    loop {
        let (before, tags) = rest.split_once('{').unwrap_or((rest, ""));
        if !drawing {
            shown = shown.saturating_add(before.chars().count());
        }
        if tags.is_empty() {
            return shown;
        }
        let Some((tags, after)) = tags.split_once('}') else {
            return shown;
        };
        for tag in tags.split('\\') {
            let scale = tag
                .strip_prefix('p')
                .and_then(|p| p.trim().parse::<u32>().ok());
            drawing = scale.map_or(drawing, |s| s > 0);
        }
        rest = after;
    }
}
