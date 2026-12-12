//! One line of an event's text (up to a hard break) turned into glyphs: each character given a
//! face, the line's bidirectional levels worked out (Unicode's algorithm, UAX 9, through
//! `unicode-bidi`), and each run of one look, face and level shaped through `harfrust`.

use harfrust::{Buffer, Direction, Feature, ShapeOptions, ShaperFont, Tag};
use skrifa::GlyphId;
use unicode_bidi::{BidiInfo, Level};

use crate::fonts::{Choice, Fonts, guard};
use crate::outline;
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
    /// Where its ink starts and ends across, from its origin; both 0 if it has none.
    pub(crate) ink: (f32, f32),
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
    /// Where it starts a character, how far its ink starts after the pen and ends before the
    /// pen's next place, in pixels.
    pub(crate) bearings: Vec<(f32, f32)>,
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
    for item in &mut items {
        item.glyphs = shape_item(&text, item, cx.fonts);
    }
    correct_italics(&text, &looks, &mut items, cx);
    let mut advances = vec![0.0; text.len()];
    let mut bearings: Vec<Option<(f32, f32)>> = vec![None; text.len()];
    for item in &items {
        for glyph in &item.glyphs {
            let ink = (glyph.x_offset + glyph.ink.0, glyph.x_offset + glyph.ink.1);
            if let Some(b) = bearings.get_mut(glyph.cluster) {
                // A character of several glyphs: its first glyph's start, its last one's end.
                let lead = b.map_or(ink.0, |(lead, _)| lead);
                *b = Some((lead, glyph.advance - ink.1));
            }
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
        bearings: bearings
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect(),
    }
}

/// Moves text that follows italic text on, as libass was seen to: where a character in an
/// italic look is followed by one that isn't, the last italic character that isn't a space
/// gets a wider advance, by how far its glyph (slanted where its face isn't italic) reaches
/// past it, where that character is laid out left to right.
fn correct_italics(text: &str, looks: &[usize], items: &mut [Item], cx: &Context<'_>) {
    let italic = |look: usize| cx.looks.get(look).is_some_and(|l| l.italic);
    let mut last: Option<usize> = None;
    let mut was_italic = false;
    for (i, c) in text.char_indices() {
        let now = italic(looks.get(i).copied().unwrap_or(0));
        if was_italic
            && !now
            && let Some(at) = last.take()
        {
            add_overhang(items, at, cx);
        }
        if !now {
            last = None;
        } else if !c.is_whitespace() {
            last = Some(i);
        }
        was_italic = now;
    }
}

/// Widens the advance of the glyph for the character at byte `at` by how far its ink reaches
/// past that advance, if it does.
fn add_overhang(items: &mut [Item], at: usize, cx: &Context<'_>) {
    // Only left to right: in a right-to-left run the widened advance would open a gap inside
    // the italic word (and break joining in Arabic); libass wasn't measured there.
    let Some(item) = items
        .iter_mut()
        .find(|it| it.start <= at && at < it.end && !it.level.is_rtl())
    else {
        return;
    };
    let (Some(choice), ppem) = (item.choice, item.ppem) else {
        return;
    };
    let Some(face) = cx.fonts.faces.get(choice.face) else {
        return;
    };
    let glyph = item
        .glyphs
        .iter_mut()
        .filter(|g| g.cluster <= at)
        .max_by_key(|g| g.cluster);
    let Some(glyph) = glyph else {
        return;
    };
    let right = outline::ink_right(&face.font, glyph.id, ppem, choice.slant, choice.embolden);
    if let Some(right) = right {
        let over = right + glyph.x_offset - glyph.advance;
        if over > 0.0 {
            glyph.advance += over;
        }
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
    let metrics = face.font.glyph_metrics();
    let ink = |id: u32| {
        let extents = guard(|| metrics.extents(GlyphId::new(id))).flatten();
        extents.map_or((0.0, 0.0), |e| {
            let (left, width) = (e.x_bearing * to_px, e.width * to_px);
            if left.is_finite() && width.is_finite() {
                (left, left + width)
            } else {
                (0.0, 0.0)
            }
        })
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
                ink: ink(info.glyph_id),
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
