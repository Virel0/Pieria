//! An event's text read into spans of plain text, each with the look it's drawn with, and the
//! override tags that apply to the whole event (`\an`, `\pos`, `\fad`).
//!
//! Text outside `{…}` is drawn, with three escapes: `\N` breaks the line, `\n` breaks it only
//! under wrap style 2 (elsewhere it's a space), and `\h` is a space no line breaks at. Inside a
//! block, each tag starts with a backslash. The tags this renderer follows are `\b`, `\i`,
//! `\fn`, `\fs`, `\c` and `\1c` to `\4c`, `\alpha` and `\1a` to `\4a`, `\bord`, `\shad`, `\an`,
//! `\pos` and `\fad`; the others are recognised so their names don't read as one of these
//! (`\blur` isn't `\b`), and skipped. Text in drawing mode (`\p1` and up) isn't drawn, as
//! drawings aren't. A block without a backslash is a comment.
//!
//! Only the first [`MAX_CHARS`] characters of an event's text are read: scripts come from
//! files, and a line of a million characters would otherwise be shaped and laid out whole.

use std::collections::HashMap;

use pieria_subs::styles::{Style, colour};

/// The most characters of one event's text drawn; the rest is left out. Real dialogue and
/// signs are a few hundred at most.
pub(crate) const MAX_CHARS: usize = 4096;

/// How a span of text is drawn: the style's values, changed by the tags before it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Look {
    /// The font family asked for.
    pub(crate) font: String,
    /// The font size, in the script's pixels.
    pub(crate) size: f64,
    /// The weight: 400 regular, 700 bold.
    pub(crate) weight: u16,
    pub(crate) italic: bool,
    /// Fill, secondary, outline and shadow colours, 0xBBGGRR.
    pub(crate) colours: [u32; 4],
    /// Their alphas: 0 opaque, 255 clear.
    pub(crate) alphas: [u8; 4],
    /// Outline width and shadow distance, in the script's pixels.
    pub(crate) border: f64,
    pub(crate) shadow: f64,
}

/// A look's values in a form that can be hashed, to find a look already used in a hash map
/// instead of comparing with each.
type LookKey = (String, u64, u16, bool, [u32; 4], [u8; 4], u64, u64);

impl Look {
    fn key(&self) -> LookKey {
        (
            self.font.clone(),
            self.size.to_bits(),
            self.weight,
            self.italic,
            self.colours,
            self.alphas,
            self.border.to_bits(),
            self.shadow.to_bits(),
        )
    }

    /// The look `style` gives before any tag.
    pub(crate) fn of(style: &Style) -> Self {
        let colours = [
            style.primary,
            style.secondary,
            style.outline_colour,
            style.back,
        ];
        Self {
            font: style.font_name.clone(),
            size: style.font_size,
            weight: if style.bold { 700 } else { 400 },
            italic: style.italic,
            colours: colours.map(|c| c & 0x00FF_FFFF),
            alphas: colours.map(|c| (c >> 24) as u8),
            border: style.outline,
            shadow: style.shadow,
        }
    }
}

/// A run of text drawn with one look; `\n` in it breaks the line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Span {
    pub(crate) text: String,
    pub(crate) look: usize,
}

/// An event's text, read.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Parsed {
    /// The spans, in the text's order.
    pub(crate) spans: Vec<Span>,
    /// The looks the spans use.
    pub(crate) looks: Vec<Look>,
    /// `\an`'s alignment, the first one given.
    pub(crate) alignment: Option<u8>,
    /// `\pos`'s point, in the script's pixels, the first one given.
    pub(crate) pos: Option<(f64, f64)>,
    /// `\fad`'s fade-in and fade-out, in milliseconds, the first one given.
    pub(crate) fade: Option<(f64, f64)>,
}

/// Reads `text` with `style`'s look to start from; `\n` breaks lines only if `hard_n`.
pub(crate) fn parse(text: &str, style: &Style, hard_n: bool) -> Parsed {
    let base = Look::of(style);
    let mut reader = Reader {
        parsed: Parsed::default(),
        base: base.clone(),
        look: base,
        drawing: false,
        text: String::new(),
        known: HashMap::new(),
        chars: 0,
    };
    let mut rest = text;
    // Once a `{` has no `}` after it, none later has either: they're all text.
    let mut closed = true;
    while let Some(c) = rest.chars().next() {
        if reader.chars >= MAX_CHARS {
            break;
        }
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
        match c {
            '{' => match closed.then(|| rest.split_once('}')).flatten() {
                Some((block, after)) => {
                    crate::work::count(|w| w.scanned += block.len() as u64 + 1);
                    rest = after;
                    reader.block(block);
                }
                None => {
                    if closed {
                        crate::work::count(|w| w.scanned += rest.len() as u64);
                    }
                    closed = false;
                    reader.push('{');
                }
            },
            '\\' => {
                let shown = match rest.chars().next() {
                    Some('N') => Some('\n'),
                    Some('n') if hard_n => Some('\n'),
                    Some('n') => Some(' '),
                    Some('h') => Some('\u{A0}'),
                    _ => None,
                };
                match shown {
                    Some(shown) => {
                        rest = rest.get(1..).unwrap_or_default();
                        reader.push(shown);
                    }
                    None => reader.push('\\'),
                }
            }
            other => reader.push(other),
        }
    }
    reader.flush();
    reader.parsed
}

struct Reader {
    parsed: Parsed,
    base: Look,
    look: Look,
    drawing: bool,
    /// Text read with the current look, not yet a span.
    text: String,
    /// The looks used so far, by their values.
    known: HashMap<LookKey, usize>,
    /// Characters of text read so far.
    chars: usize,
}

/// Tag names, longest first where one starts another, so the first that matches is the tag.
const NAMES: &[&str] = &[
    "1c", "2c", "3c", "4c", "1a", "2a", "3a", "4a", "alpha", "an", "a", "blur", "bord", "be", "b",
    "clip", "c", "fade", "fad", "fax", "fay", "fe", "fn", "frx", "fry", "frz", "fr", "fscx",
    "fscy", "fsp", "fs", "iclip", "i", "kf", "ko", "k", "K", "move", "org", "pbo", "pos", "p", "q",
    "r", "shad", "s", "t", "u", "xbord", "ybord", "xshad", "yshad",
];

impl Reader {
    fn push(&mut self, c: char) {
        if !self.drawing {
            self.text.push(c);
            self.chars += 1;
        }
    }

    /// Ends the text read so far as a span with the current look.
    fn flush(&mut self) {
        if self.text.is_empty() {
            return;
        }
        crate::work::count(|w| w.looks += 1);
        let looks = &mut self.parsed.looks;
        let look = *self.known.entry(self.look.key()).or_insert_with(|| {
            looks.push(self.look.clone());
            looks.len() - 1
        });
        let text = std::mem::take(&mut self.text);
        match self.parsed.spans.last_mut() {
            Some(last) if last.look == look => last.text.push_str(&text),
            _ => self.parsed.spans.push(Span { text, look }),
        }
    }

    /// Applies the tags of one `{…}` block.
    fn block(&mut self, block: &str) {
        self.flush();
        for (name, value) in tags(block) {
            self.tag(name, value);
        }
    }

    fn tag(&mut self, name: &str, value: &str) {
        let look = &mut self.look;
        let base = &self.base;
        match name {
            "b" => {
                look.weight = match number(value) {
                    Some(1.0) => 700,
                    Some(v) if v >= 100.0 => v.min(900.0) as u16,
                    Some(_) => 400,
                    None => base.weight,
                }
            }
            "i" => look.italic = number(value).map_or(base.italic, |v| v != 0.0),
            "fn" => {
                let font = value.trim();
                look.font = if font.is_empty() {
                    base.font.clone()
                } else {
                    font.to_owned()
                };
            }
            "fs" => look.size = number(value).filter(|&v| v > 0.0).unwrap_or(base.size),
            "c" | "1c" | "2c" | "3c" | "4c" => {
                let i = colour_index(name);
                if let Some(slot) = look.colours.get_mut(i) {
                    *slot = if value.trim().is_empty() {
                        base.colours.get(i).copied().unwrap_or(0)
                    } else {
                        colour(value) & 0x00FF_FFFF
                    };
                }
            }
            "alpha" => {
                let alpha = alpha(value, None);
                look.alphas = alpha.map_or(base.alphas, |a| [a; 4]);
            }
            "1a" | "2a" | "3a" | "4a" => {
                let i = colour_index(name);
                if let Some(slot) = look.alphas.get_mut(i) {
                    *slot = alpha(value, base.alphas.get(i).copied()).unwrap_or(0);
                }
            }
            "bord" => look.border = number(value).filter(|&v| v >= 0.0).unwrap_or(base.border),
            "shad" => look.shadow = number(value).filter(|&v| v >= 0.0).unwrap_or(base.shadow),
            "p" => self.drawing = number(value).is_some_and(|v| v > 0.0),
            "an" => {
                let align = number(value).filter(|v| (1.0..=9.0).contains(v));
                if self.parsed.alignment.is_none() {
                    self.parsed.alignment = align.map(|v| v as u8);
                }
            }
            "pos" => {
                if self.parsed.pos.is_none()
                    && let [x, y] = arguments(value)[..]
                {
                    self.parsed.pos = Some((x, y));
                }
            }
            "fad" => {
                if self.parsed.fade.is_none()
                    && let [fade_in, fade_out] = arguments(value)[..]
                {
                    self.parsed.fade = Some((fade_in.max(0.0), fade_out.max(0.0)));
                }
            }
            _ => {}
        }
    }
}

/// The tags of a block, as (name, value): a value in brackets is given without them.
fn tags(block: &str) -> Vec<(&'static str, &str)> {
    let mut found = Vec::new();
    let mut rest = block;
    while let Some(start) = rest.find('\\') {
        rest = rest.get(start + 1..).unwrap_or_default();
        let body = rest.trim_start();
        let Some(name) = NAMES.iter().find(|n| body.starts_with(**n)) else {
            continue;
        };
        let after = body.get(name.len()..).unwrap_or_default().trim_start();
        let (value, next) = match after.strip_prefix('(') {
            Some(inner) => {
                let end = bracket_end(inner);
                (
                    inner.get(..end).unwrap_or(inner),
                    inner.get(end + 1..).unwrap_or_default(),
                )
            }
            None => {
                let end = after.find('\\').unwrap_or(after.len());
                (
                    after.get(..end).unwrap_or_default(),
                    after.get(end..).unwrap_or_default(),
                )
            }
        };
        found.push((*name, value));
        rest = next;
    }
    found
}

/// Where the bracket opened before `inner` closes: the matching `)`, or the end.
fn bracket_end(inner: &str) -> usize {
    let mut depth = 0usize;
    for (i, c) in inner.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return i,
            ')' => depth -= 1,
            _ => {}
        }
    }
    inner.len()
}

fn colour_index(name: &str) -> usize {
    match name.as_bytes().first() {
        Some(b'2') => 1,
        Some(b'3') => 2,
        Some(b'4') => 3,
        _ => 0,
    }
}

/// An alpha value, `&HAA&`: the low byte of the number; `default` when there's none.
fn alpha(value: &str, default: Option<u8>) -> Option<u8> {
    if value.trim().is_empty() {
        return default;
    }
    Some((colour(value) & 0xFF) as u8)
}

/// The number at the start of `value`, if there is one.
fn number(value: &str) -> Option<f64> {
    let value = value.trim();
    let end = value
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || (i == 0 && matches!(c, '-' | '+'))))
        .map_or(value.len(), |(i, _)| i);
    value
        .get(..end)?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

/// The numbers of a bracketed value, `(a, b, …)`; any that isn't one ends the list.
fn arguments(value: &str) -> Vec<f64> {
    value.split(',').map_while(number).collect()
}

#[cfg(test)]
mod tests;
