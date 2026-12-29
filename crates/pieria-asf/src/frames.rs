//! The frames of chosen streams, put together from the data packets' payloads in the order the
//! file holds them.

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use pieria_core::{Buffered, Error, Limits, Source, read_exact_at};

use crate::object::INDEX;
use crate::packet::{HEAD_MOST, Payload, head};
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
    number: u32,
    size: u32,
    frame: Frame,
    /// Parts that came before one they follow, by where in the frame they go.
    early: BTreeMap<u32, Vec<u8>>,
    /// How many bytes those hold.
    waiting: u64,
}

/// How each of an audio stream's frames is stored, where its bytes aren't in their order: `rows`
/// rows of `row` bytes, to be read down their columns, `piece` bytes wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Spread {
    pub rows: u8,
    pub row: u16,
    pub piece: u16,
}

impl Spread {
    /// `data` in its order. A frame of another size, or whose rows don't divide into pieces, is
    /// left as it is, as ffprobe leaves it.
    fn gather(self, data: Vec<u8>) -> Vec<u8> {
        let (rows, row) = (usize::from(self.rows), usize::from(self.row));
        let piece = usize::from(self.piece);
        if rows < 2 || data.len() != rows * row || row.checked_rem(piece) != Some(0) {
            return data;
        }
        let mut out = Vec::with_capacity(data.len());
        for column in (0..row).step_by(piece) {
            for start in (column..data.len()).step_by(row) {
                out.extend_from_slice(data.get(start..start + piece).unwrap_or_default());
            }
        }
        out
    }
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
    let (least, most) = (asf.file.least_packet_size, asf.file.packet_size);
    let mut buffer = vec![0; limits.allocation(most.into(), 0)?];
    // Packets of one size are found by their number; others only by walking those before them.
    let (mut at, mut before) = if least == most {
        let skipped = from.saturating_mul(most.into());
        (asf.packets_at.saturating_add(skipped), 0)
    } else {
        (asf.packets_at, from)
    };
    // Packets that can say their size are read to their fields first, then for that size: small
    // ones in a file whose largest are large would cost as much as those otherwise.
    let first = if least == most {
        most
    } else {
        most.min(HEAD_MOST)
    };
    loop {
        let start = bytes_at(&source, at, asf.packets_end, first, &mut buffer)?;
        // Where the header doesn't say how long the packets go on, an index can follow them.
        if asf.packets_end.is_none() && start.starts_with(&INDEX) {
            break;
        }
        // The packets' end, or where the file was cut.
        let short = start.len() < first as usize;
        if start.is_empty() || short && least == most {
            break;
        }
        let size = match head(start, at, most) {
            Err(Error::Truncated { .. }) if short => break,
            head => head?.size,
        };
        let packet = bytes_at(&source, at, asf.packets_end, size, &mut buffer)?;
        if packet.len() < size as usize {
            break;
        }
        let head = head(packet, at, most)?;
        let next = at.saturating_add(size.max(least).into());
        if before > 0 {
            before -= 1;
            at = next;
            continue;
        }
        for payload in head.payloads()? {
            let found = wanted.iter_mut().find(|w| w.1.number == payload.number);
            let Some((place, stream, part)) = found else {
                continue;
            };
            let audio = matches!(stream.format, Format::Audio(_));
            let start = |time: u32| Frame {
                stream: *place,
                time: i64::from(time) - i64::from(asf.file.preroll_ms),
                keyframe: payload.keyframe || audio,
                offset: at,
                data: Vec::new(),
            };
            if let Some(mut frame) = take(part, &payload, at, limits, start)? {
                if let Some(spread) = stream.spread {
                    frame.data = spread.gather(frame.data);
                }
                if each(frame)?.is_break() {
                    return Ok(());
                }
            }
        }
        at = next;
    }
    Ok(())
}

/// The `size` bytes from `at`, read into `buffer`, or as many of them as come before `end` and the
/// file's own.
fn bytes_at<'a, S: Source + ?Sized>(
    source: &S,
    at: u64,
    end: Option<u64>,
    size: u32,
    buffer: &'a mut [u8],
) -> Result<&'a [u8], Error> {
    let left = end.map_or(u64::MAX, |end| end.saturating_sub(at));
    let left = usize::try_from(left).unwrap_or(usize::MAX);
    let size = usize::try_from(size).unwrap_or(usize::MAX).min(left);
    let wanted = buffer.get_mut(..size).unwrap_or_default();
    let read = match read_exact_at(source, at, wanted) {
        Err(Error::Truncated { at: end }) => usize::try_from(end - at).unwrap_or(0),
        read => read.map(|()| size)?,
    };
    Ok(wanted.get(..read).unwrap_or_default())
}

/// Adds `payload`, found in the packet at `at`, to the frame it's part of, held in `part` until
/// it's whole, and gives the frame it completes.
fn take(
    part: &mut Option<Part>,
    payload: &Payload<'_>,
    at: u64,
    limits: &Limits,
    start: impl FnOnce(u32) -> Frame,
) -> Result<Option<Frame>, Error> {
    if payload.offset == 0
        && let Some((size, time)) = payload.whole
    {
        limits.allocation(size.into(), at)?;
        *part = Some(Part {
            number: payload.frame,
            size,
            frame: start(time),
            early: BTreeMap::new(),
            waiting: 0,
        });
    }
    let Some(held) = part else {
        return Ok(None);
    };
    let have = held.frame.data.len() as u64;
    let size = payload.data.len() as u64;
    let end = u64::from(payload.offset).saturating_add(size);
    // Parts that don't overlap are together no larger than their frame, whatever a file says.
    let room = held.waiting.saturating_add(have).saturating_add(size) <= held.size.into();
    let belongs = held.number == payload.frame
        && payload.whole.is_none_or(|(size, _)| size == held.size)
        && have <= payload.offset.into()
        && end <= held.size.into()
        && room
        && !held.early.contains_key(&payload.offset);
    if !belongs {
        *part = None;
        return Ok(None);
    }
    if have == u64::from(payload.offset) {
        held.frame.data.extend_from_slice(payload.data);
        while let Some(data) = next_part(held) {
            held.frame.data.extend_from_slice(&data);
        }
    } else if size > 0 {
        held.waiting += size;
        held.early.insert(payload.offset, payload.data.to_vec());
    }
    if held.frame.data.len() as u64 != u64::from(held.size) {
        return Ok(None);
    }
    let whole = part.take().map(|p| p.frame);
    Ok(whole.filter(|f| !f.data.is_empty()))
}

/// The part that goes where `held`'s data ends, if it came already.
fn next_part(held: &mut Part) -> Option<Vec<u8>> {
    let have = u32::try_from(held.frame.data.len()).ok()?;
    let part = held.early.remove(&have)?;
    held.waiting = held.waiting.saturating_sub(part.len() as u64);
    Some(part)
}

#[cfg(test)]
mod tests;
