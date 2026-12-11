//! The fonts a script is drawn with: those attached to the video, matched by family name, then
//! one the caller gives as a fallback. No system font is looked for.
//!
//! Attached fonts come from the file, so they are untrusted. The font crates are written to
//! refuse bad data with errors, but a malformed font can still make them panic, so every call
//! into them goes through [`guard`]: a panic there is caught, and the font is left out (at
//! loading) or its text isn't drawn (at shaping or drawing), instead of the panic reaching the
//! caller. Pieria's workspace doesn't set `panic = "abort"`, which catching needs.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use skrifa::font::Font;
use skrifa::font::attribute::Style;
use skrifa::raw::types::NameId;

/// The most faces taken from the attached fonts, and apart from those from the fallback font:
/// a collection can hold many. The fallback's faces have their own allowance, so attached
/// fonts can never crowd them out.
pub(crate) const MAX_FACES: usize = 1000;

/// Runs `f`, catching a panic in it (from a malformed font) as None.
pub(crate) fn guard<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

/// One face of a font file, ready to shape and draw.
#[derive(Clone)]
pub(crate) struct Face {
    pub(crate) font: Font,
    /// Its family, full and PostScript names, lower case.
    names: Vec<String>,
    /// Its weight, 100 to 900.
    weight: f32,
    italic: bool,
    pub(crate) units_per_em: f32,
    /// Ascent and descent of its line, in font units, both positive: the OS/2 table's Windows
    /// metrics where it has them, as a font size is the height of that line.
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
    /// How far its glyphs reach from their origin, in ems: left, down, right and up (each
    /// positive), from the font's bounding box, at most 4 ems each way. Glyphs whose reach
    /// misses the frame aren't drawn.
    pub(crate) reach: [f32; 4],
}

impl Face {
    /// The face at `index` of `data`; None if there's none or reading it panicked.
    fn load(data: &Arc<Vec<u8>>, index: u32) -> Option<Self> {
        let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = data.clone();
        guard(|| {
            let font = Font::new(blob, index)?;
            let metrics = font.metrics();
            let units_per_em = f32::from(metrics.units_per_em);
            let (ascent, descent) = match (metrics.win_line, metrics.hhea_line) {
                (Some(win), _) if win.ascender.to_f32() - win.descender.to_f32() > 0.0 => {
                    (win.ascender.to_f32(), -win.descender.to_f32())
                }
                (_, Some(hhea)) if hhea.ascender.to_f32() - hhea.descender.to_f32() > 0.0 => {
                    (hhea.ascender.to_f32(), -hhea.descender.to_f32())
                }
                _ => (units_per_em * 0.8, units_per_em * 0.2),
            };
            let names = names(&font);
            let attributes = font.default_attributes();
            let b = metrics.bounds;
            let em = |v: f32, sign: f32| (sign * v / units_per_em).clamp(0.0, 4.0);
            let reach = [
                em(b.x_min.to_f32(), -1.0),
                em(b.y_min.to_f32(), -1.0),
                em(b.x_max.to_f32(), 1.0),
                em(b.y_max.to_f32(), 1.0),
            ];
            Some(Self {
                names,
                weight: attributes.weight.value(),
                italic: !matches!(attributes.style, Style::Normal),
                units_per_em,
                ascent,
                descent,
                reach: reach.map(|r| if r.is_finite() { r } else { 4.0 }),
                font,
            })
        })
        .flatten()
    }

    /// Pixels per em for a font size of `size` pixels: the size is the height of the face's
    /// line, ascent plus descent.
    pub(crate) fn ppem(&self, size: f32) -> f32 {
        let line = self.ascent + self.descent;
        if line > 0.0 && self.units_per_em > 0.0 {
            size * self.units_per_em / line
        } else {
            size
        }
    }
}

/// Every family, full and PostScript name of `font`, in any language, lower case.
fn names(font: &Font) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let ids = [
        NameId::FAMILY_NAME,
        NameId::TYPOGRAPHIC_FAMILY_NAME,
        NameId::FULL_NAME,
        NameId::POSTSCRIPT_NAME,
    ];
    for id in ids {
        let Some(name) = font.names().get(id) else {
            continue;
        };
        for localized in name.iter().take(64) {
            let text: String = localized.name().chars().take(256).collect();
            let text = text.trim().to_lowercase();
            if !text.is_empty() && !found.contains(&text) {
                found.push(text);
            }
        }
    }
    found
}

/// The faces of the attached fonts and of the fallback.
#[derive(Clone, Default)]
pub(crate) struct Fonts {
    pub(crate) faces: Vec<Face>,
    /// Where the fallback's faces start in `faces`.
    fallback_start: usize,
}

/// A face chosen for a look, and what it lacks: bold or italic it has to be made to look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Choice {
    pub(crate) face: usize,
    pub(crate) embolden: bool,
    pub(crate) slant: bool,
}

impl Fonts {
    /// The faces of `attached`, then of `fallback`; files or faces that can't be read are
    /// left out, and no more than [`MAX_FACES`] are taken from each.
    #[cfg(test)]
    pub(crate) fn new(attached: Vec<Vec<u8>>, fallback: Option<Vec<u8>>) -> Self {
        Self::shared(
            attached.into_iter().map(Arc::new).collect(),
            fallback.map(Arc::new),
        )
    }

    /// As [`Fonts::new`], with the font files shared.
    pub(crate) fn shared(attached: Vec<Arc<Vec<u8>>>, fallback: Option<Arc<Vec<u8>>>) -> Self {
        let mut faces = Vec::new();
        for data in attached {
            add(&mut faces, data);
        }
        let fallback_start = faces.len();
        let mut fallback_faces = Vec::new();
        if let Some(data) = fallback {
            add(&mut fallback_faces, data);
        }
        faces.append(&mut fallback_faces);
        Self {
            faces,
            fallback_start,
        }
    }

    /// The face for `family` at `weight` and `italic`: the closest attached face of that family
    /// name, else the closest fallback face.
    pub(crate) fn choose(&self, family: &str, weight: u16, italic: bool) -> Option<Choice> {
        let family = family.trim().trim_start_matches('@').to_lowercase();
        let attached = self.faces.get(..self.fallback_start).unwrap_or_default();
        let named = (0..attached.len())
            .filter(|&i| attached.get(i).is_some_and(|f| f.names.contains(&family)));
        let face = self
            .closest(named, weight, italic)
            .or_else(|| self.closest(self.fallback_start..self.faces.len(), weight, italic))?;
        let chosen = self.faces.get(face)?;
        Some(Choice {
            face,
            embolden: weight >= 700 && chosen.weight < 600.0,
            slant: italic && !chosen.italic,
        })
    }

    /// The first fallback face that has a glyph for `c`, other than `except`.
    pub(crate) fn fallback_for(&self, c: char, except: usize) -> Option<usize> {
        (self.fallback_start..self.faces.len())
            .filter(|&i| i != except)
            .find(|&i| self.has(i, c))
    }

    /// Whether face `i` has a glyph for `c`.
    pub(crate) fn has(&self, i: usize, c: char) -> bool {
        self.faces
            .get(i)
            .and_then(|f| guard(|| f.font.charmap().map_unicode(c)).flatten())
            .is_some_and(|g| g.to_u32() != 0)
    }

    /// Of the faces `among`, the one nearest `weight` and `italic`: a slant that differs counts
    /// as much as 1,000 of weight.
    fn closest(
        &self,
        among: impl Iterator<Item = usize>,
        weight: u16,
        italic: bool,
    ) -> Option<usize> {
        among.min_by_key(|&i| {
            self.faces.get(i).map_or(u32::MAX, |f| {
                let slant = if f.italic == italic { 0 } else { 1000 };
                let weight = (f.weight - f32::from(weight)).abs() as u32;
                slant + weight
            })
        })
    }
}

/// Adds every face of the font file `data` to `faces`.
fn add(faces: &mut Vec<Face>, data: Arc<Vec<u8>>) {
    let count =
        guard(|| skrifa::font::Format::new(data.as_slice()).map_or(0, |format| format.num_fonts()))
            .unwrap_or(0);
    // A collection's header gives its count, so it is capped before trying each.
    for index in 0..count.min(MAX_FACES as u32) {
        if faces.len() >= MAX_FACES {
            return;
        }
        if let Some(face) = Face::load(&data, index) {
            faces.push(face);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
