//! One event drawn: its style found, its text read, laid out and placed in the frame by its
//! alignment, margins or `\pos`, and drawn.

use pieria_core::{Error, Limits};
use pieria_subs::styles::{Info, Style};

use crate::collide::Area;
use crate::draw;
use crate::fonts::Fonts;
use crate::layout::{self, Settings};
use crate::outline::{Canvas, Scalers};
use crate::shape::Context;
use crate::{Image, tags};

/// An event as the renderer keeps it.
#[derive(Debug, Clone)]
pub(crate) struct Event {
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) order: u64,
    pub(crate) layer: i64,
    pub(crate) style: String,
    /// Its margins, left, right and vertical, where it sets them (not 0).
    margins: [Option<i64>; 3],
    text: String,
}

impl From<&pieria_subs::Event> for Event {
    fn from(e: &pieria_subs::Event) -> Self {
        let margin = |m: &str| m.trim().parse::<i64>().ok().filter(|&m| m != 0);
        Self {
            start: e.start_ns,
            end: e.start_ns.saturating_add(e.duration_ns),
            order: e.read_order,
            layer: e.layer,
            style: e.style.clone(),
            margins: [
                margin(&e.margin_l),
                margin(&e.margin_r),
                margin(&e.margin_v),
            ],
            text: e.text.clone(),
        }
    }
}

/// An event drawn: its picture, unmoved, the area it takes if it may be moved to keep clear
/// of others (it may not with `\pos`), and its fade.
#[derive(Debug, Clone, Default)]
pub(crate) struct Drawn {
    pub(crate) image: Option<Image>,
    pub(crate) area: Option<Area>,
    pub(crate) fade: Option<(f64, f64)>,
    /// The work drawing it took.
    pub(crate) cost: draw::Cost,
}

/// What every event is drawn in.
pub(crate) struct Scene<'a> {
    /// Searched further for what an event needs before it's drawn.
    pub(crate) fonts: &'a mut Fonts,
    pub(crate) info: &'a Info,
    pub(crate) frame: (u32, u32),
    pub(crate) limits: &'a Limits,
}

/// The largest a font may be drawn, as a multiple of the frame's longer side.
const LARGEST_SIZE: f64 = 2.0;
/// How far from the frame `\pos` may place an event, as a multiple of its longer side.
const FAR: f32 = 16.0;

/// Keeps `look`'s sizes within what can show on a frame whose longer side is `side` pixels:
/// the font at most [`LARGEST_SIZE`] times that side, the outline and shadow at most the side
/// itself, given the frame pixels per script pixel for fonts (`font_scale`) and for outlines
/// and shadows (`border_scale`). Larger sizes, which scripts can ask for, draw nothing more but
/// would make paths too large for `tiny-skia`.
pub(crate) fn clamp(look: &mut tags::Look, side: f64, font_scale: f64, border_scale: f64) {
    look.size = look.size.min(LARGEST_SIZE * side / font_scale);
    look.border = look.border.min(side / border_scale);
    look.shadow = look.shadow.min(side / border_scale);
}

/// The frame an event is placed in: its size, its pixels per script pixel across and down,
/// and the event's left, right and vertical margins in its pixels.
struct Frame {
    size: (f32, f32),
    scale: (f32, f32),
    margins: (f32, f32, f32),
}

/// Where a block `bw` × `bh` goes in the frame: its top left, at `\pos` (kept within [`FAR`]
/// times the frame's longer side) by its alignment, or within the margins.
fn origin(
    pos: Option<(f64, f64)>,
    alignment: u8,
    (bw, bh): (f32, f32),
    frame: &Frame,
) -> (f32, f32) {
    let ((width, height), (sx, sy), (ml, mr, mv)) = (frame.size, frame.scale, frame.margins);
    let across = alignment.saturating_sub(1) % 3;
    match pos {
        Some((x, y)) => {
            let far = width.max(height) * FAR;
            let (x, y) = (
                (x as f32 * sx).clamp(-far, far),
                (y as f32 * sy).clamp(-far, far),
            );
            let left = x - bw * f32::from(across) / 2.0;
            let top = match alignment {
                1..=3 => y - bh,
                4..=6 => y - bh / 2.0,
                _ => y,
            };
            (left, top)
        }
        None => {
            let left = match across {
                0 => ml,
                1 => ml + (width - ml - mr - bw) / 2.0,
                _ => width - mr - bw,
            };
            let top = match alignment {
                1..=3 => height - mv - bh,
                4..=6 => (height - bh) / 2.0,
                _ => mv,
            };
            (left, top)
        }
    }
}

/// The style named `name` (a leading `*` ignored), else `Default`, else the default style.
pub(crate) fn style(styles: &[Style], name: &str) -> Style {
    let name = name.trim().trim_start_matches('*');
    let named = |wanted: &str| styles.iter().find(|s| s.name == wanted);
    named(name)
        .or_else(|| named("Default"))
        .cloned()
        .unwrap_or_default()
}

impl Event {
    /// Draws the event with `style`.
    pub(crate) fn draw(
        &self,
        style: &Style,
        scene: &mut Scene<'_>,
        scalers: &mut Scalers,
    ) -> Result<Drawn, Error> {
        let info = scene.info;
        let (width, height) = (scene.frame.0 as f32, scene.frame.1 as f32);
        let sx = width / info.play_res_x as f32;
        let sy = height / info.play_res_y as f32;
        let border_scale = if info.scaled_border_and_shadow {
            (sx, sy)
        } else {
            (1.0, 1.0)
        };
        let mut parsed = tags::parse(&self.text, style, info.wrap_style == 2);
        let side = f64::from(width.max(height));
        for look in &mut parsed.looks {
            clamp(
                look,
                side,
                f64::from(sy),
                f64::from(border_scale.0.max(border_scale.1)),
            );
        }
        let mut text = String::new();
        let mut looks = Vec::new();
        for span in &parsed.spans {
            text.push_str(&span.text);
            looks.extend(std::iter::repeat_n(span.look, span.text.len()));
        }
        let wanted: Vec<(&str, u16, bool)> = parsed
            .looks
            .iter()
            .map(|l| (l.font.as_str(), l.weight, l.italic))
            .collect();
        let chars = text
            .char_indices()
            .map(|(i, c)| (c, looks.get(i).copied().unwrap_or(0)));
        scene.fonts.prepare(&wanted, chars);
        let fonts: &Fonts = scene.fonts;
        let choices: Vec<_> = wanted
            .iter()
            .map(|&(family, weight, italic)| fonts.choose(family, weight, italic))
            .collect();
        let alignment = parsed.alignment.unwrap_or(style.alignment);
        let across = (alignment.saturating_sub(1)) % 3;
        let [ml, mr, mv] = [
            self.margins[0].unwrap_or(style.margin_l),
            self.margins[1].unwrap_or(style.margin_r),
            self.margins[2].unwrap_or(style.margin_v),
        ]
        .map(|m| m as f32);
        let (ml, mr, mv) = (ml * sx, mr * sx, mv * sy);
        let context = Context {
            fonts,
            looks: &parsed.looks,
            choices: &choices,
            scale: sy,
        };
        let settings = Settings {
            wrap_width: (width - ml - mr).max(0.0),
            wrap_style: info.wrap_style,
            across,
        };
        let block = layout::lay_out(&text, &looks, &context, &settings);
        let (bw, bh) = (block.width, block.height);
        let frame = Frame {
            size: (width, height),
            scale: (sx, sy),
            margins: (ml, mr, mv),
        };
        let origin = origin(parsed.pos, alignment, (bw, bh), &frame);
        let canvas = Canvas {
            fonts,
            looks: &parsed.looks,
            border_scale,
            frame: scene.frame,
            limits: scene.limits,
        };
        let (image, cost) = draw::draw(&block, origin, &canvas, scalers)?;
        // An event takes its outline's width above and below its text, as libass was seen to
        // keep events that far apart.
        let border = parsed
            .looks
            .iter()
            .map(|l| l.border as f32)
            .fold(0.0, f32::max)
            * canvas.border_scale.1;
        let area = Area {
            layer: self.layer,
            up: alignment <= 3,
            left: origin.0,
            right: origin.0 + bw,
            top: origin.1 - border,
            bottom: origin.1 + bh + border,
        };
        Ok(Drawn {
            image,
            area: parsed.pos.is_none().then_some(area),
            fade: parsed.fade,
            cost,
        })
    }

    /// How much of the event shows at `time_ns`, 0 to 255, by its fade (`\fad`): rising from 0
    /// over the fade-in from its start, falling to 0 over the fade-out up to its end.
    pub(crate) fn fade_alpha(&self, fade: Option<(f64, f64)>, time_ns: i64) -> u8 {
        let Some((fade_in, fade_out)) = fade else {
            return 255;
        };
        let since = (time_ns - self.start) as f64 / 1e6;
        let until = (self.end - time_ns) as f64 / 1e6;
        let mut share: f64 = 1.0;
        if fade_in > 0.0 && since < fade_in {
            share = share.min(since / fade_in);
        }
        if fade_out > 0.0 && until < fade_out {
            share = share.min(until / fade_out);
        }
        (share.clamp(0.0, 1.0) * 255.0).round() as u8
    }
}

#[cfg(test)]
mod tests;
