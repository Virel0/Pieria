//! The frames of chosen streams, put together from the data packets' payloads in the order the
//! file holds them.

use std::ops::ControlFlow;

use pieria_core::{Buffered, Error, Limits, Source, read_exact_at};

use crate::object::INDEX;
use crate::packet::{Payload, payloads, starts};
use crate::{Asf, Format};

/// One frame, with its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Its stream's place in [`Asf::streams`].
    pub stream: usize,
    /// Its time in milliseconds from the file's start: when it plays, for audio; for video, when
    /// it's decoded, which for a codec with B-frames is before it's shown.
    pub time: i64,
    /// Whether decoding can start from it: what the file says for video, always for audio, as
    /// ffprobe has it.
    pub keyframe: bool,
    /// Where the data packet it starts in is in the file.
    pub offset: u64,
    /// Its data.
    pub data: Vec<u8>,
}

/// A frame some of whose data has come.
#[derive(Debug)]
struct Part {
    /// The frame's own number in its stream.
    number: u8,
    size: u32,
    frame: Frame,
}

/// Calls `each` with every frame of the streams `streams` (places in [`Asf::streams`]) that
/// starts in data packet number `from` or after it, until they end or `each` says to stop. A
/// frame that isn't whole is left out: one cut off by the end of the file, or missing a part.
/// Within `limits`.
pub fn each_frame<S: Source + ?Sized>(
    source: &S,
    asf: &Asf,
    streams: &[usize],
    from: u64,
    limits: &Limits,
    mut each: impl FnMut(Frame) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let mut wanted = Vec::with_capacity(streams.len());
    for &place in streams {
        let stream = asf.streams.get(place).ok_or(Error::Invalid {
            at: 0,
            what: "a stream the file doesn't have",
        })?;
        wanted.push((place, stream, None::<Part>));
    }
    let source = Buffered::new(source);
    let size = u64::from(asf.file.packet_size);
    let mut packet = vec![0; limits.allocation(size, 0)?];
    let mut at = asf.packets_at.saturating_add(from.saturating_mul(size));
    while asf
        .packets_end
        .is_none_or(|end| at.saturating_add(size) <= end)
    {
        match read_exact_at(&source, at, &mut packet) {
            // The file's end, or where it was cut.
            Err(Error::Truncated { .. }) => break,
            read => read?,
        }
        // Where the header doesn't say how long the packets go on, an index can follow them.
        if asf.packets_end.is_none() && !starts(&packet) && packet.starts_with(&INDEX) {
            break;
        }
        for payload in payloads(&packet, at)? {
            let found = wanted.iter_mut().find(|w| w.1.number == payload.number);
            let Some((place, stream, part)) = found else {
                continue;
            };
            let audio = matches!(stream.format, Format::Audio(_));
            let start = || Frame {
                stream: *place,
                time: i64::from(payload.time) - i64::from(asf.file.preroll_ms),
                keyframe: payload.keyframe || audio,
                offset: at,
                data: Vec::new(),
            };
            if let Some(frame) = take(part, &payload, at, limits, start)?
                && each(frame)?.is_break()
            {
                return Ok(());
            }
        }
        at = at.saturating_add(size);
    }
    Ok(())
}

/// Adds `payload`, found in the packet at `at`, to the frame it's part of, held in `part` until
/// it's whole, and gives the frame it completes.
fn take(
    part: &mut Option<Part>,
    payload: &Payload<'_>,
    at: u64,
    limits: &Limits,
    start: impl FnOnce() -> Frame,
) -> Result<Option<Frame>, Error> {
    if payload.offset == 0 {
        limits.allocation(payload.size.into(), at)?;
        *part = Some(Part {
            number: payload.frame,
            size: payload.size,
            frame: start(),
        });
    }
    let Some(held) = part else {
        return Ok(None);
    };
    let (have, size) = (held.frame.data.len() as u64, u64::from(held.size));
    let follows = held.number == payload.frame
        && held.size == payload.size
        && have == u64::from(payload.offset)
        && have.saturating_add(payload.data.len() as u64) <= size;
    if !follows {
        *part = None;
        return Ok(None);
    }
    held.frame.data.extend_from_slice(payload.data);
    if held.frame.data.len() as u64 != size {
        return Ok(None);
    }
    let whole = part.take().map(|p| p.frame);
    Ok(whole.filter(|f| !f.data.is_empty()))
}

#[cfg(test)]
mod tests;
