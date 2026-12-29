//! What the lines of a text subtitle file hold besides timed text: lines outside any cue, very
//! long ones, data written as letters, and commands.

mod commands;
mod parts;

use pieria_core::{Error, Source};

use crate::kind::{Group, Kind};
use crate::part::read;
use crate::report::{Depth, Stretch, Text};
use parts::{Holds, Parts};

/// The most characters a line shows before it's named.
const LONG: usize = 1000;
/// The shortest encoded data named.
const ENCODED: usize = 256;
/// The shortest line that can be one of several of encoded data.
const PIECE: usize = 40;
/// The longest of each list.
const MOST: usize = 1000;

/// What the lines of the file in `source` hold, where it's a text subtitle or, as its name
/// `claimed`, should be one.
pub(crate) fn text<S: Source + ?Sized>(
    source: &S,
    kind: Kind,
    claimed: Option<Group>,
    depth: Depth,
) -> Result<Option<Text>, Error> {
    let named = claimed == Some(Group::Subtitle);
    let format = match kind {
        Kind::SubRip | Kind::Ass | Kind::WebVtt => kind,
        // Cues can still follow a start that's something else.
        Kind::Text | Kind::Script if named => Kind::SubRip,
        _ => return Ok(None),
    };
    // Subtitles for a day of film take less.
    let most = match depth {
        Depth::StartAndEnd => 4 << 20,
        Depth::Everything => 32 << 20,
    };
    let data = read(source, 0, most)?;
    let mut found = inspect(&crate::text::lossy(&data), format);
    found.read = data.len() as u64;
    Ok(Some(found))
}

/// What `text`, in `format`, holds.
fn inspect(text: &str, format: Kind) -> Text {
    let mut out = Text {
        read: 0,
        lines: 0,
        untimed: 0,
        first_untimed: None,
        attached: 0,
        long: Vec::new(),
        encoded: Vec::new(),
        commands: Vec::new(),
    };
    let mut parts = Parts::new(format);
    let mut run = Run::default();
    for line in lines(text) {
        out.lines += 1;
        let number = out.lines;
        let holds = parts.next(number, line);
        for untimed in parts.untimed() {
            out.untimed += 1;
            out.first_untimed.get_or_insert(untimed);
        }
        let shown = match holds {
            // A block of data can be spread over cues.
            Holds::Nothing => continue,
            Holds::Attached => {
                out.attached += 1;
                continue;
            }
            Holds::Text(shown) => shown,
        };
        let length = parts::shown_len(shown, format);
        if length > LONG {
            add(&mut out.long, number, length);
        }
        run.line(number, shown, &mut out.encoded);
        for command in commands::find(line, format) {
            if out.commands.len() < MOST {
                out.commands.push(crate::report::Command {
                    line: number,
                    command: command.to_owned(),
                });
            }
        }
    }
    if let Some(untimed) = parts.end() {
        out.untimed += 1;
        out.first_untimed.get_or_insert(untimed);
    }
    run.end(&mut out.encoded);
    out
}

fn add(list: &mut Vec<Stretch>, line: u64, length: usize) {
    if list.len() < MOST {
        let length = length as u64;
        list.push(Stretch { line, length });
    }
}

/// The lines of `text`, ended by LF, CR LF or a lone CR.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let Some((line, _)) = rest.split_once(['\n', '\r']) else {
            return Some(std::mem::take(&mut rest));
        };
        let after = rest.get(line.len()..).unwrap_or_default();
        rest = after
            .strip_prefix("\r\n")
            .or_else(|| after.get(1..))
            .unwrap_or_default();
        Some(line)
    })
}

/// Consecutive lines that are each one long run of letters and digits.
#[derive(Default)]
struct Run {
    from: u64,
    length: usize,
    letters: Letters,
}

impl Run {
    /// Takes line `number`, which holds `text`, and adds what it ends or holds to `found`.
    fn line(&mut self, number: u64, text: &str, found: &mut Vec<Stretch>) {
        let text = text.trim();
        if text.len() >= PIECE && text.bytes().all(is_encoding) {
            if self.length == 0 {
                self.from = number;
            }
            self.length = self.length.saturating_add(text.len());
            self.letters.add(text);
            return;
        }
        // The last line of a block is as long as what's left, and ends it.
        let last = self.length > 0 && !text.is_empty() && text.bytes().all(is_encoding);
        if last {
            self.length = self.length.saturating_add(text.len());
        }
        self.end(found);
        if last {
            return;
        }
        for word in text.split(|c: char| !u8::try_from(c).is_ok_and(is_encoding)) {
            let mut letters = Letters::default();
            letters.add(word);
            if word.len() >= ENCODED && letters.are_data() {
                add(found, number, word.len());
            }
        }
    }

    fn end(&mut self, found: &mut Vec<Stretch>) {
        let run = std::mem::take(self);
        if run.length >= ENCODED && run.letters.are_data() {
            add(found, run.from, run.length);
        }
    }
}

/// Whether base64 (RFC 4648, either alphabet) or hexadecimal is written with `b`.
fn is_encoding(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_' | b'=')
}

/// Which letters a run is of: a drawn-out scream or a ruled line isn't data.
#[derive(Default)]
struct Letters {
    digits: bool,
    upper: bool,
    lower: bool,
    /// Letters past F, which hexadecimal doesn't use.
    past_f: bool,
}

impl Letters {
    fn add(&mut self, text: &str) {
        for b in text.bytes() {
            self.digits |= b.is_ascii_digit();
            self.upper |= b.is_ascii_uppercase();
            self.lower |= b.is_ascii_lowercase();
            self.past_f |= b.is_ascii_alphabetic() && !b.is_ascii_hexdigit();
        }
    }

    fn are_data(&self) -> bool {
        let hexadecimal = !self.past_f && (self.upper || self.lower);
        self.digits && (hexadecimal || (self.upper && self.lower))
    }
}

#[cfg(test)]
mod tests;
