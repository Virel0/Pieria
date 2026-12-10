//! DVB subtitles (ETSI EN 300 743 V1.6.1, free from ETSI): `S_DVBSUB` in Matroska, stream type
//! 0x06 with a subtitling descriptor in a transport stream.
//!
//! A page shows regions, each a buffer of 2-, 4- or 8-bit pixels with a CLUT family;
//! objects are drawn into the regions that list them as their data arrives, and the page
//! composition says which regions show where. A display set ends with an end segment, and gives
//! one [`Picture`]: the shown regions as they are then, lasting the page's time-out. An epoch
//! (a page in "mode change" state) drops every region and CLUT before it.
//!
//! A display set's segments all carry one presentation time (5.1.2), and 7.2.6 lets a decoder
//! do without the end segment; so a display set left without one is complete when a packet
//! with another time brings segments of the page.

mod clut;
mod pixels;
mod segments;

use std::collections::HashMap;

use pieria_core::{Error, Limits};

use crate::picture::{Packet, Picture, Rect, Rgba, charge};
use clut::Family;
use segments::{Display, RegionSetup, State};

/// A region's buffer and how it's drawn.
struct Region {
    width: usize,
    height: usize,
    depth: u8,
    clut: u8,
    objects: Vec<(u16, u32, u32)>,
    pixels: Vec<u8>,
}

/// A DVB subtitle decoder: give it a track's packets in order with [`Dvb::decode`].
pub struct Dvb {
    limits: Limits,
    /// The composition and ancillary page to read, if known; else every page.
    pages: Option<(u16, u16)>,
    display: Display,
    time_out: u8,
    shown: Vec<(u8, u32, u32)>,
    regions: HashMap<u8, Region>,
    cluts: HashMap<u8, Family>,
    /// The bytes the regions take, held within one allocation's limit.
    held: usize,
    /// When the display set being read is shown.
    pending: Option<i64>,
    /// The work its objects' painting has taken: runs and rows walked and region pixels
    /// covered, held within one allocation's limit so repeated placements can't multiply it
    /// without end.
    work: u64,
    /// The most `work` reached in the last call to [`Dvb::decode`].
    peak: u64,
    /// Pictures complete but not yet given, because the packet that completed them was refused.
    ready: Vec<Picture>,
}

impl Dvb {
    /// A decoder for the subtitles on composition page `composition`, with shared data on
    /// `ancillary` (from Matroska's CodecPrivate or the subtitling descriptor), or of every page
    /// when they aren't known; within `limits`.
    pub fn new(pages: Option<(u16, u16)>, limits: Limits) -> Self {
        Self {
            limits,
            pages,
            display: Display::default(),
            time_out: 0,
            shown: Vec::new(),
            regions: HashMap::new(),
            cluts: HashMap::new(),
            held: 0,
            pending: None,
            work: 0,
            peak: 0,
            ready: Vec::new(),
        }
    }

    /// The composition and ancillary pages a Matroska `S_DVBSUB` track's CodecPrivate names
    /// (two 16-bit page IDs and the subtitling type, as in the subtitling descriptor), if it
    /// holds them.
    pub fn pages(private: &[u8]) -> Option<(u16, u16)> {
        let [c0, c1, a0, a1] = *private.first_chunk::<4>()?;
        Some((u16::from_be_bytes([c0, c1]), u16::from_be_bytes([a0, a1])))
    }

    /// The most work one display set took during the last [`Dvb::decode`]: runs or rows walked
    /// and region pixels covered by its objects' placements. The decoder refuses a display set
    /// before this would pass one allocation's limit, so it never does; a fuzz target checks
    /// that.
    pub fn peak_work(&self) -> u64 {
        self.peak
    }

    /// Reads the segments in `packet` and gives the pictures of the display sets they end. A
    /// display set's picture starts at the time of its first packet and lasts the page's
    /// time-out; a time-out of 0 gives no end. A display set ends with its end segment, or when
    /// a packet with another time brings the page's segments. A segment that breaks the format,
    /// or a display set past the limits, is refused, and the display set it belongs to is
    /// dropped; the decoder can go on with the next packet.
    pub fn decode(&mut self, packet: &Packet<'_>) -> Result<Vec<Picture>, Error> {
        self.peak = self.work;
        let read = self.segments(packet);
        if read.is_err() {
            self.pending = None;
            self.work = 0;
        }
        read.map(|()| std::mem::take(&mut self.ready))
    }

    /// Reads `packet`'s segments, keeping the pictures they complete in `ready`.
    fn segments(&mut self, packet: &Packet<'_>) -> Result<(), Error> {
        for segment in segments::split(packet.data) {
            let segment = segment?;
            if self
                .pages
                .is_some_and(|(c, a)| segment.page != c && segment.page != a)
            {
                continue;
            }
            if let Some(start) = self.pending
                && start != packet.pts_ns
            {
                self.pending = None;
                self.work = 0;
                let picture = self.picture(start)?;
                self.ready.push(picture);
            }
            let start = *self.pending.get_or_insert(packet.pts_ns);
            let (body, at) = (segment.body, segment.at);
            match segment.kind {
                segments::DISPLAY => self.display = segments::display(body, at)?,
                segments::PAGE => self.page(body, at)?,
                segments::REGION => self.region(segments::region(body, at)?, at)?,
                segments::CLUT => {
                    let id = *body.first().ok_or(Error::Truncated { at })?;
                    clut::define(self.cluts.entry(id).or_default(), body, at)?;
                }
                segments::OBJECT => self.object(body, at)?,
                segments::END => {
                    self.pending = None;
                    self.work = 0;
                    let picture = self.picture(start)?;
                    self.ready.push(picture);
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Takes a page composition, starting an epoch if it says so.
    fn page(&mut self, body: &[u8], at: u64) -> Result<(), Error> {
        let page = segments::page(body, at)?;
        self.limits.elements(page.regions.len() as u64, at)?;
        if page.state == State::ModeChange {
            self.regions.clear();
            self.cluts.clear();
            self.held = 0;
        }
        self.time_out = page.time_out;
        self.shown = page.regions;
        Ok(())
    }

    /// Takes a region composition: a new region, or a change to one of the epoch's, filled
    /// with its background colour if it says so.
    fn region(&mut self, setup: RegionSetup, at: u64) -> Result<(), Error> {
        self.limits.elements(setup.objects.len() as u64, at)?;
        let (width, height) = (usize::from(setup.width), usize::from(setup.height));
        let size = width.saturating_mul(height);
        let same = self
            .regions
            .get(&setup.id)
            .is_some_and(|r| r.width == width && r.height == height && r.depth == setup.depth);
        if !same {
            let previous = self.regions.get(&setup.id).map_or(0, |r| r.pixels.len());
            let held = self.held.saturating_sub(previous).saturating_add(size);
            self.limits.allocation(held as u64, at)?;
            self.held = held;
            self.regions.insert(
                setup.id,
                Region {
                    width,
                    height,
                    depth: setup.depth,
                    clut: setup.clut,
                    objects: Vec::new(),
                    pixels: vec![0; size],
                },
            );
        }
        let Some(region) = self.regions.get_mut(&setup.id) else {
            return Ok(());
        };
        region.clut = setup.clut;
        region.objects = setup.objects;
        if setup.fill {
            let [eight, four, two] = setup.background;
            let code = match region.depth {
                2 => two,
                4 => four,
                _ => eight,
            };
            region.pixels.fill(code);
        }
        Ok(())
    }

    /// Takes an object data segment: decodes the object once and paints it into every region
    /// that lists it, counting each placement's work against the display set's. An object
    /// placed once is painted as it's decoded; one placed several times is decoded into runs
    /// first and those painted at each place. Objects coded as characters need a character
    /// table the standard leaves to each broadcaster, so they're passed over.
    fn object(&mut self, body: &[u8], at: u64) -> Result<(), Error> {
        let short = || Error::Truncated { at };
        let [o0, o1, flags] = *body.first_chunk::<3>().ok_or_else(short)?;
        let id = u16::from_be_bytes([o0, o1]);
        let keep_one = flags & 0x02 != 0;
        let data = body.get(3..).unwrap_or_default();
        let method = (flags >> 2) & 3;
        let placements: usize = self
            .regions
            .values()
            .map(|r| r.objects.iter().filter(|(o, _, _)| *o == id).count())
            .sum();
        let drawing = match method {
            0 if placements == 1 => None,
            0 => Some(fields(data, at, &self.limits)?),
            2 => Some(pixels::progressive(data, &self.limits)?),
            _ => return Ok(()),
        };
        // The runs walked: those recorded, or at most a few for each byte of the object's data.
        let items = drawing
            .as_ref()
            .map_or(data.len() as u64 * 4, |d| d.items() as u64);
        for region in self.regions.values_mut() {
            let Region {
                width,
                height,
                depth,
                objects,
                pixels,
                ..
            } = region;
            for &(_, x, y) in objects.iter().filter(|(o, _, _)| *o == id) {
                let area = width.saturating_mul(*height) as u64;
                let work = self.work.saturating_add(items).saturating_add(area);
                self.limits.allocation(work, at)?;
                self.work = work;
                self.peak = self.peak.max(work);
                let mut target = pixels::Target {
                    width: *width,
                    height: *height,
                    depth: *depth,
                    x: usize::try_from(x).unwrap_or(usize::MAX),
                    y: usize::try_from(y).unwrap_or(usize::MAX),
                    keep_one,
                    pixels,
                };
                match &drawing {
                    Some(drawing) => drawing.paint(&mut target),
                    None => paint_fields(&mut target, data, at)?,
                }
            }
        }
        Ok(())
    }

    /// The picture the page shows now: its regions where the epoch holds them, in their
    /// CLUTs, placed in the display's window. Refused if its rectangles together take more than
    /// one allocation may, as a page listing one region many times could.
    fn picture(&self, start_ns: i64) -> Result<Picture, Error> {
        let mut rects = Vec::new();
        let mut held = 0;
        for &(id, x, y) in &self.shown {
            let Some(region) = self.regions.get(&id) else {
                continue;
            };
            let colours = match region.depth {
                2 => 4,
                4 => 16,
                _ => 256,
            };
            charge(&mut held, region.pixels.len(), colours, &self.limits)?;
            let default = Family::default();
            let family = self.cluts.get(&region.clut).unwrap_or(&default);
            let palette: Vec<Rgba> = match region.depth {
                2 => family.two.to_vec(),
                4 => family.four.to_vec(),
                _ => family.eight.to_vec(),
            };
            rects.push(Rect {
                x: x.saturating_add(self.display.x),
                y: y.saturating_add(self.display.y),
                width: u32::try_from(region.width).unwrap_or(0),
                height: u32::try_from(region.height).unwrap_or(0),
                pixels: region.pixels.clone(),
                palette,
                forced: false,
            });
        }
        let end_ns = (self.time_out > 0)
            .then(|| start_ns.saturating_add(i64::from(self.time_out) * 1_000_000_000));
        Ok(Picture {
            start_ns,
            end_ns,
            width: self.display.width,
            height: self.display.height,
            rects,
        })
    }
}

/// An object's two fields of pixels (table 17): the top field's lines are the object's even
/// ones, the bottom's its odd ones, and a bottom field of no bytes repeats the top one.
fn field_data(data: &[u8], at: u64) -> Result<(&[u8], &[u8]), Error> {
    let [t0, t1, b0, b1] = *data.first_chunk::<4>().ok_or(Error::Truncated { at })?;
    let top_length = usize::from(u16::from_be_bytes([t0, t1]));
    let bottom_length = usize::from(u16::from_be_bytes([b0, b1]));
    let top = data.get(4..4 + top_length).ok_or(Error::Truncated { at })?;
    let bottom = if bottom_length == 0 {
        top
    } else {
        data.get(4 + top_length..4 + top_length + bottom_length)
            .ok_or(Error::Truncated { at })?
    };
    Ok((top, bottom))
}

/// Paints an object coded as two fields straight into a region.
fn paint_fields(target: &mut pixels::Target<'_>, data: &[u8], at: u64) -> Result<(), Error> {
    let (top, bottom) = field_data(data, at)?;
    let mut maps = pixels::Maps::default();
    pixels::field(target, &mut maps, top, 0);
    pixels::field(target, &mut maps, bottom, 1);
    Ok(())
}

/// Decodes an object coded as two fields into runs, refusing runs past the element limit.
fn fields(data: &[u8], at: u64, limits: &Limits) -> Result<pixels::Drawing, Error> {
    let (top, bottom) = field_data(data, at)?;
    let mut recorder = pixels::Recorder {
        // Most codes are a byte or more; this saves growing the list as it fills.
        runs: Vec::with_capacity(top.len().saturating_add(bottom.len())),
        maps: vec![pixels::Maps::default()],
        cap: usize::try_from(limits.max_elements).unwrap_or(usize::MAX),
        overflowed: false,
    };
    let mut maps = pixels::Maps::default();
    pixels::field(&mut recorder, &mut maps, top, 0);
    pixels::field(&mut recorder, &mut maps, bottom, 1);
    if recorder.overflowed {
        return Err(Error::TooLarge {
            at,
            limit: pieria_core::Limit::Elements,
        });
    }
    Ok(pixels::Drawing::Runs(recorder.runs, recorder.maps))
}

#[cfg(test)]
mod tests;
