//! An event's glyphs placed in a block: its text split at hard breaks and wrapped, each line's
//! runs put in visual order, and the lines stacked. A line is as high as the font size of its
//! largest text (its face's ascent plus descent), and the block as wide as its widest line;
//! each line is aligned left, centred or right within the block, as the event is.

use crate::fonts::Choice;
use crate::shape::{self, Context, Shaped, visual_order};
use crate::wrap;

/// A glyph placed in the block, its origin on the baseline, in pixels from the block's top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placed {
    pub(crate) id: u32,
    pub(crate) choice: Choice,
    pub(crate) look: usize,
    pub(crate) ppem: f32,
    pub(crate) x: f32,
    pub(crate) y: f32,
}

/// The block of an event's text.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Block {
    pub(crate) glyphs: Vec<Placed>,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

/// How to lay an event out.
pub(crate) struct Settings {
    /// The widest a line may be before it wraps, in pixels.
    pub(crate) wrap_width: f32,
    pub(crate) wrap_style: u8,
    /// 0 to align lines left, 1 to centre them, 2 to align them right.
    pub(crate) across: u8,
}

/// A line ready to place: its glyphs from the left, with its width and height.
struct Line {
    glyphs: Vec<Placed>,
    width: f32,
    ascent: f32,
    height: f32,
}

/// Lays out `text`, whose bytes have the looks `looks` and `\n` for hard breaks.
pub(crate) fn lay_out(text: &str, looks: &[usize], cx: &Context<'_>, settings: &Settings) -> Block {
    let mut lines = Vec::new();
    let mut start = 0;
    for hard in text.split('\n') {
        let end = start + hard.len();
        let line_looks = looks.get(start..end).unwrap_or_default().to_vec();
        // An empty line keeps the look of the break before it, for its height.
        let look = looks.get(start.min(looks.len().saturating_sub(1))).copied();
        let shaped = shape::shape(hard.to_owned(), line_looks, cx);
        for range in wrap::lines(
            &shaped.text,
            (&shaped.advances, &shaped.bearings),
            settings.wrap_width,
            settings.wrap_style,
        ) {
            lines.push(line(&shaped, range, look.unwrap_or(0), cx));
        }
        start = end + 1;
    }
    let width = lines.iter().map(|l| l.width).fold(0.0, f32::max);
    let mut block = Block {
        width,
        ..Block::default()
    };
    let mut top = 0.0;
    for line in lines {
        let x = match settings.across {
            0 => 0.0,
            1 => (width - line.width) / 2.0,
            _ => width - line.width,
        };
        let baseline = top + line.ascent;
        block.glyphs.extend(line.glyphs.into_iter().map(|g| Placed {
            x: g.x + x,
            y: g.y + baseline,
            ..g
        }));
        top += line.height;
    }
    block.height = top;
    block
}

/// The part `range` of a shaped line, its runs in visual order.
fn line(
    shaped: &Shaped,
    range: std::ops::Range<usize>,
    empty_look: usize,
    cx: &Context<'_>,
) -> Line {
    let items: Vec<&shape::Item> = shaped
        .items
        .iter()
        .filter(|i| i.start < range.end && i.end > range.start)
        .collect();
    let levels: Vec<_> = items.iter().map(|i| i.level).collect();
    let mut pen = 0.0;
    let mut glyphs = Vec::new();
    let (mut ascent, mut descent) = (0.0f32, 0.0f32);
    for &n in &visual_order(&levels) {
        let Some(item) = items.get(n) else {
            continue;
        };
        let (a, d) = extent(item.look, item.choice, cx);
        ascent = ascent.max(a);
        descent = descent.max(d);
        let Some(choice) = item.choice else {
            continue;
        };
        for g in item.glyphs.iter().filter(|g| range.contains(&g.cluster)) {
            glyphs.push(Placed {
                id: g.id,
                choice,
                look: item.look,
                ppem: item.ppem,
                x: pen + g.x_offset,
                y: -g.y_offset,
            });
            pen += g.advance;
        }
    }
    if items.is_empty() {
        let choice = cx.choices.get(empty_look).copied().flatten();
        (ascent, descent) = extent(empty_look, choice, cx);
    }
    Line {
        glyphs,
        width: pen,
        ascent,
        height: ascent + descent,
    }
}

/// The ascent and descent, in pixels, of text in look `look` drawn with `choice`.
fn extent(look: usize, choice: Option<Choice>, cx: &Context<'_>) -> (f32, f32) {
    let size = cx.looks.get(look).map_or(0.0, |l| l.size as f32) * cx.scale;
    match choice.and_then(|c| cx.fonts.faces.get(c.face)) {
        Some(face) => {
            let line = face.ascent + face.descent;
            (size * face.ascent / line, size * face.descent / line)
        }
        None => (size * 0.8, size * 0.2),
    }
}

#[cfg(test)]
mod tests;
