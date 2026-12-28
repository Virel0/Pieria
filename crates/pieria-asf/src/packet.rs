//! A data packet, laid out as every one ffmpeg wrote was (`docs/observations/asf.md`): three bytes
//! that are always the same, one saying how the packet starts and ends, another that's always the
//! same, how many bytes at the end are unused, two times, then the payloads, each a whole frame of
//! a stream or a part of one. Packets of other layouts are refused: ffmpeg wrote none to learn them
//! from.

use pieria_core::Error;

use crate::fields::Fields;

/// The three bytes every packet starts with.
const START: [u8; 3] = [0x82, 0, 0];

/// The bits of the byte after them: whether the packet counts its payloads, and whether the
/// number of unused bytes at its end takes one byte or two.
const COUNTED: u8 = 0x01;
const UNUSED_U8: u8 = 0x08;
const UNUSED_U16: u8 = 0x10;

/// The byte after that, the same in every packet.
const SECOND: u8 = 0x5D;

/// What a payload count's top 2 bits were in every packet.
const COUNT_TOP: u8 = 0x80;

/// The byte before a frame's size and time in every payload: how many bytes those take.
const OF_FRAME: u8 = 8;

/// A frame of a stream, or a part of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Payload<'a> {
    /// The stream's number.
    pub number: u8,
    /// Whether the frame is a keyframe.
    pub keyframe: bool,
    /// The frame's own number, going round after 255.
    pub frame: u8,
    /// Where in the frame the data goes.
    pub offset: u32,
    /// The whole frame's size.
    pub size: u32,
    /// The frame's time in milliseconds, the preroll included.
    pub time: u32,
    /// The data.
    pub data: &'a [u8],
}

/// Whether `packet` starts as a data packet does.
pub(crate) fn starts(packet: &[u8]) -> bool {
    packet.starts_with(&START)
}

/// The payloads of the data packet `packet`, found at byte `at`.
pub(crate) fn payloads(packet: &[u8], at: u64) -> Result<Vec<Payload<'_>>, Error> {
    let mut f = Fields::new(packet, at);
    let unseen = Error::Unsupported {
        at,
        what: "an ASF data packet of a layout not seen",
    };
    let (start, layout, second) = (f.array()?, f.u8()?, f.u8()?);
    if start != START || second != SECOND {
        return Err(unseen);
    }
    let unused = match layout & !COUNTED {
        0 => 0,
        UNUSED_U8 => u16::from(f.u8()?),
        // Seen only beside a count.
        UNUSED_U16 if layout & COUNTED != 0 => f.u16()?,
        _ => return Err(unseen),
    };
    // A time and a duration, which ffprobe answers the same without.
    f.take(6)?;
    let count = if layout & COUNTED != 0 {
        let count = f.u8()?;
        if count & !0x3F != COUNT_TOP {
            return Err(unseen);
        }
        Some(count & 0x3F)
    } else {
        None
    };
    let at = f.position();
    let rest = f.rest();
    let used = rest.len().checked_sub(unused.into());
    let used = used.and_then(|n| rest.get(..n)).ok_or(Error::Invalid {
        at,
        what: "an ASF data packet with more unused bytes than it has",
    })?;
    let mut f = Fields::new(used, at);
    (0..count.unwrap_or(1))
        .map(|_| payload(&mut f, count.is_some()))
        .collect()
}

/// Reads one payload, whose data runs to the end of `f` where it isn't `sized`.
fn payload<'a>(f: &mut Fields<'a>, sized: bool) -> Result<Payload<'a>, Error> {
    let at = f.position();
    let (stream, frame, offset) = (f.u8()?, f.u8()?, f.u32()?);
    if f.u8()? != OF_FRAME {
        return Err(Error::Unsupported {
            at,
            what: "an ASF payload of a layout not seen",
        });
    }
    let (size, time) = (f.u32()?, f.u32()?);
    let length = if sized {
        usize::from(f.u16()?)
    } else {
        f.clone().rest().len()
    };
    Ok(Payload {
        number: stream & 0x7F,
        keyframe: stream & 0x80 != 0,
        frame,
        offset,
        size,
        time,
        data: f.take(length)?,
    })
}

#[cfg(test)]
mod tests;
