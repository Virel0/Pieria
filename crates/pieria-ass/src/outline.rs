//! Glyph outlines from `skrifa` turned into `tiny-skia` paths in frame pixels, one set per look.
//!
//! Scripts and fonts come from files, so the work is bounded: a glyph whose reach (from its
//! face's bounding box, plus the look's outline and shadow) misses the frame isn't drawn at all,
//! an event's paths hold at most [`MAX_POINTS`] points (glyphs past that aren't drawn), and at
//! most [`MAX_SCALERS`] scalers are kept, the oldest dropped first. Every call into the font
//! crates and into `tiny-skia` runs under [`guard`].

use std::collections::VecDeque;

use skrifa::font::glyph::outline::PathSink;
use skrifa::{DrawMemory, GlyphId, ScalerFont};
use tiny_skia::{LineJoin, Path, PathBuilder, Rect, Stroke};

use crate::fonts::{Fonts, guard};
use crate::layout::{Block, Placed};
use crate::tags::Look;

/// How far a slanted face leans: x moves by this much of the height above the baseline, as
/// libass was seen to slant (about 18.8 degrees).
const SLANT: f32 = 0.34;
/// How much a face is made bolder, as a share of its pixels per em: its outline grows by this
/// much across and up, its left and bottom edges staying put and its advance unchanged, as
/// libass was seen to embolden.
const EMBOLDEN: f32 = 1.0 / 64.0;
/// The most points one event's glyph paths may hold. A line of dialogue takes a few thousand.
pub(crate) const MAX_POINTS: usize = 1 << 16;
/// The most scalers kept: one per face and size. A scaler for a font asking for the most
/// hinting memory takes about 1.25 MB, so this bounds the cache to about 20 MB.
pub(crate) const MAX_SCALERS: usize = 16;

/// Scalers by face and size, kept between events, the oldest dropped past [`MAX_SCALERS`].
#[derive(Default)]
pub(crate) struct Scalers {
    scalers: VecDeque<((usize, u32), Option<ScalerFont>)>,
}

impl Scalers {
    fn get(&mut self, fonts: &Fonts, face: usize, ppem: f32) -> Option<&ScalerFont> {
        let key = (face, ppem.to_bits());
        let at = match self.scalers.iter().position(|(k, _)| *k == key) {
            Some(at) => at,
            None => {
                if self.scalers.len() >= MAX_SCALERS {
                    self.scalers.pop_front();
                }
                let font = fonts.faces.get(face).map(|f| f.font.clone());
                let scaler = font.and_then(|font| guard(|| ScalerFont::unhinted(font, Some(ppem))));
                self.scalers.push_back((key, scaler));
                self.scalers.len() - 1
            }
        };
        self.scalers.get(at)?.1.as_ref()
    }

    /// How many scalers are kept.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.scalers.len()
    }
}

/// One look's glyphs as paths in frame pixels: the glyphs, and the widening that makes them
/// bold if their face isn't.
pub(crate) struct Shapes {
    pub(crate) fill: Option<Path>,
    pub(crate) embolden: Option<Path>,
    /// How much `embolden` widens the glyphs, in pixels.
    pub(crate) grow: f32,
}

/// What drawing an event needs besides its block.
pub(crate) struct Canvas<'a> {
    pub(crate) fonts: &'a Fonts,
    pub(crate) looks: &'a [Look],
    /// Frame pixels per script pixel, across and down, for outlines and shadows.
    pub(crate) border_scale: (f32, f32),
    pub(crate) frame: (u32, u32),
    pub(crate) limits: &'a pieria_core::Limits,
}

impl Canvas<'_> {
    /// How far `look`'s outline and shadow reach beyond its glyphs, in frame pixels.
    pub(crate) fn margin(&self, look: &Look) -> f32 {
        let (sx, sy) = self.border_scale;
        (look.border * 2.0 + look.shadow) as f32 * sx.max(sy)
    }
}

/// The glyph paths of `block` at `origin`, one set per look.
pub(crate) fn outlines(
    block: &Block,
    origin: (f32, f32),
    canvas: &Canvas<'_>,
    scalers: &mut Scalers,
) -> (Vec<Shapes>, usize) {
    let mut builders: Vec<PathBuilder> = canvas.looks.iter().map(|_| PathBuilder::new()).collect();
    let mut widths: Vec<f32> = vec![0.0; canvas.looks.len()];
    let mut points = 0usize;
    for glyph in &block.glyphs {
        if points >= MAX_POINTS {
            break;
        }
        if !reaches_frame(glyph, origin, canvas) {
            continue;
        }
        let Some(scaler) = scalers.get(canvas.fonts, glyph.choice.face, glyph.ppem) else {
            continue;
        };
        let Some(builder) = builders.get_mut(glyph.look) else {
            continue;
        };
        let shift = if glyph.choice.embolden {
            glyph.ppem * EMBOLDEN / 2.0
        } else {
            0.0
        };
        let mut pen = Pen {
            builder,
            x: origin.0 + glyph.x + shift,
            y: origin.1 + glyph.y - shift,
            slant: if glyph.choice.slant { SLANT } else { 0.0 },
            points: &mut points,
        };
        let drawn = guard(|| {
            scaler
                .outline(GlyphId::new(glyph.id))
                .map(|outline| outline.draw(DrawMemory::Scratch, &mut pen))
        });
        // A glyph that fails or panics part way leaves an open contour; closing it keeps the
        // path well formed.
        if !matches!(drawn, Some(Some(Ok(_)))) {
            let _ = guard(|| pen.builder.close());
        }
        if glyph.choice.embolden
            && let Some(w) = widths.get_mut(glyph.look)
        {
            *w = w.max(glyph.ppem * EMBOLDEN);
        }
    }
    let shapes = builders
        .into_iter()
        .zip(widths)
        .map(|(builder, width)| {
            let fill = guard(|| builder.finish()).flatten();
            let embolden = fill.as_ref().filter(|_| width > 0.0).and_then(|f| {
                let stroke = Stroke {
                    width,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                guard(|| f.stroke(&stroke, 1.0)).flatten()
            });
            Shapes {
                fill,
                embolden,
                grow: width,
            }
        })
        .collect();
    crate::work::count(|w| w.points += points as u64);
    (shapes, points)
}

/// Whether `glyph` may draw inside the frame: its face's reach around its origin, widened by
/// its look's outline and shadow, meets the frame.
fn reaches_frame(glyph: &Placed, origin: (f32, f32), canvas: &Canvas<'_>) -> bool {
    let Some(face) = canvas.fonts.faces.get(glyph.choice.face) else {
        return false;
    };
    let margin = canvas
        .looks
        .get(glyph.look)
        .map_or(0.0, |l| canvas.margin(l))
        + 2.0;
    let [left, down, right, up] = face.reach.map(|r| r * glyph.ppem);
    // A slant moves the top across by up to the slant times the height, and emboldening adds a
    // little more on the right and top.
    let lean = up * SLANT + glyph.ppem * EMBOLDEN;
    let (x, y) = (origin.0 + glyph.x, origin.1 + glyph.y);
    let reach = Rect::from_ltrb(
        x - left - margin,
        y - up - lean - margin,
        x + right + lean + margin,
        y + down + margin,
    );
    let (w, h) = canvas.frame;
    reach.is_some_and(|r| {
        r.right() > 0.0 && r.bottom() > 0.0 && r.left() < w as f32 && r.top() < h as f32
    })
}

/// How far right of its origin glyph `id` of `font` reaches at `ppem` pixels per em, slanted
/// and made bolder as `slant` and `embolden` say: the rightmost point of its outline, control
/// points included. None if it has no outline or reading it fails.
pub(crate) fn ink_right(
    font: &skrifa::font::Font,
    id: u32,
    ppem: f32,
    slant: bool,
    embolden: bool,
) -> Option<f32> {
    let scaler = guard(|| ScalerFont::unhinted(font.clone(), Some(ppem)))?;
    let mut reach = Reach {
        slant: if slant { SLANT } else { 0.0 },
        right: None,
    };
    guard(|| {
        scaler
            .outline(GlyphId::new(id))
            .map(|outline| outline.draw(DrawMemory::Scratch, &mut reach))
    });
    let grow = if embolden { ppem * EMBOLDEN } else { 0.0 };
    reach.right.map(|r| r + grow).filter(|r| r.is_finite())
}

/// The rightmost point of an outline, slanted.
struct Reach {
    slant: f32,
    right: Option<f32>,
}

impl Reach {
    fn at(&mut self, x: f32, y: f32) {
        let x = x + y * self.slant;
        self.right = Some(self.right.map_or(x, |r| r.max(x)));
    }
}

impl PathSink for Reach {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.at(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.at(cx, cy);
        self.at(x, y);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.at(cx0, cy0);
        self.at(cx1, cy1);
        self.at(x, y);
    }
    fn close(&mut self) {}
}

/// Turns a glyph's outline, in pixels with y up from its origin, into frame pixels, counting
/// the points it adds.
struct Pen<'a> {
    builder: &'a mut PathBuilder,
    x: f32,
    y: f32,
    slant: f32,
    points: &'a mut usize,
}

impl Pen<'_> {
    fn at(&mut self, x: f32, y: f32) -> (f32, f32) {
        *self.points = self.points.saturating_add(1);
        (self.x + x + y * self.slant, self.y - y)
    }
}

impl PathSink for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.line_to(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let ((cx, cy), (x, y)) = (self.at(cx, cy), self.at(x, y));
        self.builder.quad_to(cx, cy, x, y);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let ((cx0, cy0), (cx1, cy1), (x, y)) =
            (self.at(cx0, cy0), self.at(cx1, cy1), self.at(x, y));
        self.builder.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }
    fn close(&mut self) {
        self.builder.close();
    }
}

#[cfg(test)]
mod tests;
