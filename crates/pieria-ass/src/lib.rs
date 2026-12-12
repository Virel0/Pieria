//! Rendering ASS subtitles to pictures, for burning them into video: given a script read by
//! `pieria-subs`, the fonts attached to the video and a frame size, [`Renderer::render`] gives
//! the pictures of the events showing at a time, each an RGBA bitmap with its place in the
//! frame. [`blend`] lays them over a frame.
//!
//! How it draws follows libass, as ffmpeg's `ass` filter shows it, compared by output only
//! (`docs/decisions/ass-rendering.md`): the script's frame (`PlayResX` × `PlayResY`) is scaled
//! to the video's, a font size is the height of the face's line (its Windows ascent and
//! descent), lines wrap by the script's wrap style, events that would overlap are moved apart,
//! and each event is drawn as shadow, outline and fill. Text is laid out by Unicode's
//! bidirectional algorithm (`unicode-bidi`) and shaped with `harfrust`; glyphs are read with
//! `skrifa` and drawn with `tiny-skia`.
//!
//! What it follows: styles (font, size, bold, italic, colours and alphas, outline, shadow,
//! alignment, margins); line breaks (`\N`, `\n`, `\h`); and the override tags `\b`, `\i`, `\fn`,
//! `\fs`, `\c`, `\1c` to `\4c`, `\alpha`, `\1a` to `\4a`, `\bord`, `\shad`, `\an`, `\pos` and
//! `\fad`. Everything else (karaoke, movement, transforms, clipping, drawings, blur, rotation,
//! scaling, spacing, underline, opaque boxes) is left out for now: such text is drawn plainly,
//! and drawings not at all.
//!
//! Fonts are matched by family name, then weight and slant, among the fonts attached to the
//! video, then the font files the host gives, then the fonts in folders searched only when
//! needed (the system's: [`system_folders`]); a family found nowhere is drawn with Noto Sans,
//! built in. A character the chosen face lacks is drawn with the first face, in that order,
//! that has it ([`FontSources`]). Attached fonts are untrusted, so a font that makes the font
//! crates panic is caught and left out (see `fonts`), and folders are read within bounds.

#![forbid(unsafe_code)]

mod blend;
mod collide;
mod draw;
mod event;
mod fonts;
mod layout;
mod outline;
mod shape;
mod tags;
mod work;
mod wrap;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use pieria_core::{Error, Limits};
use pieria_subs::Subtitles;
use pieria_subs::styles::{self, Info, Style};

pub use blend::blend;
pub use fonts::{BUILT_IN_FONT_LICENCE, FontSources, system_folders};

/// The most events drawn at one time: those that started first. A script from a file can make
/// any number of events show at once, and each costs time to draw and to keep apart from the
/// others; heavy typesetting shows a few hundred.
pub const MAX_SHOWN: usize = 2048;

/// The most glyph-path points one call to [`Renderer::render`] draws for events new on
/// screen, as a multiple of what one event may take.
const NEW_POINTS: u64 = 4 * outline::MAX_POINTS as u64;
/// The most pixels one call paints for events new on screen, as a multiple of the frame's.
const NEW_PAINT: u64 = 16;

/// An event's picture and where it goes in the frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Its left edge, in frame pixels from the frame's left.
    pub x: i32,
    /// Its top edge, in frame pixels from the frame's top.
    pub y: i32,
    /// Its width in pixels; it lies wholly inside the frame.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Its pixels, row by row from the top, four bytes each: red, green, blue and alpha, the
    /// colours already multiplied by alpha. Shared, as an event's picture stays the same for as
    /// long as it shows (only its fade changes).
    pub pixels: Arc<[u8]>,
    /// How much of the picture to show, 0 to 255: below 255 while the event fades in or out.
    pub alpha: u8,
}

/// Draws a script's events at the times asked for. It keeps each event's picture while the
/// event shows, and where events were moved to keep them apart, so ask for times in order;
/// any order works, but jumping back redraws.
pub struct Renderer {
    events: Vec<event::Event>,
    /// Event indexes by start time, and the latest end among the events up to each.
    by_start: Vec<usize>,
    latest_end: Vec<i64>,
    styles: Vec<Style>,
    info: Info,
    fonts: fonts::Fonts,
    frame: (u32, u32),
    limits: Limits,
    scalers: outline::Scalers,
    drawn: HashMap<usize, event::Drawn>,
    places: collide::Places,
    /// The events showing at the last time asked for, by start; how many events, by start,
    /// had started by then; and that time. Times asked in order only add and drop events.
    active: Vec<usize>,
    started: usize,
    last: Option<i64>,
}

impl Renderer {
    /// A renderer for `subtitles` on frames `width` × `height` pixels. `attached` are the font
    /// files attached to the video (TrueType, OpenType or collections), `fallback` the font
    /// used for text whose font isn't among them or lacks a character. Fonts that can't be read
    /// are left out. Refused if the frame has no pixels or one frame's pictures could pass
    /// `limits`.
    pub fn new(
        subtitles: &Subtitles,
        attached: Vec<Vec<u8>>,
        fallback: Option<Vec<u8>>,
        width: u32,
        height: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let attached = attached.into_iter().map(Arc::new).collect();
        let fallback = fallback.map(Arc::new);
        Self::with_shared_fonts(subtitles, attached, fallback, width, height, limits)
    }

    /// As [`Renderer::new`], with the font files shared rather than taken, so renderers for
    /// several frame sizes, or several scripts, hold one copy of each.
    pub fn with_shared_fonts(
        subtitles: &Subtitles,
        attached: Vec<Arc<Vec<u8>>>,
        fallback: Option<Arc<Vec<u8>>>,
        width: u32,
        height: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let fonts = fonts::Fonts::shared(attached, fallback);
        Self::with_fonts(subtitles, fonts, width, height, limits)
    }

    /// A renderer for `subtitles` on frames `width` × `height` pixels, with the fonts of
    /// `sources`, searched in their order. Refused as [`Renderer::new`] is.
    pub fn with_sources(
        subtitles: &Subtitles,
        sources: FontSources,
        width: u32,
        height: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let fonts = fonts::Fonts::from_sources(sources);
        Self::with_fonts(subtitles, fonts, width, height, limits)
    }

    fn with_fonts(
        subtitles: &Subtitles,
        fonts: fonts::Fonts,
        width: u32,
        height: u32,
        limits: &Limits,
    ) -> Result<Self, Error> {
        if width == 0 || height == 0 {
            return Err(Error::Invalid {
                at: 0,
                what: "a frame with no pixels",
            });
        }
        // As much as drawing one event over the whole frame takes.
        limits.allocation(
            u64::from(width) * u64::from(height) * draw::BYTES_PER_PIXEL,
            0,
        )?;
        let (info, styles) = match &subtitles.script {
            Some(script) => (styles::info(script), styles::styles(script)),
            None => {
                let empty = pieria_subs::Script {
                    header: Vec::new(),
                    trailer: Vec::new(),
                };
                (styles::info(&empty), Vec::new())
            }
        };
        let events: Vec<event::Event> = subtitles.events.iter().map(event::Event::from).collect();
        let mut by_start: Vec<usize> = (0..events.len()).collect();
        by_start.sort_by_key(|&i| events.get(i).map(|e| (e.start, e.order)));
        let mut latest = i64::MIN;
        let latest_end = by_start
            .iter()
            .map(|&i| {
                latest = latest.max(events.get(i).map_or(i64::MIN, |e| e.end));
                latest
            })
            .collect();
        Ok(Self {
            events,
            by_start,
            latest_end,
            styles,
            info,
            fonts,
            frame: (width, height),
            limits: *limits,
            scalers: outline::Scalers::default(),
            drawn: HashMap::new(),
            places: collide::Places::default(),
            active: Vec::new(),
            started: 0,
            last: None,
        })
    }

    /// The pictures of the events showing at `time_ns` (shown from their start up to, not
    /// including, their end), in the order to lay them over the frame: by layer, then as the
    /// script lists them. Refused if their pictures together would pass the limits. At most
    /// [`MAX_SHOWN`] events are drawn at once.
    pub fn render(&mut self, time_ns: i64) -> Result<Vec<Image>, Error> {
        let showing = self.showing(time_ns);
        let shown: HashSet<usize> = showing.iter().copied().collect();
        self.drawn.retain(|id, _| shown.contains(id));
        let mut bytes: u64 = 0;
        // Events new on screen are drawn until this call's work passes its budget; the rest
        // wait for the next call, so a pile of events can't make one frame take seconds.
        let (mut points, mut painted) = (0u64, 0u64);
        let paint_budget = u64::from(self.frame.0) * u64::from(self.frame.1) * NEW_PAINT;
        for &id in &showing {
            if !self.drawn.contains_key(&id) {
                if points > NEW_POINTS || painted > paint_budget {
                    continue;
                }
                let drawn = self.draw_event(id)?;
                points = points.saturating_add(drawn.cost.points);
                painted = painted.saturating_add(drawn.cost.painted);
                self.drawn.insert(id, drawn);
            }
            let size = self
                .drawn
                .get(&id)
                .and_then(|d| d.image.as_ref())
                .map_or(0, |i| u64::from(i.width) * u64::from(i.height) * 4);
            bytes = bytes.saturating_add(size);
            self.limits.allocation(bytes, 0)?;
        }
        let areas: Vec<(usize, collide::Area)> = showing
            .iter()
            .filter_map(|&id| Some((id, self.drawn.get(&id)?.area?)))
            .collect();
        let moves: HashMap<usize, f32> = areas
            .iter()
            .map(|(id, _)| *id)
            .zip(self.places.place(&areas))
            .collect();
        let mut images = Vec::with_capacity(showing.len());
        for &id in &showing {
            let (Some(drawn), Some(event)) = (self.drawn.get(&id), self.events.get(id)) else {
                continue;
            };
            let Some(image) = &drawn.image else { continue };
            let dy = moves.get(&id).copied().unwrap_or(0.0);
            let mut image = image.clone();
            image.alpha = event.fade_alpha(drawn.fade, time_ns);
            if let Some(moved) = blend::moved(&image, dy.round() as i32, self.frame) {
                images.push((event.layer, event.order, moved));
            }
        }
        images.sort_by_key(|(layer, order, _)| (*layer, *order));
        Ok(images.into_iter().map(|(_, _, image)| image).collect())
    }

    /// The events showing at `time_ns`, in the order they came on screen, at most
    /// [`MAX_SHOWN`]. A later time than the last one asked for only adds the events started
    /// since and drops those ended; an earlier one looks them up afresh.
    fn showing(&mut self, time_ns: i64) -> Vec<usize> {
        match self.last {
            Some(last) if time_ns >= last => {
                while let Some(&i) = self.by_start.get(self.started) {
                    if self.events.get(i).is_none_or(|e| e.start > time_ns) {
                        break;
                    }
                    self.active.push(i);
                    self.started += 1;
                }
                let events = &self.events;
                self.active
                    .retain(|&i| events.get(i).is_some_and(|e| e.end > time_ns));
            }
            _ => (self.active, self.started) = self.look_up(time_ns),
        }
        self.last = Some(time_ns);
        self.active.iter().take(MAX_SHOWN).copied().collect()
    }

    /// The events showing at `time_ns` by start, and how many events had started.
    fn look_up(&self, time_ns: i64) -> (Vec<usize>, usize) {
        let started = self
            .by_start
            .partition_point(|&i| self.events.get(i).is_some_and(|e| e.start <= time_ns));
        let mut showing = Vec::new();
        for n in (0..started).rev() {
            if self.latest_end.get(n).is_none_or(|&end| end <= time_ns) {
                break;
            }
            if let Some(&i) = self.by_start.get(n)
                && self.events.get(i).is_some_and(|e| e.end > time_ns)
            {
                showing.push(i);
            }
        }
        showing.reverse();
        (showing, started)
    }

    fn draw_event(&mut self, id: usize) -> Result<event::Drawn, Error> {
        let Some(event) = self.events.get(id) else {
            return Ok(event::Drawn::default());
        };
        let style = event::style(&self.styles, &event.style);
        let mut scene = event::Scene {
            fonts: &mut self.fonts,
            info: &self.info,
            frame: self.frame,
            limits: &self.limits,
        };
        event.draw(&style, &mut scene, &mut self.scalers)
    }
}

#[cfg(test)]
mod tests;
