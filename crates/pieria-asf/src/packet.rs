//! A data packet: perhaps a start, a byte of bits saying which fields follow and how wide they
//! are, one doing the same for the payloads' fields, the fields, then the payloads, each a whole
//! frame of a stream, a part of one, or several small ones (`docs/observations/asf.md`). ffmpeg
//! writes a few of the layouts; the others were learned by writing its packets again with other
//! bits and widths until ffprobe gave the same frames. A layout it didn't is refused.

use pieria_core::Error;

use crate::fields::Fields;

/// The bit of a packet's first byte that says it's a start, not yet the layout; how many bytes
/// follow it, in its low bits; and those of its bits with which ffprobe reads no packet.
const START: u8 = 0x80;
const START_SIZE: u8 = 0x0F;
const START_UNSEEN: u8 = 0x60;

/// The layout's bit that says the packet counts its payloads.
const COUNTED: u8 = 0x01;

/// The most bytes a packet's fields before its payloads take: a start of 16, the two bytes of bits,
/// three fields of 4, the 6 nobody reads and a count.
pub(crate) const HEAD_MOST: u32 = 16 + 2 + 3 * 4 + 6 + 1;

/// How many bytes of a payload a frame's size and time take, any others after them not needed.
const OF_FRAME: u32 = 8;

/// A payload whose time is where its offset would be, holding several frames.
const SEVERAL: u32 = 1;

/// A frame of a stream, or a part of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Payload<'a> {
    /// The stream's number.
    pub number: u8,
    /// Whether the frame is a keyframe.
    pub keyframe: bool,
    /// The frame's own number, going round after the most its field holds.
    pub frame: u32,
    /// Where in the frame the data goes.
    pub offset: u32,
    /// The whole frame's size and its time in milliseconds, the preroll included; a part after
    /// the first can leave them out.
    pub whole: Option<(u32, u32)>,
    /// The data.
    pub data: &'a [u8],
}

/// A data packet's fields before its payloads.
#[derive(Debug, Clone)]
pub(crate) struct Head<'a> {
    /// How many bytes the packet takes.
    pub size: u32,
    /// How many of them, at its end, are unused.
    unused: u32,
    /// The byte that gives the widths of the payloads' fields.
    widths: u8,
    /// How many payloads it has and the width of their data's size, where it counts them.
    counted: Option<(u8, u8)>,
    /// Where the packet is in the file.
    at: u64,
    /// What follows these fields.
    rest: Fields<'a>,
}

fn unseen(at: u64) -> Error {
    Error::Unsupported {
        at,
        what: "an ASF data packet of a layout not seen",
    }
}

/// The field whose width is given by the low 2 bits of `width`: none, which stands for 0, or 1, 2
/// or 4 bytes.
fn field(f: &mut Fields<'_>, width: u8) -> Result<u32, Error> {
    match width & 3 {
        0 => Ok(0),
        1 => f.u8().map(u32::from),
        2 => f.u16().map(u32::from),
        _ => f.u32(),
    }
}

/// Reads the start of the data packet `bytes`, found at byte `at`. It takes `most` bytes unless
/// it says how many.
pub(crate) fn head(bytes: &[u8], at: u64, most: u32) -> Result<Head<'_>, Error> {
    let mut f = Fields::new(bytes, at);
    let mut layout = f.u8()?;
    if layout & START != 0 {
        if layout & START_UNSEEN != 0 {
            return Err(unseen(at));
        }
        f.take(usize::from(layout & START_SIZE))?;
        layout = f.u8()?;
    }
    let widths = f.u8()?;
    let size = match layout >> 5 & 3 {
        0 => most,
        width => field(&mut f, width)?,
    };
    if size == 0 || size > most {
        return Err(Error::Invalid {
            at,
            what: "an ASF data packet of no size, or larger than the file's largest",
        });
    }
    // A field ffprobe answers the same without.
    field(&mut f, layout >> 1)?;
    let unused = field(&mut f, layout >> 3)?;
    // A time and a duration, likewise.
    f.take(6)?;
    let counted = if layout & COUNTED != 0 {
        let count = f.u8()?;
        if count >> 6 == 0 {
            return Err(unseen(at));
        }
        Some((count & 0x3F, count >> 6))
    } else {
        None
    };
    Ok(Head {
        size,
        unused,
        widths,
        counted,
        at,
        rest: f,
    })
}

impl<'a> Head<'a> {
    /// The packet's payloads.
    pub(crate) fn payloads(&self) -> Result<Vec<Payload<'a>>, Error> {
        let at = self.rest.position();
        let bytes = self.rest.clone().rest();
        // What's left of the packet's size after its head and its unused bytes.
        let used = u64::from(self.size)
            .checked_sub(at.saturating_sub(self.at))
            .and_then(|n| n.checked_sub(self.unused.into()))
            .and_then(|n| bytes.get(..usize::try_from(n).ok()?))
            .ok_or(Error::Invalid {
                at,
                what: "an ASF data packet with more unused bytes than it has",
            })?;
        let mut f = Fields::new(used, at);
        let mut out = Vec::new();
        for _ in 0..self.counted.map_or(1, |(count, _)| count) {
            self.payload(&mut f, &mut out)?;
        }
        Ok(out)
    }

    /// Reads one payload into `out`: a frame, a part of one or several.
    fn payload(&self, f: &mut Fields<'a>, out: &mut Vec<Payload<'a>>) -> Result<(), Error> {
        let at = f.position();
        let stream = f.u8()?;
        let frame = field(f, self.widths >> 4)?;
        let offset = field(f, self.widths >> 2)?;
        let extra = field(f, self.widths)?;
        let unseen = Error::Unsupported {
            at,
            what: "an ASF payload of a layout not seen",
        };
        let (whole, step) = match extra {
            // Without a size, a part has to follow the one that gives it.
            0 if offset > 0 && self.widths & 3 != 0 => (None, 0),
            SEVERAL => (None, f.u8()?),
            OF_FRAME.. => {
                let whole = (f.u32()?, f.u32()?);
                f.take(usize::try_from(extra - OF_FRAME).unwrap_or(usize::MAX))?;
                (Some(whole), 0)
            }
            _ => return Err(unseen),
        };
        // Alone, its data runs to the unused bytes.
        let length = match self.counted {
            Some((_, width)) => usize::try_from(field(f, width)?).unwrap_or(usize::MAX),
            None => f.clone().rest().len(),
        };
        let at = f.position();
        let data = f.take(length)?;
        let payload = Payload {
            number: stream & 0x7F,
            keyframe: stream & 0x80 != 0,
            frame,
            offset,
            whole,
            data,
        };
        if extra != SEVERAL {
            out.push(payload);
            return Ok(());
        }
        // Whole frames, each after a byte for its size, `step` milliseconds apart from the time
        // in the offset's place. One of no size ends them.
        let mut f = Fields::new(data, at);
        let mut time = offset;
        while !f.clone().rest().is_empty() {
            let size = f.u8()?;
            if size == 0 {
                break;
            }
            out.push(Payload {
                offset: 0,
                whole: Some((size.into(), time)),
                data: f.take(size.into())?,
                ..payload
            });
            time = time.saturating_add(step.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
