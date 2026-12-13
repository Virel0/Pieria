//! Picture subtitles (Blu-ray's PGS, DVB's and DVD's), decoded into one shape: a [`Picture`] is
//! what the screen shows from one moment, as rectangles of palette-indexed pixels on a frame of
//! the video's size, and it lasts until its end or, where the stream gives none, until the
//! next picture. Each decoder takes a track's [`Packet`]s in order and gives its pictures as
//! their display sets complete.

use pieria_core::{Error, Limits};

mod fit;

pub use fit::Placed;

/// One packet of a picture subtitle track: a Matroska block, an MP4 sample or a transport
/// stream's PES packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet<'a> {
    /// When it's shown, in nanoseconds: the block's timestamp or the PES packet's presentation
    /// time.
    pub pts_ns: i64,
    /// For how long, in nanoseconds, where the container says (a Matroska BlockDuration, an
    /// MP4 sample's duration).
    pub duration_ns: Option<i64>,
    /// Its data.
    pub data: &'a [u8],
}

/// A colour with straight (not premultiplied) alpha: red, green, blue and opacity, 0 to 255.
pub type Rgba = [u8; 4];

/// A fully transparent colour, for indices a palette doesn't define.
pub const TRANSPARENT: Rgba = [0, 0, 0, 0];

/// What the screen shows from one moment until the next picture or its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// When it's shown, in nanoseconds.
    pub start_ns: i64,
    /// When it goes, in nanoseconds; None when it stays until the next picture.
    pub end_ns: Option<i64>,
    /// The width of the frame the rectangles are placed on, the video's.
    pub width: u32,
    /// The height of that frame.
    pub height: u32,
    /// What's shown, drawn in order; none clears the screen.
    pub rects: Vec<Rect>,
}

/// A rectangle of palette-indexed pixels at a place on the frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rect {
    /// Its left edge, in pixels from the frame's.
    pub x: u32,
    /// Its top edge, in pixels from the frame's.
    pub y: u32,
    /// Its width in pixels.
    pub width: u32,
    /// Its height in pixels.
    pub height: u32,
    /// Its pixels, row by row from the top, each an index into `palette`.
    pub pixels: Vec<u8>,
    /// Its colours; an index past the end is transparent.
    pub palette: Vec<Rgba>,
    /// Whether it's shown even when subtitles are off: a forced subtitle, such as a sign or a
    /// line in another language.
    pub forced: bool,
}

impl Rect {
    /// Its pixels as RGBA, four bytes each, row by row.
    pub fn rgba(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|&i| {
                self.palette
                    .get(usize::from(i))
                    .copied()
                    .unwrap_or(TRANSPARENT)
            })
            .collect()
    }
}

impl Picture {
    /// The whole frame as RGBA, four bytes a pixel row by row, transparent where no rectangle
    /// is, each rectangle's pixels replacing what's under them (they don't overlap in streams
    /// written to their specifications), and parts outside the frame left out; within `limits`.
    pub fn frame(&self, limits: &Limits) -> Result<Vec<u8>, Error> {
        let bytes = u64::from(self.width)
            .saturating_mul(u64::from(self.height))
            .saturating_mul(4);
        let mut frame = vec![0; limits.allocation(bytes, 0)?];
        let stride = usize::try_from(self.width).unwrap_or(usize::MAX);
        for rect in &self.rects {
            let colours = rect.rgba();
            let width = usize::try_from(rect.width).unwrap_or(0);
            if width == 0 {
                continue;
            }
            for (row, line) in (0..).zip(colours.chunks(width.saturating_mul(4))) {
                let y = rect.y.saturating_add(row);
                if y >= self.height {
                    break;
                }
                let (x, y) = (
                    usize::try_from(rect.x).unwrap_or(usize::MAX),
                    usize::try_from(y).unwrap_or(usize::MAX),
                );
                let visible = stride.saturating_sub(x).min(width);
                let start = y.saturating_mul(stride).saturating_add(x).saturating_mul(4);
                let (Some(to), Some(from)) = (
                    frame.get_mut(start..start.saturating_add(visible * 4)),
                    line.get(..visible * 4),
                ) else {
                    continue;
                };
                to.copy_from_slice(from);
            }
        }
        Ok(frame)
    }
}

/// Adds a rectangle of `pixels` palette indices and `colours` palette entries to `held`, the
/// bytes one picture's rectangles take so far, refusing a picture past one allocation in
/// `limits`. A stream that places one object or region many times could otherwise make a
/// picture of many copies far larger than anything it holds.
pub(crate) fn charge(
    held: &mut u64,
    pixels: usize,
    colours: usize,
    limits: &Limits,
) -> Result<(), Error> {
    let bytes = (pixels as u64).saturating_add((colours as u64).saturating_mul(4));
    *held = held.saturating_add(bytes);
    limits.allocation(*held, 0).map(|_| ())
}

/// Ends each picture when the next starts, if it would last longer or has no end of its own,
/// since a picture replaces the one before on the screen: what a list of cues needs. The last
/// picture keeps its end, or none.
pub fn end_at_next(pictures: &mut [Picture]) {
    let starts: Vec<i64> = pictures.iter().map(|p| p.start_ns).skip(1).collect();
    for (picture, next) in pictures.iter_mut().zip(starts) {
        picture.end_ns = Some(picture.end_ns.map_or(next, |end| end.min(next)));
    }
}

#[cfg(test)]
mod tests;
