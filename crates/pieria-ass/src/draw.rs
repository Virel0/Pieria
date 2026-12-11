//! Drawing a laid-out event into an RGBA picture with `tiny-skia`: glyph outlines from `skrifa`
//! become paths, and each look's text is drawn in three layers, all shadows first, then all
//! outlines, then all fills, so no outline covers a neighbouring letter's fill. The outline is
//! the glyphs widened by the border width on every side (a stroke with round joins, plus the
//! glyphs themselves); the shadow is the outline's shape (or the glyphs', without one) moved
//! down and right by the shadow distance. Each look is painted only within its own box, and an
//! event paints at most [`PAINT_BUDGET`] times its picture's area.

use pieria_core::{Error, Limit};
use tiny_skia::{
    FillRule, IntRect, LineCap, LineJoin, Mask, Path, Pixmap, Rect, Stroke, Transform,
};

use crate::Image;
use crate::fonts::guard;
use crate::layout::Block;
use crate::outline::{Canvas, Scalers, Shapes, outlines};
use crate::tags::Look;

/// Bytes a picture takes per pixel while it's drawn: its RGBA pixels and two masks of a byte.
pub(crate) const BYTES_PER_PIXEL: u64 = 6;
/// The most an event may paint, as a multiple of its picture's pixels, over all its looks and
/// layers; looks past that aren't drawn. Each look paints only the box its text, outline and
/// shadow take, so real events stay far below it.
pub(crate) const PAINT_BUDGET: u64 = 8;

/// The work drawing an event took: the points of its glyph paths, and the pixels it painted
/// over all its looks and layers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Cost {
    pub(crate) points: u64,
    pub(crate) painted: u64,
}

/// Draws `block`, its top left at `origin` in the frame, as a picture of the part inside the
/// frame (None if nothing of it is), with the work it took.
pub(crate) fn draw(
    block: &Block,
    origin: (f32, f32),
    canvas: &Canvas<'_>,
    scalers: &mut Scalers,
) -> Result<(Option<Image>, Cost), Error> {
    let (shapes, points) = outlines(block, origin, canvas, scalers);
    let mut cost = Cost {
        points: points as u64,
        painted: 0,
    };
    // Each look's box in the frame: its glyphs, grown by its outline and shadow.
    let boxes: Vec<Option<IntRect>> = shapes
        .iter()
        .zip(canvas.looks)
        .map(|(shape, look)| {
            let b = shape.fill.as_ref()?.bounds();
            let grow = canvas.margin(look) + shape.grow + 2.0;
            let grown = Rect::from_ltrb(
                b.left() - grow,
                b.top() - grow,
                b.right() + grow,
                b.bottom() + grow,
            )?;
            clip(grown, canvas.frame)
        })
        .collect();
    let Some(area) = boxes.iter().flatten().copied().reduce(|a, b| {
        IntRect::from_ltrb(
            a.left().min(b.left()),
            a.top().min(b.top()),
            a.right().max(b.right()),
            a.bottom().max(b.bottom()),
        )
        .unwrap_or(a)
    }) else {
        return Ok((None, cost));
    };
    let pixels = u64::from(area.width()) * u64::from(area.height());
    canvas.limits.allocation(pixels * BYTES_PER_PIXEL, 0)?;
    let Some(mut pixmap) = Pixmap::new(area.width(), area.height()) else {
        return Ok((None, cost));
    };
    let mut budget = pixels.saturating_mul(PAINT_BUDGET);
    // Each look's glyphs widened by its outline, made once for its shadow and outline both.
    let widened: Vec<Option<Path>> = shapes
        .iter()
        .zip(canvas.looks)
        .map(|(shape, look)| {
            let (sx, sy) = canvas.border_scale;
            let border = (look.border as f32 * sx, look.border as f32 * sy);
            let fill = shape.fill.as_ref()?;
            (border.0 > 0.0 && border.1 > 0.0)
                .then(|| guard(|| widen(fill, border, shape.grow)).flatten())
                .flatten()
        })
        .collect();
    'layers: for layer in [Layer::Shadow, Layer::Outline, Layer::Fill] {
        for (((shape, look), b), widened) in
            shapes.iter().zip(canvas.looks).zip(&boxes).zip(&widened)
        {
            let Some(b) = b else { continue };
            let size = u64::from(b.width()) * u64::from(b.height());
            if size > budget {
                break 'layers;
            }
            let parts = Parts {
                shape,
                widened: widened.as_ref(),
                look,
            };
            if paint(&mut pixmap, (area.x(), area.y()), *b, &parts, layer, canvas)? {
                budget -= size;
                cost.painted += size;
                crate::work::count(|w| w.painted += size);
            }
        }
    }
    let image = Image {
        x: area.x(),
        y: area.y(),
        width: area.width(),
        height: area.height(),
        pixels: pixmap.take().into(),
        alpha: 255,
    };
    Ok((Some(image), cost))
}

/// One look's paths and values.
struct Parts<'a> {
    shape: &'a Shapes,
    /// Its glyphs widened by its outline, if it has one.
    widened: Option<&'a Path>,
    look: &'a Look,
}

#[derive(Clone, Copy, PartialEq)]
enum Layer {
    Shadow,
    Outline,
    Fill,
}

/// Paints one look's `layer` onto `pixmap` (whose top left is at `corner` in the frame),
/// within the look's box `b`, through a mask of the box's size; whether it painted. The
/// glyphs are left out of the outline: under a clear or see-through fill, the outline doesn't
/// show through the letters. Under a wholly clear fill the shadow leaves them out too, so it's
/// the outline's alone. Both as libass was seen to draw them.
fn paint(
    pixmap: &mut Pixmap,
    corner: (i32, i32),
    b: IntRect,
    parts: &Parts<'_>,
    layer: Layer,
    canvas: &Canvas<'_>,
) -> Result<bool, Error> {
    let (shape, look) = (parts.shape, parts.look);
    let Some(fill) = &shape.fill else {
        return Ok(false);
    };
    let (sx, sy) = canvas.border_scale;
    let border = (look.border as f32 * sx, look.border as f32 * sy);
    let shadow = (look.shadow as f32 * sx, look.shadow as f32 * sy);
    let (colour, alpha) = match layer {
        Layer::Fill => (look.colours[0], look.alphas[0]),
        Layer::Outline => (look.colours[2], look.alphas[2]),
        Layer::Shadow => (look.colours[3], look.alphas[3]),
    };
    let has_border = border.0 > 0.0 && border.1 > 0.0;
    let clear_fill = look.alphas[0] == 255;
    if alpha == 255
        || (layer == Layer::Outline && !has_border)
        || (layer == Layer::Shadow
            && ((shadow.0 <= 0.0 && shadow.1 <= 0.0) || (clear_fill && !has_border)))
    {
        return Ok(false);
    }
    let (Some(mut mask), Some(mut under)) = (
        Mask::new(b.width(), b.height()),
        Mask::new(b.width(), b.height()),
    ) else {
        return Ok(false);
    };
    let glyphs: Vec<&Path> = std::iter::once(fill).chain(&shape.embolden).collect();
    let widened = parts.widened.filter(|_| layer != Layer::Fill && has_border);
    let mut at = Transform::from_translate(-(b.x() as f32), -(b.y() as f32));
    if layer == Layer::Shadow {
        at = at.pre_translate(shadow.0, shadow.1);
    }
    let cut = layer == Layer::Outline || (layer == Layer::Shadow && clear_fill);
    let filled = guard(|| {
        for path in glyphs.iter().copied().chain(widened) {
            mask.fill_path(path, FillRule::Winding, true, at);
        }
        if cut {
            for path in &glyphs {
                under.fill_path(path, FillRule::Winding, true, at);
            }
        }
    });
    if filled.is_none() {
        return Ok(false);
    }
    if cut {
        for (m, u) in mask.data_mut().iter_mut().zip(under.data()) {
            *m = m.saturating_sub(*u);
        }
    }
    let place = (b.x() - corner.0, b.y() - corner.1);
    over(pixmap, place, &mask, colour, 255 - alpha).ok_or(Error::TooLarge {
        at: 0,
        limit: Limit::Allocation,
    })?;
    Ok(true)
}

/// Lays `colour` (0xBBGGRR) at `opacity` over `pixmap` through `mask`, whose top left is at
/// `place` in the pixmap; None if the mask doesn't fit there.
fn over(
    pixmap: &mut Pixmap,
    place: (i32, i32),
    mask: &Mask,
    colour: u32,
    opacity: u8,
) -> Option<()> {
    let (pw, mw) = (pixmap.width() as usize, mask.width() as usize);
    let (x, y) = (
        usize::try_from(place.0).ok()?,
        usize::try_from(place.1).ok()?,
    );
    if x + mw > pw || y + mask.height() as usize > pixmap.height() as usize {
        return None;
    }
    let rgb = [colour & 0xFF, colour >> 8 & 0xFF, colour >> 16 & 0xFF];
    let opacity = u32::from(opacity);
    let data = pixmap.data_mut();
    for (row, coverage) in mask.data().chunks(mw.max(1)).enumerate() {
        let start = ((y + row) * pw + x) * 4;
        let line = data.get_mut(start..start + mw * 4)?;
        for (pixel, &m) in line.as_chunks_mut::<4>().0.iter_mut().zip(coverage) {
            let a = scale(u32::from(m), opacity);
            if a == 0 {
                continue;
            }
            let keep = 255 - a;
            for (c, &value) in pixel.iter_mut().zip(&rgb) {
                *c = (scale(value, a) + scale(u32::from(*c), keep)).min(255) as u8;
            }
            pixel[3] = (a + scale(u32::from(pixel[3]), keep)).min(255) as u8;
        }
    }
    Some(())
}

/// `a` × `b` / 255, rounded.
fn scale(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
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
