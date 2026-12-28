//! Walking a program stream's packs, headers and PES packets (ITU-T H.222.0, 2.5.3): each starts
//! with the bytes 00 00 01 and a code of 0xB9 or more, which video data never holds.

use std::ops::ControlFlow;

use pieria_core::{Error, Source};
use pieria_headers::ac3;

use super::NAVIGATION;
use super::clock::ahead;
use crate::pes;
use crate::scan::fill;

/// The start codes' last bytes: the end of a program, a pack, and the first with a length.
const END: u8 = 0xB9;
pub(super) const PACK: u8 = 0xBA;
const SYSTEM: u8 = 0xBB;

/// The number AC-3 is listed by where private stream 1 has none: DVD's first, as ffprobe does.
const AC3: u16 = 0x80;

/// Private streams 1 and 2.
const PRIVATE_1: u8 = 0xBD;
const PRIVATE_2: u8 = 0xBF;

/// A pack header's length without its stuffing, and MPEG-1's, which has none.
const PACK_HEADER: usize = 14;
const MPEG1_PACK_HEADER: usize = 12;
/// How long a packet can be: its start code, its length and what that counts.
const LONGEST: usize = 6 + 0xFFFF;
/// How much of the source is read at once.
const BLOCK: usize = 256 * 1024;

/// One thing a program stream is made of.
pub(super) enum Unit<'a> {
    /// A pack, with its clock reference's 90 kHz part.
    Pack(u64),
    /// A PES packet of a stream Pieria lists.
    Packet(Packet<'a>),
    /// A header, padding, or a packet of a stream it doesn't.
    Other,
}

/// A pack's place in the file and its clock reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Mark {
    pub at: u64,
    pub scr: u64,
}

/// A PES packet, its private stream 1 number and header read.
pub(super) struct Packet<'a> {
    pub id: u16,
    pub pts: Option<u64>,
    pub dts: Option<u64>,
    pub scrambled: bool,
    pub data: &'a [u8],
    /// Where in `data` the first frame that starts in the packet does, where DVD's header says.
    pub frame_at: Option<usize>,
    /// All the data of a packet of private stream 1, its number and header too.
    private: Option<&'a [u8]>,
}

impl Packet<'_> {
    /// Whether this is private stream 1's, and starts with an AC-3 or E-AC-3 frame.
    pub fn is_bare_ac3(&self) -> bool {
        self.private.is_some_and(starts_ac3)
    }

    /// This packet in a file whose private stream 1 is AC-3 alone, without DVD's numbers and
    /// headers: what looks like one is then a frame's data.
    pub fn bare(self, file_is: bool) -> Self {
        match self.private {
            Some(data) if file_is => Self {
                id: AC3,
                data,
                frame_at: starts_ac3(data).then_some(0),
                ..self
            },
            _ => self,
        }
    }

    /// An error if the packet is scrambled, as copy-protected DVDs' are.
    pub fn refuse_scrambled(&self, at: u64) -> Result<(), Error> {
        if self.scrambled {
            return Err(Error::Unsupported {
                at,
                what: "a scrambled (encrypted) stream",
            });
        }
        Ok(())
    }
}

/// Calls `each` with every unit that starts between `from` and `to`, and where, until it says to
/// stop. It starts at the first pack at or after `from`, and after bytes that belong to no unit,
/// as in a damaged file, goes on from the next pack. A packet the file's end cuts short is given
/// as far as it goes.
pub(super) fn walk<S: Source + ?Sized>(
    source: &S,
    from: u64,
    to: u64,
    each: impl FnMut(Unit<'_>, u64) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    // No more than a small file holds.
    let left = source.size().map(|size| size.saturating_sub(from));
    let block = left.and_then(|l| usize::try_from(l).ok()).unwrap_or(BLOCK);
    walk_by(source, from, to, block.clamp(PACK_SIZE, BLOCK), each)
}

/// The first pack that starts between `from` and `to` whose clock reference the next one's bears
/// out, so that a damaged one isn't gone by, or the first of all where none of a few is. Reads a
/// little at a time.
pub(super) fn steady_pack<S: Source + ?Sized>(
    source: &S,
    from: u64,
    to: u64,
) -> Result<Option<Mark>, Error> {
    let (mut first, mut last): (Option<Mark>, Option<Mark>) = (None, None);
    let mut seen = 0;
    // The one after the last may start past `to`.
    let end = to.saturating_add(LONGEST as u64);
    walk_by(source, from, end, 3 * PACK_SIZE, |unit, at| {
        if at >= to && last.is_none() {
            return Ok(ControlFlow::Break(()));
        }
        let Unit::Pack(scr) = unit else {
            return Ok(ControlFlow::Continue(()));
        };
        if last.is_some_and(|l| STEADY.contains(&ahead(l.scr, scr))) {
            first = last;
            return Ok(ControlFlow::Break(()));
        }
        seen += 1;
        if at >= to || seen == 6 {
            return Ok(ControlFlow::Break(()));
        }
        last = Some(Mark { at, scr });
        first = first.or(last);
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(first)
}

/// How far a pack's clock reference is from the one before it, in ticks: up to ten seconds, far
/// more than H.222.0's 0.7.
const STEADY: std::ops::RangeInclusive<i64> = 0..=10 * 90_000;

/// A DVD's pack, and the usual size elsewhere.
const PACK_SIZE: usize = 2048;

/// [`walk`], reading `block` bytes at once, or as many more as a packet needs.
fn walk_by<S: Source + ?Sized>(
    source: &S,
    from: u64,
    to: u64,
    block: usize,
    mut each: impl FnMut(Unit<'_>, u64) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let mut buf = vec![0; block];
    let mut start = from; // where `buf` starts in the file
    let mut at = 0; // how far into it the walk is
    let mut have = fill(source, start, &mut buf)?;
    let mut ended = have < buf.len();
    // Whether a unit has just ended here, so another starts.
    let mut in_step = false;
    loop {
        let offset = start.saturating_add(at as u64);
        if offset >= to {
            return Ok(());
        }
        let rest = buf.get(at..have).unwrap_or(&[]);
        let length = length(rest, in_step);
        let wanted = length.unwrap_or(PACK_HEADER);
        if !ended && rest.len() < wanted.max(PACK_HEADER) {
            // Keep the rest, and read on after it.
            let kept = rest.len();
            buf.copy_within(at..have, 0);
            (start, at) = (offset, 0);
            buf.resize(buf.len().max(wanted), 0);
            let room = buf.get_mut(kept..).unwrap_or_default();
            let wants = room.len();
            let read = fill(source, start.saturating_add(kept as u64), room)?;
            ended = read < wants;
            have = kept + read;
            continue;
        }
        if let Some(length) = length {
            let whole = rest.get(..length).unwrap_or(rest);
            if each(unit(whole), offset)?.is_break() {
                return Ok(());
            }
            in_step = true;
            at += whole.len();
        } else {
            in_step = false;
            match next_code(rest) {
                Some(skip) => at += skip,
                // The last bytes may start a pack the next read finishes.
                None if !ended => at = have.saturating_sub(PACK_HEADER - 1).max(at + 1),
                None => return Ok(()),
            }
        }
        if at >= have && ended {
            return Ok(());
        }
    }
}

/// How long the unit `data` starts with is: a pack, or where `in_step` any unit. None if none
/// starts here.
pub(super) fn length(data: &[u8], in_step: bool) -> Option<usize> {
    let [0, 0, 1, code] = *data.first_chunk::<4>()? else {
        return None;
    };
    match code {
        PACK if starts_mpeg1_pack(data) => Some(MPEG1_PACK_HEADER),
        PACK => {
            let header = data.first_chunk::<PACK_HEADER>()?;
            // The marker bits between the clock reference's parts.
            let marked = header.get(4)? & 0xC4 == 0x44 && header.get(6)? & 4 == 4;
            let stuffing = usize::from(header.last()? & 7);
            marked.then_some(PACK_HEADER + stuffing)
        }
        END if in_step => Some(4),
        SYSTEM.. if in_step => {
            let length = u16::from_be_bytes([*data.get(4)?, *data.get(5)?]);
            Some((6 + usize::from(length)).min(LONGEST))
        }
        _ => None,
    }
}

/// Whether `data` starts with an MPEG-1 pack, laid out as observed (`docs/observations/mpeg1.md`):
/// after the start code 0010 and a clock reference packed as a PES packet's times are, then the
/// multiplex rate between marker bits.
pub(super) fn starts_mpeg1_pack(data: &[u8]) -> bool {
    match data.get(4..MPEG1_PACK_HEADER) {
        Some(&[a, _, b, _, c, d, _, e]) => {
            a & 0xF1 == 0x21 && b & c & e & 1 == 1 && d & 0x80 == 0x80
        }
        _ => false,
    }
}

/// Where the next pack may start in `data`, after its first byte.
fn next_code(data: &[u8]) -> Option<usize> {
    data.windows(4)
        .skip(1)
        .position(|w| w == [0, 0, 1, PACK])
        .map(|i| i + 1)
}

fn unit(data: &[u8]) -> Unit<'_> {
    match data.get(3) {
        Some(&PACK) if starts_mpeg1_pack(data) => {
            pes::time_at(data, 4).map_or(Unit::Other, Unit::Pack)
        }
        Some(&PACK) => data.get(4..10).map_or(Unit::Other, |b| {
            let bits = b.iter().fold(0u64, |v, &b| (v << 8) | u64::from(b));
            Unit::Pack(
                ((bits >> 43 & 7) << 30) | ((bits >> 27 & 0x7FFF) << 15) | (bits >> 11 & 0x7FFF),
            )
        }),
        Some(&code) => packet(code, data).map_or(Unit::Other, Unit::Packet),
        None => Unit::Other,
    }
}

/// The PES packet `data`, if it is of a stream Pieria lists.
fn packet(code: u8, data: &[u8]) -> Option<Packet<'_>> {
    if code == PRIVATE_2 {
        // DVD's navigation packets come in two kinds, told by their lengths and first bytes.
        let body = data.get(6..)?;
        let navigation = matches!((body.len(), body.first()), (980, Some(0)) | (1018, Some(1)));
        return navigation.then_some(Packet {
            id: NAVIGATION,
            pts: None,
            dts: None,
            scrambled: false,
            data: body,
            frame_at: None,
            private: None,
        });
    }
    if !matches!(code, PRIVATE_1 | 0xC0..=0xEF) {
        return None;
    }
    // H.222.0's PES header opens with the bits 10, which MPEG-1's never does.
    let flags = *data.get(6)?;
    let mpeg1 = flags >> 6 != 0b10;
    let (start, pts, dts) = if mpeg1 {
        mpeg1_header(data)?
    } else {
        let (pts, dts) = pes::timestamps(data);
        (pes::data_start(data)?.0, pts, dts)
    };
    let body = data.get(start..)?;
    let private = (code == PRIVATE_1).then_some(body);
    let (id, body, frame_at) = match private {
        Some(body) => private_1(body)?,
        None => (0x100 | u16::from(code), body, None),
    };
    Some(Packet {
        id,
        pts,
        dts,
        scrambled: !mpeg1 && flags >> 4 & 3 != 0,
        data: body,
        frame_at,
        private,
    })
}

/// Where the data of an MPEG-1 packet starts, and its times, laid out as observed
/// (`docs/observations/mpeg1.md`): up to 16 stuffing bytes, two for the buffer's size after the bits
/// 01, then 0010 and one time, 0011 and two, or the byte 0x0F for none.
fn mpeg1_header(data: &[u8]) -> Option<(usize, Option<u64>, Option<u64>)> {
    let stuffing = data.iter().skip(6).take_while(|&&b| b == 0xFF).count();
    let mut at = 6 + stuffing.min(16);
    if data.get(at)? >> 6 == 0b01 {
        at += 2;
    }
    match data.get(at)? {
        0x0F => Some((at + 1, None, None)),
        b if b >> 4 == 0b0010 => Some((at + 5, pes::time_at(data, at), None)),
        b if b >> 4 == 0b0011 => {
            Some((at + 10, pes::time_at(data, at), pes::time_at(data, at + 5)))
        }
        _ => None,
    }
}

/// Private stream 1's data as DVD numbers and heads it: the stream's number; for audio then how
/// many frames start in the packet, and where the first does, counted from 1 at the byte after.
/// Data that starts with an AC-3 frame has neither. Any other number is taken to be one.
fn private_1(body: &[u8]) -> Option<(u16, &[u8], Option<usize>)> {
    if starts_ac3(body) {
        return Some((AC3, body, Some(0)));
    }
    let (&number, rest) = body.split_first()?;
    match number {
        0x80..=0x8F | 0x98..=0xCF => {
            let ([_, hi, lo], data) = rest.split_first_chunk::<3>()?;
            let first = usize::from(u16::from_be_bytes([*hi, *lo])).checked_sub(1);
            // LPCM's own header lies between, and its samples start after it.
            let first = first.filter(|&at| at < data.len() && !(0xA0..=0xAF).contains(&number));
            Some((number.into(), data, first))
        }
        _ => Some((number.into(), rest, None)),
    }
}

/// Whether `data` starts with the header of an AC-3 or E-AC-3 frame, not the sync word alone,
/// which starts as a stream numbered 0x0B would.
fn starts_ac3(data: &[u8]) -> bool {
    data.starts_with(&[0x0B, 0x77]) && ac3::parse_syncframe(data).is_ok()
}
