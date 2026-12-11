//! One line of an event's text (up to a hard break) turned into glyphs: each character given a
//! face, the line's bidirectional levels worked out (Unicode's algorithm, UAX 9, through
//! `unicode-bidi`), and each run of one look, face and level shaped through `harfrust`.

use harfrust::{Buffer, Direction, Feature, ShapeOptions, ShaperFont, Tag};
use unicode_bidi::{BidiInfo, Level};

use crate::fonts::{Choice, Fonts, guard};
use crate::tags::Look;

/// A shaped glyph, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glyph {
    pub(crate) id: u32,
    /// Where its character starts in the line's text.
    pub(crate) cluster: usize,
    pub(crate) advance: f32,
    pub(crate) x_offset: f32,
    pub(crate) y_offset: f32,
}

/// A run of the line in one look, face and direction, with its glyphs in visual order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Item {
    /// The bytes of the line it covers.
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) look: usize,
    pub(crate) choice: Option<Choice>,
    /// Pixels per em it's drawn at.
    pub(crate) ppem: f32,
    pub(crate) level: Level,
    pub(crate) glyphs: Vec<Glyph>,
}

/// A line's text with each byte's look, shaped.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shaped {
    pub(crate) text: String,
    /// The look of each byte of `text`.
    pub(crate) looks: Vec<usize>,
    pub(crate) items: Vec<Item>,
    /// The width each byte adds to the line where it starts a character, in pixels.
    pub(crate) advances: Vec<f32>,
}

/// What shaping needs to know about the event.
pub(crate) struct Context<'a> {
    pub(crate) fonts: &'a Fonts,
    pub(crate) looks: &'a [Look],
    /// The face chosen for each look.
    pub(crate) choices: &'a [Option<Choice>],
    /// Frame pixels per script pixel, down.
    pub(crate) scale: f32,
}

/// Shapes `text`, whose bytes have the looks `looks`.
pub(crate) fn shape(text: String, looks: Vec<usize>, cx: &Context<'_>) -> Shaped {
    let bidi = BidiInfo::new(&text, None);
    let mut items: Vec<Item> = Vec::new();
    for (i, c) in text.char_indices() {
        let look = looks.get(i).copied().unwrap_or(0);
        let level = bidi.levels.get(i).copied().unwrap_or_else(Level::ltr);
        let choice = face_for(c, look, cx);
        match items.last_mut() {
            Some(last) if last.look == look && last.choice == choice && last.level == level => {
                last.end = i + c.len_utf8();
            }
            _ => {
                let size = cx.looks.get(look).map_or(0.0, |l| l.size as f32) * cx.scale;
                let ppem = choice
                    .and_then(|ch| cx.fonts.faces.get(ch.face))
                    .map_or(size, |f| f.ppem(size));
                items.push(Item {
                    start: i,
                    end: i + c.len_utf8(),
                    look,
                    choice,
                    ppem,
                    level,
                    glyphs: Vec::new(),
                })
            }
        }
    }
    let mut advances = vec![0.0; text.len()];
    for item in &mut items {
        item.glyphs = shape_item(&text, item, cx.fonts);
        for glyph in &item.glyphs {
            if let Some(a) = advances.get_mut(glyph.cluster) {
                *a += glyph.advance;
            }
        }
    }
    Shaped {
        text,
        looks,
        items,
        advances,
    }
}

/// The face character `c` is drawn with: its look's, unless that face lacks it and a fallback
/// face has it.
fn face_for(c: char, look: usize, cx: &Context<'_>) -> Option<Choice> {
    let choice = cx.choices.get(look).copied().flatten();
    if c.is_whitespace() || c.is_control() {
        return choice;
    }
    match choice {
        Some(ch) if cx.fonts.has(ch.face, c) => Some(ch),
        _ => match cx
            .fonts
            .fallback_for(c, choice.map_or(usize::MAX, |ch| ch.face))
        {
            Some(face) => Some(Choice {
                face,
                ..choice.unwrap_or(Choice {
                    face,
                    embolden: false,
                    slant: false,
                })
            }),
            None => choice,
        },
    }
}

/// The glyphs of one item, in visual order; none if it has no face or shaping panicked.
fn shape_item(text: &str, item: &Item, fonts: &Fonts) -> Vec<Glyph> {
    let Some(face) = item.choice.and_then(|ch| fonts.faces.get(ch.face)) else {
        return Vec::new();
    };
    let Some(run) = text.get(item.start..item.end) else {
        return Vec::new();
    };
    let to_px = if face.units_per_em > 0.0 {
        item.ppem / face.units_per_em
    } else {
        0.0
    };
    guard(|| {
        let mut buffer = Buffer::new();
        buffer.push_str(run);
        buffer.set_direction(if item.level.is_rtl() {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        });
        buffer.guess_segment_properties();
        let shaper = ShaperFont::new(&face.font);
        // Kerning is off, as libass leaves it unless a script asks for it, as VSFilter did.
        let features = [Feature::new(Tag::new(b"kern"), 0, ..)];
        let options = ShapeOptions::new().features(&features);
        if harfrust::shape(&shaper, &mut buffer, options).is_err() {
            return Vec::new();
        }
        buffer
            .glyph_infos()
            .iter()
            .zip(buffer.glyph_positions())
            .map(|(info, pos)| Glyph {
                id: info.glyph_id,
                cluster: item.start + info.cluster as usize,
                advance: pos.x_advance as f32 * to_px,
                x_offset: pos.x_offset as f32 * to_px,
                y_offset: pos.y_offset as f32 * to_px,
            })
            .collect()
    })
    .unwrap_or_default()
}

/// The order to draw `levels`' runs in, left to right: rule L2 of UAX 9, which reverses each
/// stretch at or above each odd level, from the highest level down.
pub(crate) fn visual_order(levels: &[Level]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let highest = levels.iter().map(|l| l.number()).max().unwrap_or(0);
    let lowest_odd = levels
        .iter()
        .map(|l| l.number())
        .filter(|n| n % 2 == 1)
        .min()
        .unwrap_or(highest.saturating_add(1));
    let mut level = highest;
    while level >= lowest_odd && level > 0 {
        let mut i = 0;
        while i < order.len() {
            let at = |j: usize| {
                order
                    .get(j)
                    .and_then(|&k| levels.get(k))
                    .is_some_and(|l| l.number() >= level)
            };
            if at(i) {
                let mut end = i;
                while at(end) {
                    end += 1;
                }
                if let Some(stretch) = order.get_mut(i..end) {
                    stretch.reverse();
                }
                i = end;
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    order
}

#[cfg(test)]
mod tests;
