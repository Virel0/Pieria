//! Where a line too wide for the frame breaks, by the script's wrap style. Lines break only at
//! spaces (U+0020; `\h` doesn't break), and the space a line breaks at isn't drawn. A line fits
//! when its ink does, from where its first character's ink starts to where its last one's
//! ends, as libass was seen to fit lines: the blank either side of the outer glyphs doesn't
//! count.
//!
//! - Style 1 breaks at the last space that keeps each line within the width.
//! - Styles 0 and 3 start from that and then even the lines out, moving a word down a line
//!   while that brings two neighbouring lines closer in width. ASS describes style 0 as keeping
//!   the upper line wider and style 3 the lower, but libass was seen to wrap both the same way,
//!   by this rule, so Pieria does too.
//! - Style 2 doesn't wrap.

use std::ops::Range;

/// The lines of `text` (byte ranges) within `width` pixels, where `advances` gives each byte's
/// width, glyphs inked from edge to edge.
#[cfg(test)]
pub(crate) fn wrap(text: &str, advances: &[f32], width: f32, style: u8) -> Vec<Range<usize>> {
    lines(text, (advances, &[]), width, style)
}

/// The lines of `text` (byte ranges) whose ink lies within `width` pixels, where `advances`
/// gives each byte's width and `bearings` how far its character's ink starts after the pen
/// and ends before its next place (none, where it's left out).
pub(crate) fn lines(
    text: &str,
    (advances, bearings): (&[f32], &[(f32, f32)]),
    width: f32,
    style: u8,
) -> Vec<Range<usize>> {
    let words = words(text, advances, bearings);
    let all = 0..text.len();
    if style == 2 || words.len() < 2 {
        return vec![all];
    }
    // Each line, as the index of its first word; the first line starts at word 0.
    let mut starts = vec![0usize];
    let mut line_width = 0.0f32;
    for (i, word) in words.iter().enumerate() {
        let first = *starts.last().unwrap_or(&0);
        let added = if i == first {
            word.width
        } else {
            line_width + word.space + word.width
        };
        let lead = words.get(first).map_or(0.0, |w| w.lead);
        if added - lead - word.trail > width && i > first {
            starts.push(i);
            line_width = word.width;
        } else {
            line_width = added;
        }
    }
    if style != 1 {
        even_out(&words, &mut starts, width);
    }
    let mut lines = Vec::with_capacity(starts.len());
    for (n, &first) in starts.iter().enumerate() {
        let last = starts.get(n + 1).map_or(words.len(), |&next| next) - 1;
        let start = words.get(first).map_or(0, |w| w.start);
        let end = words.get(last).map_or(text.len(), |w| w.end);
        lines.push(start..end);
    }
    if let Some(first) = lines.first_mut() {
        first.start = 0;
    }
    if let Some(last) = lines.last_mut() {
        last.end = text.len();
    }
    lines
}

/// A word: the bytes between spaces, its width, the width of the space before it, and the
/// blank before its first character's ink and after its last one's.
#[derive(Debug, Clone, Copy)]
struct Word {
    start: usize,
    end: usize,
    width: f32,
    space: f32,
    lead: f32,
    trail: f32,
}

fn words(text: &str, advances: &[f32], bearings: &[(f32, f32)]) -> Vec<Word> {
    let width = |r: Range<usize>| advances.get(r).map_or(0.0, |a| a.iter().sum::<f32>());
    let bearing = |at: usize| bearings.get(at).copied().unwrap_or_default();
    let mut words = Vec::new();
    let mut start = 0;
    let mut space = 0.0;
    // Where the last character before `i` starts.
    let mut previous = 0;
    for (i, c) in text.char_indices() {
        if c == ' ' {
            if i > start {
                words.push(Word {
                    start,
                    end: i,
                    width: width(start..i),
                    space,
                    lead: bearing(start).0,
                    trail: bearing(previous).1,
                });
                space = 0.0;
            }
            space += width(i..i + 1);
            start = i + 1;
        }
        previous = i;
    }
    if start < text.len() || words.is_empty() {
        words.push(Word {
            start,
            end: text.len(),
            width: width(start..text.len()),
            space,
            lead: bearing(start).0,
            trail: bearing(previous).1,
        });
    }
    words
}

/// Moves words down a line while that makes neighbouring lines closer in width without its
/// ink passing `width`.
fn even_out(words: &[Word], starts: &mut [usize], width: f32) {
    let line_width = |first: usize, end: usize| {
        let mut w = 0.0;
        for (i, word) in words.iter().enumerate().take(end).skip(first) {
            w += word.width + if i > first { word.space } else { 0.0 };
        }
        w
    };
    let ink = |first: usize, end: usize| {
        let lead = words.get(first).map_or(0.0, |w| w.lead);
        let trail = end
            .checked_sub(1)
            .and_then(|l| words.get(l))
            .map_or(0.0, |w| w.trail);
        line_width(first, end) - lead - trail
    };
    // Each move shortens a line by a word, so this ends; the bound keeps it cheap anyway.
    for _ in 0..words.len().saturating_mul(starts.len()) {
        let mut moved = false;
        for n in 1..starts.len() {
            let (Some(&first), Some(&split)) = (starts.get(n - 1), starts.get(n)) else {
                continue;
            };
            let end = starts.get(n + 1).copied().unwrap_or(words.len());
            if split <= first + 1 {
                continue;
            }
            let (upper, lower) = (line_width(first, split), line_width(split, end));
            let (new_upper, new_lower) = (line_width(first, split - 1), line_width(split - 1, end));
            let closer = (new_upper - new_lower).abs() < (upper - lower).abs();
            if ink(split - 1, end) <= width && closer {
                if let Some(s) = starts.get_mut(n) {
                    *s = split - 1;
                }
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
