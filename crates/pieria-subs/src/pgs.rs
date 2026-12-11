//! Blu-ray's presentation graphics (PGS, `S_HDMV/PGS` in Matroska, stream type 0x90 in a
//! transport stream), which has no public specification. Written from the community's
//! description of the format and from patents that describe its structures
//! (`docs/decisions/pgs-subtitles.md` lists them), with ffmpeg run as a black box where they
//! leave a choice open.
//!
//! A display set is a presentation composition (what to show), any windows, palettes and
//! objects (run-length coded pictures, sent in pieces when large), and an end segment. An epoch
//! is a run of display sets sharing objects and palettes: it starts again at a composition whose
//! state says so, and later display sets send only what changed. Each display set gives one
//! [`Picture`], shown until the next.

mod rle;
mod segments;

use std::collections::HashMap;

use pieria_core::{Error, Limits};

use crate::picture::{Packet, Picture, Rect, Rgba, TRANSPARENT, charge};
use crate::ycbcr::{Matrix, to_rgb};
use segments::{Composition, Placed, State};

/// An object as the epoch holds it.
struct Object {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

/// An object whose pieces are still coming.
struct Pieces {
    object: u16,
    length: usize,
    data: Vec<u8>,
}

/// A PGS decoder: give it a track's packets in order with [`Pgs::decode`].
pub struct Pgs {
    limits: Limits,
    /// The epoch's palettes, as Y, Cr, Cb and alpha by index.
    palettes: HashMap<u8, Box<[[u8; 4]; 256]>>,
    objects: HashMap<u16, Object>,
    /// The bytes the epoch's objects take, held within one allocation's limit.
    held: usize,
    pieces: Option<Pieces>,
    /// The display set being read, and when it's shown.
    composition: Option<(Composition, i64, Option<i64>)>,
    /// The work the display set being read has taken: object pixels decoded and rectangle
    /// pixels copied, held within one allocation's limit so a stream can't multiply it by
    /// sending or placing objects again and again.
    work: u64,
    /// The most `work` reached in the last call to [`Pgs::decode`].
    peak: u64,
}

impl Pgs {
    /// A decoder whose objects, palettes and pictures stay within `limits`.
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            palettes: HashMap::new(),
            objects: HashMap::new(),
            held: 0,
            pieces: None,
            composition: None,
            work: 0,
            peak: 0,
        }
    }

    /// The most work one display set took during the last [`Pgs::decode`]: object pixels
    /// decoded and rectangle pixels copied. The decoder refuses a display set before this would
    /// pass one allocation's limit, so it never does; a fuzz target checks that.
    pub fn peak_work(&self) -> u64 {
        self.peak
    }

    /// Counts `cost` against the display set's work, refusing it past the limit.
    fn spend(&mut self, cost: usize, at: u64) -> Result<(), Error> {
        let next = self.work.saturating_add(cost as u64);
        self.limits.allocation(next, at)?;
        self.work = next;
        self.peak = self.peak.max(next);
        Ok(())
    }

    /// Reads the segments in `packet` and gives the pictures of the display sets they end.
    /// A display set's picture starts at the time of the packet holding its composition and
    /// lasts that packet's duration where the container gives one, else until the next.
    /// A segment that breaks the format is refused; the decoder can go on with the next
    /// packet.
    pub fn decode(&mut self, packet: &Packet<'_>) -> Result<Vec<Picture>, Error> {
        self.peak = self.work;
        let mut pictures = Vec::new();
        for segment in segments::split(packet.data) {
            let (kind, body, at) = segment?;
            match kind {
                segments::COMPOSITION => self.composition(body, at, packet)?,
                segments::PALETTE => self.palette(body, at)?,
                segments::OBJECT => self.piece(body, at)?,
                segments::END => {
                    if let Some((composition, start, end)) = self.composition.take() {
                        pictures.push(self.picture(&composition, start, end)?);
                    }
                }
                // Windows only bound what a player redraws; the objects place themselves.
                _ => {}
            }
        }
        Ok(pictures)
    }

    /// Starts a display set, and a new epoch if it says so.
    fn composition(&mut self, body: &[u8], at: u64, packet: &Packet<'_>) -> Result<(), Error> {
        let composition = segments::composition(body, at)?;
        self.limits.elements(composition.objects.len() as u64, at)?;
        if composition.state == State::EpochStart {
            self.palettes.clear();
            self.objects.clear();
            self.held = 0;
            self.pieces = None;
        }
        let end = packet.duration_ns.map(|d| packet.pts_ns.saturating_add(d));
        self.composition = Some((composition, packet.pts_ns, end));
        self.work = 0;
        Ok(())
    }

    /// Sets the entries a palette segment gives; the palette's others keep their colours.
    fn palette(&mut self, body: &[u8], at: u64) -> Result<(), Error> {
        let (id, entries) = segments::palette(body, at)?;
        let palette = self
            .palettes
            .entry(id)
            .or_insert_with(|| Box::new([[0; 4]; 256]));
        for &[index, y, cr, cb, alpha] in entries {
            if let Some(entry) = palette.get_mut(usize::from(index)) {
                *entry = [y, cr, cb, alpha];
            }
        }
        Ok(())
    }

    /// Takes a piece of an object, and the object once its last piece is in.
    fn piece(&mut self, body: &[u8], at: u64) -> Result<(), Error> {
        let piece = segments::piece(body, at)?;
        if let Some(length) = piece.first {
            let length = self.limits.allocation(u64::from(length), at)?;
            self.pieces = Some(Pieces {
                object: piece.object,
                length,
                data: Vec::with_capacity(length.min(64 * 1024)),
            });
        }
        let Some(pieces) = self.pieces.as_mut().filter(|p| p.object == piece.object) else {
            // A later piece without its first, as at a stream's start: nothing to add it to.
            return Ok(());
        };
        if pieces.data.len().saturating_add(piece.data.len()) > pieces.length {
            self.pieces = None;
            return Err(Error::Invalid {
                at,
                what: "an object longer than its first piece says",
            });
        }
        pieces.data.extend_from_slice(piece.data);
        if !piece.last {
            return Ok(());
        }
        let Some(done) = self.pieces.take() else {
            return Ok(());
        };
        let [w0, w1, h0, h1] = *done
            .data
            .first_chunk::<4>()
            .ok_or(Error::Truncated { at })?;
        let width = usize::from(u16::from_be_bytes([w0, w1]));
        let height = usize::from(u16::from_be_bytes([h0, h1]));
        let size = width.saturating_mul(height);
        let previous = self.objects.get(&done.object).map_or(0, |o| o.pixels.len());
        let held = self.held.saturating_sub(previous).saturating_add(size);
        self.limits.allocation(held as u64, at)?;
        self.spend(size, at)?;
        let pixels = rle::decode(done.data.get(4..).unwrap_or_default(), width, height)?;
        self.held = held;
        self.objects.insert(
            done.object,
            Object {
                width,
                height,
                pixels,
            },
        );
        Ok(())
    }

    /// The picture a composition shows: each placed object that the epoch holds, cropped as
    /// asked, in the composition's palette. Refused if its rectangles together take more than
    /// one allocation may, as many placements of one object could.
    fn picture(
        &mut self,
        composition: &Composition,
        start_ns: i64,
        end_ns: Option<i64>,
    ) -> Result<Picture, Error> {
        let matrix = Matrix::for_height(u32::from(composition.height));
        let palette: Vec<Rgba> = match self.palettes.get(&composition.palette) {
            Some(entries) => entries
                .iter()
                .map(|&[y, cr, cb, alpha]| {
                    // Entries never set, and fully transparent ones, are all the same.
                    if alpha == 0 {
                        return TRANSPARENT;
                    }
                    let [r, g, b] = to_rgb(matrix, y, cb, cr);
                    [r, g, b, alpha]
                })
                .collect(),
            None => vec![TRANSPARENT; 256],
        };
        let mut rects = Vec::new();
        let mut held = 0;
        for placed in &composition.objects {
            let Some(area) = self
                .objects
                .get(&placed.object)
                .and_then(|o| area(placed, o))
            else {
                continue;
            };
            let [_, _, width, height] = area;
            let pixels = width.saturating_mul(height);
            charge(&mut held, pixels, palette.len(), &self.limits)?;
            self.spend(pixels, 0)?;
            if let Some(object) = self.objects.get(&placed.object) {
                rects.extend(rect(placed, object, area, &palette));
            }
        }
        Ok(Picture {
            start_ns,
            end_ns,
            width: u32::from(composition.width),
            height: u32::from(composition.height),
            rects,
        })
    }
}

/// The part of an object a placement shows, as left, top, width and height in the object: the
/// whole object, or its cropping rectangle cut to the object. None if nothing of it is left.
fn area(placed: &Placed, object: &Object) -> Option<[usize; 4]> {
    let [left, top, width, height] = match placed.crop {
        Some([l, t, w, h]) => {
            let (l, t) = (usize::from(l), usize::from(t));
            let w = usize::from(w).min(object.width.saturating_sub(l));
            let h = usize::from(h).min(object.height.saturating_sub(t));
            [l, t, w, h]
        }
        None => [0, 0, object.width, object.height],
    };
    (width > 0 && height > 0).then_some([left, top, width, height])
}

/// The rectangle a placed object shows: its `area`, at the composition's position.
fn rect(
    placed: &Placed,
    object: &Object,
    [left, top, width, height]: [usize; 4],
    palette: &[Rgba],
) -> Option<Rect> {
    let mut pixels = Vec::with_capacity(width * height);
    for row in object.pixels.chunks(object.width).skip(top).take(height) {
        pixels.extend_from_slice(row.get(left..left + width)?);
    }
    Some(Rect {
        x: u32::from(placed.x),
        y: u32::from(placed.y),
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        pixels,
        palette: palette.to_vec(),
        forced: placed.forced,
    })
}

#[cfg(test)]
mod tests;
