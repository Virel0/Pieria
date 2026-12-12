//! The fonts a script is drawn with, searched in this order for a family the script names and
//! for a character the chosen face lacks: the fonts attached to the video, the font files the
//! host gives (a folder of them), the fonts in folders searched only when needed (the
//! system's, [`system_folders`]), then the fallback: Noto Sans, built in ([`FontSources`]).
//! A family is matched by name, then by weight and slant within the first source that has it;
//! one found nowhere is drawn with the fallback.
//!
//! Attached fonts come from the file, so they are untrusted. The font crates are written to
//! refuse bad data with errors, but a malformed font can still make them panic, so every call
//! into them goes through [`guard`]: a panic there is caught, and the font is left out (at
//! loading) or its text isn't drawn (at shaping or drawing), instead of the panic reaching the
//! caller. Pieria's workspace doesn't set `panic = "abort"`, which catching needs. Fonts in
//! folders are read as bounded as [`system`] says.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use skrifa::font::Font;
use skrifa::font::attribute::Style;
use skrifa::raw::types::NameId;

mod sfnt;
mod system;
mod walk;

/// The most faces taken from each of the attached fonts, the given fonts and the fallback: a
/// collection can hold many. Each has its own allowance, so attached fonts can never crowd the
/// others out.
pub(crate) const MAX_FACES: usize = 1000;

/// Noto Sans Regular 2.015 (Latin, Greek and Cyrillic), from the Noto project's
/// `notofonts/latin-greek-cyrillic` release `NotoSans-v2.015`, unhinted, under the SIL Open
/// Font License 1.1 (`fonts/OFL.txt` beside it).
const NOTO_SANS: &[u8] = include_bytes!("../fonts/NotoSans-Regular.ttf");

/// The built-in font's copyright notice and licence, the SIL Open Font License 1.1, as it ships
/// beside the font; a program that builds `pieria-ass` in shows it to its users.
pub const BUILT_IN_FONT_LICENCE: &str = include_str!("../fonts/OFL.txt");

/// The most characters whose fallback face is remembered.
const MAX_FOUND: usize = 1 << 16;

/// A font file's bytes, owned or built in.
pub(crate) type Data = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// Where a renderer finds fonts, searched in the order of the fields: for a family a script
/// names, the first that has a face of that name, else the fallback; for a character the
/// chosen face lacks, the first face that has it.
#[derive(Clone, Default)]
pub struct FontSources {
    /// The font files attached to the video (TrueType, OpenType or collections).
    pub attached: Vec<Arc<Vec<u8>>>,
    /// Font files the host gives, such as those of a folder it names.
    pub given: Vec<Arc<Vec<u8>>>,
    /// Folders of fonts searched only when the fonts above lack a family or a character,
    /// such as [`system_folders`]: walked and indexed the first time, and a face read when
    /// one is picked. Bounded (65,536 entries looked at under each folder, 16 folders deep,
    /// links never followed out of a folder, files replaced by FIFOs not waited on, 256 MiB
    /// read and kept to index, 16 MiB of it a file, 64 faces of 64 MiB each loaded).
    pub folders: Vec<PathBuf>,
    /// Whether Noto Sans Regular, built into Pieria (Latin, Greek and Cyrillic), stands in last.
    pub bundled: bool,
}

/// The folders this system keeps its fonts in: `/usr/share/fonts`, `/usr/local/share/fonts`
/// and `~/.local/share/fonts` on Linux; `/System/Library/Fonts`, `/Library/Fonts` and
/// `~/Library/Fonts` on Apple's desktop systems; none elsewhere.
pub fn system_folders() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from);
    let (shared, own): (&[&str], &str) = if cfg!(target_os = "linux") {
        (
            &["/usr/share/fonts", "/usr/local/share/fonts"],
            ".local/share/fonts",
        )
    } else if cfg!(target_os = "macos") {
        (
            &["/System/Library/Fonts", "/Library/Fonts"],
            "Library/Fonts",
        )
    } else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = shared.iter().map(PathBuf::from).collect();
    folders.extend(home.map(|h| h.join(own)));
    folders
}

/// Where a face came from, in the order faces are searched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tier {
    Attached,
    Given,
    System,
    Fallback,
}

/// The sources searched by family name before the fallback, in order.
const NAMED: [Tier; 3] = [Tier::Attached, Tier::Given, Tier::System];

/// Runs `f`, catching a panic in it (from a malformed font) as None.
pub(crate) fn guard<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

/// One face of a font file, ready to shape and draw.
#[derive(Clone)]
pub(crate) struct Face {
    pub(crate) font: Font,
    /// Where it came from.
    tier: Tier,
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
    /// The face at `index` of `data`, from `tier`; None if there's none or reading it
    /// panicked.
    fn load(data: &Data, index: u32, tier: Tier) -> Option<Self> {
        let blob = data.clone();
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
                tier,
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

    /// Whether it has a glyph for `c`: a character map entry naming glyph 0, the missing
    /// glyph, doesn't count.
    pub(crate) fn maps(&self, c: char) -> bool {
        guard(|| self.font.charmap().map_unicode(c))
            .flatten()
            .is_some_and(|g| g.to_u32() != 0)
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

/// The faces found so far, by source, and the folders not yet searched.
#[derive(Default)]
pub(crate) struct Fonts {
    pub(crate) faces: Vec<Face>,
    /// Boxed, as it's large and most renderers have none.
    folders: Option<Box<system::Folders>>,
    /// The face found for each character a chosen face lacked; None where no face has it.
    found: HashMap<char, Option<usize>>,
}

/// A face chosen for a look, and what it lacks: bold or italic it has to be made to look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Choice {
    pub(crate) face: usize,
    pub(crate) embolden: bool,
    pub(crate) slant: bool,
}

/// A family as names are compared: trimmed, without the vertical-text marker, lower case.
fn family_key(family: &str) -> String {
    family.trim().trim_start_matches('@').to_lowercase()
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
        let sources = FontSources {
            attached,
            ..FontSources::default()
        };
        Self::build(
            sources,
            fallback.map(|f| f as Data),
            walk::Bounds::default(),
        )
    }

    /// The faces of `sources`: of the font files now, of the folders when they're searched.
    pub(crate) fn from_sources(sources: FontSources) -> Self {
        Self::build(sources, None, walk::Bounds::default())
    }

    /// The faces of `sources`, with `fallback` before the built-in font, the folders searched
    /// within `bounds`.
    pub(crate) fn build(
        sources: FontSources,
        fallback: Option<Data>,
        bounds: walk::Bounds,
    ) -> Self {
        let mut faces = Vec::new();
        for (tier, files) in [
            (Tier::Attached, sources.attached),
            (Tier::Given, sources.given),
        ] {
            let mut own = Vec::new();
            for data in files {
                add(&mut own, data, tier);
            }
            faces.append(&mut own);
        }
        let built_in = sources.bundled.then(|| Arc::new(NOTO_SANS) as Data);
        let mut own = Vec::new();
        for data in fallback.into_iter().chain(built_in) {
            add(&mut own, data, Tier::Fallback);
        }
        faces.append(&mut own);
        let folders = (!sources.folders.is_empty())
            .then(|| Box::new(system::Folders::new(sources.folders, bounds)));
        Self {
            faces,
            folders,
            found: HashMap::new(),
        }
    }

    /// The faces from `tier`.
    fn tier(&self, tier: Tier) -> impl Iterator<Item = usize> + '_ {
        (0..self.faces.len()).filter(move |&i| self.faces.get(i).is_some_and(|f| f.tier == tier))
    }

    /// The faces from `tier` named `family` (as [`family_key`] gives it).
    fn named<'a>(&'a self, tier: Tier, family: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.tier(tier).filter(move |&i| {
            self.faces
                .get(i)
                .is_some_and(|f| f.names.iter().any(|n| n == family))
        })
    }

    /// The face for `family` at `weight` and `italic`: the closest face of that family name
    /// from the first source that has one, else the closest fallback face.
    pub(crate) fn choose(&self, family: &str, weight: u16, italic: bool) -> Option<Choice> {
        let family = family_key(family);
        let face = NAMED
            .iter()
            .find_map(|&tier| self.closest(self.named(tier, &family), weight, italic))
            .or_else(|| self.closest(self.tier(Tier::Fallback), weight, italic))?;
        let chosen = self.faces.get(face)?;
        Some(Choice {
            face,
            embolden: weight >= 700 && chosen.weight < 600.0,
            slant: italic && !chosen.italic,
        })
    }

    /// The face to draw `c` with where the chosen face, `except`, lacks it: the one found
    /// for it by [`Fonts::prepare`], else the first face, by source, that has it.
    pub(crate) fn fallback_for(&self, c: char, except: usize) -> Option<usize> {
        match self.found.get(&c) {
            Some(&found) if found.is_none_or(|f| f != except) => found,
            _ => [Tier::Attached, Tier::Given, Tier::System, Tier::Fallback]
                .iter()
                .find_map(|&tier| self.tier(tier).find(|&i| i != except && self.has(i, c))),
        }
    }

    /// Whether face `i` has a glyph for `c`.
    pub(crate) fn has(&self, i: usize, c: char) -> bool {
        self.faces.get(i).is_some_and(|f| f.maps(c))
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

    /// Searches the folders for what an event needs before it's drawn: a face for each look
    /// (`looks`: family, weight, italic) whose family no attached or given font has, and a
    /// face for each character of `text` (each with its look) that its look's face lacks and
    /// no face found so far has. Without folders to search, this does nothing.
    pub(crate) fn prepare(
        &mut self,
        looks: &[(&str, u16, bool)],
        text: impl Iterator<Item = (char, usize)>,
    ) {
        if self.folders.is_none() {
            return;
        }
        for &(family, weight, italic) in looks {
            self.find_family(&family_key(family), weight, italic);
        }
        let choices: Vec<Option<Choice>> = looks
            .iter()
            .map(|&(family, weight, italic)| self.choose(family, weight, italic))
            .collect();
        for (c, look) in text {
            if c.is_whitespace() || c.is_control() || self.found.contains_key(&c) {
                continue;
            }
            let choice = choices.get(look).copied().flatten();
            if choice.is_some_and(|ch| self.has(ch.face, c)) {
                continue;
            }
            let (weight, italic) = looks.get(look).map_or((400, false), |l| (l.1, l.2));
            let except = choice.map_or(usize::MAX, |ch| ch.face);
            let face = self.find_character(c, weight, italic, except);
            if self.found.len() >= MAX_FOUND {
                self.found.clear();
            }
            self.found.insert(c, face);
        }
    }

    /// The folders searched when needed, if any.
    #[cfg(test)]
    pub(crate) fn folders(&mut self) -> Option<&mut system::Folders> {
        self.folders.as_deref_mut()
    }

    /// Loads the folders' face for `family` if no attached or given font has that family.
    fn find_family(&mut self, family: &str, weight: u16, italic: bool) {
        if [Tier::Attached, Tier::Given]
            .iter()
            .any(|&tier| self.named(tier, family).next().is_some())
        {
            return;
        }
        let Some(folders) = self.folders.as_mut() else {
            return;
        };
        if let Some(face) = folders.family(family, weight, italic) {
            self.faces.push(face);
            // The new face may have characters no face had before.
            self.found.retain(|_, found| found.is_some());
        }
    }

    /// The face to draw `c` with, by source: the nearest `weight` and `italic` of the first
    /// source with a face that has it, loading the folders' faces that map it if no attached,
    /// given or loaded face does.
    fn find_character(
        &mut self,
        c: char,
        weight: u16,
        italic: bool,
        except: usize,
    ) -> Option<usize> {
        let with = |fonts: &Self, tier| {
            let among = fonts.tier(tier).filter(|&i| i != except && fonts.has(i, c));
            fonts.closest(among, weight, italic)
        };
        if let Some(face) = NAMED.iter().find_map(|&tier| with(self, tier)) {
            return Some(face);
        }
        if let Some(folders) = self.folders.as_mut() {
            let start = self.faces.len();
            self.faces.extend(folders.character(c, weight, italic));
            let loaded = start..self.faces.len();
            if let Some(face) = loaded.into_iter().find(|&i| self.has(i, c)) {
                return Some(face);
            }
        }
        with(self, Tier::Fallback)
    }
}

/// Adds every face of the font file `data`, from `tier`, to `faces`.
fn add(faces: &mut Vec<Face>, data: Data, tier: Tier) {
    let count = guard(|| {
        skrifa::font::Format::new((*data).as_ref()).map_or(0, |format| format.num_fonts())
    })
    .unwrap_or(0);
    // A collection's header gives its count, so it is capped before trying each.
    for index in 0..count.min(MAX_FACES as u32) {
        if faces.len() >= MAX_FACES {
            return;
        }
        if let Some(face) = Face::load(&data, index, tier) {
            faces.push(face);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
