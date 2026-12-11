//! Drawing a laid-out event into an RGBA picture with `tiny-skia`: glyph outlines from `skrifa`
//! become paths, and each look's text is drawn in three layers, all shadows first, then all
//! outlines, then all fills, so no outline covers a neighbouring letter's fill. The outline is
//! the glyphs widened by the border width on every side (a stroke with round joins, plus the
//! glyphs themselves); the shadow is the outline's shape (or the glyphs', without one) moved
//! down and right by the shadow distance. A face without bold is made bolder by widening its
//! glyphs, and a face without italic is slanted.

use std::collections::HashMap;

use pieria_core::{Error, Limits};
use skrifa::font::glyph::outline::PathSink;
use skrifa::{DrawMemory, GlyphId, ScalerFont};
use tiny_skia::{
    Color, FillRule, IntRect, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, Rect,
    Stroke, Transform,
};

use crate::Image;
use crate::fonts::{Fonts, guard};
use crate::layout::Block;
use crate::tags::Look;

/// How far a slanted face leans: x moves by this much of the height above the baseline, as
/// libass was seen to slant (about 18.8 degrees).
const SLANT: f32 = 0.34;
/// How much a face is made bolder, as a share of its pixels per em: its outline grows by this
/// much across and up, its left and bottom edges staying put and its advance unchanged, as
/// libass was seen to embolden.
const EMBOLDEN: f32 = 1.0 / 64.0;

/// Scalers by face and size, kept between events.
#[derive(Default)]
pub(crate) struct Scalers {
    scalers: HashMap<(usize, u32), Option<ScalerFont>>,
}

impl Scalers {
    fn get(&mut self, fonts: &Fonts, face: usize, ppem: f32) -> Option<&ScalerFont> {
        // Cached scalers are kept for the renderer's life; a script's sizes are few.
        self.scalers
            .entry((face, ppem.to_bits()))
            .or_insert_with(|| {
                let font = fonts.faces.get(face)?.font.clone();
                guard(|| ScalerFont::unhinted(font, Some(ppem)))
            })
            .as_ref()
    }
}

/// One look's glyphs as paths in frame pixels: the glyphs, and the widening that makes them
/// bold if their face isn't.
struct Shapes {
    fill: Option<Path>,
    embolden: Option<Path>,
    /// How much `embolden` widens the glyphs, in pixels.
    grow: f32,
}

/// What [`draw`] needs besides the block.
pub(crate) struct Canvas<'a> {
    pub(crate) fonts: &'a Fonts,
    pub(crate) looks: &'a [Look],
    /// Frame pixels per script pixel, across and down, for outlines and shadows.
    pub(crate) border_scale: (f32, f32),
    pub(crate) frame: (u32, u32),
    pub(crate) limits: &'a Limits,
}

/// Draws `block`, its top left at `origin` in the frame, as a picture of the part inside the
/// frame; None if nothing of it is.
pub(crate) fn draw(
    block: &Block,
    origin: (f32, f32),
    canvas: &Canvas<'_>,
    scalers: &mut Scalers,
) -> Result<Option<Image>, Error> {
    let shapes = outlines(block, origin, canvas, scalers);
    let mut bounds: Option<Rect> = None;
    for (look, shape) in shapes.iter().enumerate() {
        let Some(fill) = &shape.fill else { continue };
        let style = canvas.looks.get(look);
        let (sx, sy) = canvas.border_scale;
        let grow = style.map_or(0.0, |l| (l.border * 2.0 + l.shadow) as f32 * sx.max(sy))
            + shape.grow
            + 2.0;
        let b = fill.bounds();
        let grown = Rect::from_ltrb(
            b.left() - grow,
            b.top() - grow,
            b.right() + grow,
            b.bottom() + grow,
        );
        bounds = match (bounds, grown) {
            (Some(a), Some(b)) => Rect::from_ltrb(
                a.left().min(b.left()),
                a.top().min(b.top()),
                a.right().max(b.right()),
                a.bottom().max(b.bottom()),
            ),
            (a, b) => a.or(b),
        };
    }
    let Some(area) = bounds.and_then(|b| clip(b, canvas.frame)) else {
        return Ok(None);
    };
    // The picture, and two masks of a byte a pixel to draw it through.
    let bytes = u64::from(area.width()) * u64::from(area.height()) * 6;
    canvas.limits.allocation(bytes, 0)?;
    let Some(mut pixmap) = Pixmap::new(area.width(), area.height()) else {
        return Ok(None);
    };
    let (Some(mask), Some(under)) = (
        Mask::new(area.width(), area.height()),
        Mask::new(area.width(), area.height()),
    ) else {
        return Ok(None);
    };
    let mut masks = [mask, under];
    let to_local = Transform::from_translate(-(area.x() as f32), -(area.y() as f32));
    for layer in [Layer::Shadow, Layer::Outline, Layer::Fill] {
        for (look, shape) in shapes.iter().enumerate() {
            if let Some(style) = canvas.looks.get(look) {
                paint(
                    &mut pixmap,
                    &mut masks,
                    shape,
                    style,
                    layer,
                    canvas.border_scale,
                    to_local,
                );
            }
        }
    }
    Ok(Some(Image {
        x: area.x(),
        y: area.y(),
        width: area.width(),
        height: area.height(),
        pixels: pixmap.take().into(),
        alpha: 255,
    }))
}

#[derive(Clone, Copy, PartialEq)]
enum Layer {
    Shadow,
    Outline,
    Fill,
}

/// Paints one look's `layer` onto `pixmap`, through the first of `masks`; the second holds the
/// glyphs, which the outline leaves out: under a clear or see-through fill, the outline
/// doesn't show through the letters. Under a wholly clear fill the shadow leaves them out too,
/// so it's the outline's alone. Both as libass was seen to draw them.
fn paint(
    pixmap: &mut Pixmap,
    [mask, under]: &mut [Mask; 2],
    shape: &Shapes,
    look: &Look,
    layer: Layer,
    (sx, sy): (f32, f32),
    to_local: Transform,
) {
    let Some(fill) = &shape.fill else { return };
    let border = (look.border as f32 * sx, look.border as f32 * sy);
    let shadow = (look.shadow as f32 * sx, look.shadow as f32 * sy);
    let (colour, alpha) = match layer {
        Layer::Fill => (look.colours[0], look.alphas[0]),
        Layer::Outline => (look.colours[2], look.alphas[2]),
        Layer::Shadow => (look.colours[3], look.alphas[3]),
    };
    let has_border = border.0 > 0.0 && border.1 > 0.0;
    if alpha == 255
        || (layer == Layer::Outline && !has_border)
        || (layer == Layer::Shadow && shadow.0 <= 0.0 && shadow.1 <= 0.0)
    {
        return;
    }
    let glyphs: Vec<&Path> = std::iter::once(fill).chain(&shape.embolden).collect();
    let widened = (layer != Layer::Fill && has_border)
        .then(|| widen(fill, border, shape.grow))
        .flatten();
    let at = match layer {
        Layer::Shadow => to_local.pre_translate(shadow.0, shadow.1),
        _ => to_local,
    };
    mask.clear();
    for path in glyphs.iter().copied().chain(&widened) {
        mask.fill_path(path, FillRule::Winding, true, at);
    }
    let clear_fill = look.alphas[0] == 255;
    if layer == Layer::Shadow && clear_fill && !has_border {
        return;
    }
    if layer == Layer::Outline || (layer == Layer::Shadow && clear_fill) {
        under.clear();
        for path in &glyphs {
            under.fill_path(path, FillRule::Winding, true, at);
        }
        for (m, u) in mask.data_mut().iter_mut().zip(under.data()) {
            *m = m.saturating_sub(*u);
        }
    }
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(
        (colour & 0xFF) as u8,
        (colour >> 8 & 0xFF) as u8,
        (colour >> 16 & 0xFF) as u8,
        255 - alpha,
    ));
    let whole = Rect::from_xywh(0.0, 0.0, pixmap.width() as f32, pixmap.height() as f32);
    if let Some(whole) = whole {
        pixmap.fill_rect(whole, &paint, Transform::identity(), Some(mask));
    }
}

/// `path` widened by `border` across and down (an ellipse's radii) plus `extra` on every
/// side: a stroke with round joins, drawn on the path stretched so the ellipse is a circle,
/// then squeezed back.
fn widen(path: &Path, (bx, by): (f32, f32), extra: f32) -> Option<Path> {
    let (rx, ry) = (bx + extra / 2.0, by + extra / 2.0);
    let stretch = rx / ry;
    let stroke = Stroke {
        width: rx * 2.0,
        line_join: LineJoin::Round,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    if (stretch - 1.0).abs() < 1e-4 {
        return path.stroke(&stroke, 1.0);
    }
    path.clone()
        .transform(Transform::from_scale(1.0, stretch))?
        .stroke(&stroke, 1.0)?
        .transform(Transform::from_scale(1.0, 1.0 / stretch))
}

/// The glyph paths of `block` at `origin`, one set per look.
fn outlines(
    block: &Block,
    origin: (f32, f32),
    canvas: &Canvas<'_>,
    scalers: &mut Scalers,
) -> Vec<Shapes> {
    let mut builders: Vec<PathBuilder> = canvas.looks.iter().map(|_| PathBuilder::new()).collect();
    let mut widths: Vec<f32> = vec![0.0; canvas.looks.len()];
    for glyph in &block.glyphs {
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
        };
        let drawn = guard(|| {
            scaler
                .outline(GlyphId::new(glyph.id))
                .map(|outline| outline.draw(DrawMemory::Scratch, &mut pen))
        });
        // A glyph that fails or panics part way leaves an open contour; closing it keeps the
        // path well formed.
        if !matches!(drawn, Some(Some(Ok(_)))) {
            pen.builder.close();
        }
        if glyph.choice.embolden
            && let Some(w) = widths.get_mut(glyph.look)
        {
            *w = w.max(glyph.ppem * EMBOLDEN);
        }
    }
    builders
        .into_iter()
        .zip(widths)
        .map(|(builder, width)| {
            let fill = builder.finish();
            let embolden = fill.as_ref().filter(|_| width > 0.0).and_then(|f| {
                let stroke = Stroke {
                    width,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                f.stroke(&stroke, 1.0)
            });
            Shapes {
                fill,
                embolden,
                grow: width,
            }
        })
        .collect()
}

/// Turns a glyph's outline, in pixels with y up from its origin, into frame pixels.
struct Pen<'a> {
    builder: &'a mut PathBuilder,
    x: f32,
    y: f32,
    slant: f32,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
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

/// `bounds` rounded out to whole pixels and cut to the frame; None if nothing's left.
fn clip(bounds: Rect, (width, height): (u32, u32)) -> Option<IntRect> {
    let left = bounds.left().floor().max(0.0);
    let top = bounds.top().floor().max(0.0);
    let right = bounds.right().ceil().min(width as f32);
    let bottom = bounds.bottom().ceil().min(height as f32);
    if !(right > left && bottom > top) {
        return None;
    }
    IntRect::from_ltrb(left as i32, top as i32, right as i32, bottom as i32)
}

#[cfg(test)]
mod tests;
