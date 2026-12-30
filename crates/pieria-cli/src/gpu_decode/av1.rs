//! AV1 input for `pieria gpu-decode`: temporal units read a piece at a time from a stream of OBUs
//! in the low overhead bitstream format (AV1 specification 7.5, each OBU with its size field) or
//! from an IVF file, whose frames each hold one temporal unit in that format.

use std::cell::RefCell;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::Path;
use std::rc::Rc;

use super::burn::Stamps;

/// The OBU type of a temporal delimiter.
const TEMPORAL_DELIMITER: u8 = 2;
/// The bytes of an IVF file's header, and of each frame's header before its data.
const IVF_HEADER: usize = 32;
const IVF_FRAME_HEADER: usize = 12;

/// How an AV1 stream is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Container {
    /// OBUs one after another, each with its size, temporal units begun by a delimiter.
    Obu,
    /// IVF: a 32-byte header, then each temporal unit after its size and timestamp.
    Ivf,
}

/// The container of an AV1 stream named `input` whose first bytes are `head`, or None if it
/// isn't one: by the name's extension (`.obu` or `.av1`, `.ivf`), else IVF's signature
/// (`DKIF`), else a temporal delimiter with its size field (`12 00`), which an Annex B byte
/// stream, starting with a start code's zero bytes, never begins with.
pub(crate) fn container(input: &OsStr, head: &[u8]) -> Option<Container> {
    let extension = Path::new(input)
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("obu" | "av1") => return Some(Container::Obu),
        Some("ivf") => return Some(Container::Ivf),
        _ => {}
    }
    match head {
        [b'D', b'K', b'I', b'F', ..] => Some(Container::Ivf),
        [0x12, 0x00, ..] => Some(Container::Obu),
        _ => None,
    }
}

/// The temporal units of an AV1 stream, read a piece at a time. A unit or OBU larger than
/// `most` bytes is refused.
pub(crate) struct TemporalUnits<R> {
    input: R,
    container: Container,
    most: usize,
    /// An OBU read that begins the next unit.
    next: Option<Vec<u8>>,
    /// Whether IVF's file header has been read.
    started: bool,
    /// The bytes read.
    pub(crate) bytes: u64,
    /// IVF's timestamps of the units read, and its tick, for timing subtitles.
    pub(crate) stamps: Rc<RefCell<Stamps>>,
    /// Whether the IVF file's header names VP9 (`VP90`) rather than AV1, once it's read: each
    /// frame is then a VP9 chunk, a frame or a superframe.
    pub(crate) vp9: bool,
    /// Whether it names VP8 (`VP80`): each frame is then a VP8 frame.
    pub(crate) vp8: bool,
}

/// An error for data that isn't what the container says.
fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

impl<R: Read> TemporalUnits<R> {
    pub(crate) fn new(input: R, container: Container, most: usize) -> Self {
        Self {
            input,
            container,
            most,
            next: None,
            started: false,
            bytes: 0,
            stamps: Rc::default(),
            vp9: false,
            vp8: false,
        }
    }

    /// The next temporal unit, or None at the end of the input.
    pub(crate) fn next_unit(&mut self) -> io::Result<Option<Vec<u8>>> {
        match self.container {
            Container::Obu => self.next_obu_unit(),
            Container::Ivf => self.next_ivf_frame(),
        }
    }

    /// Fills `out` from the input; false if the input ended before its first byte, an error
    /// if it ended partway.
    fn fill(&mut self, out: &mut [u8]) -> io::Result<bool> {
        let mut at = 0;
        while at < out.len() {
            match self.input.read(out.get_mut(at..).unwrap_or(&mut [])) {
                Ok(0) if at == 0 => return Ok(false),
                Ok(0) => return Err(invalid("the stream ends partway through an OBU or frame")),
                Ok(n) => at += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        self.bytes += out.len() as u64;
        Ok(true)
    }

    /// Reads `size` bytes onto the end of `out`, refusing more than the limit allows.
    fn append(&mut self, out: &mut Vec<u8>, size: u64) -> io::Result<()> {
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        if size > self.most.saturating_sub(out.len()) {
            return Err(invalid("a temporal unit larger than the limits allow"));
        }
        let at = out.len();
        out.resize(at + size, 0);
        if size > 0 && !self.fill(out.get_mut(at..).unwrap_or(&mut []))? {
            return Err(invalid("the stream ends partway through an OBU or frame"));
        }
        Ok(())
    }

    /// The next OBU, whole with its header and size, or None at the end of the input.
    fn obu(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut header = [0u8];
        if !self.fill(&mut header)? {
            return Ok(None);
        }
        let mut obu = header.to_vec();
        if header[0] & 0x04 != 0 {
            self.append(&mut obu, 1)?;
        }
        if header[0] & 0x02 == 0 {
            return Err(invalid("an OBU without its size, which this format needs"));
        }
        // leb128( ): up to eight bytes, seven bits each, low first (4.10.5).
        let mut size = 0u64;
        for i in 0..8 {
            let mut byte = [0u8];
            if !self.fill(&mut byte)? {
                return Err(invalid("the stream ends partway through an OBU"));
            }
            obu.push(byte[0]);
            size |= u64::from(byte[0] & 0x7F) << (7 * i);
            if byte[0] & 0x80 == 0 {
                break;
            }
        }
        self.append(&mut obu, size)?;
        Ok(Some(obu))
    }

    /// The OBUs up to the next temporal delimiter.
    fn next_obu_unit(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut unit = self.next.take().unwrap_or_default();
        while let Some(obu) = self.obu()? {
            let kind = obu.first().map_or(0, |h| (h >> 3) & 0x0F);
            if kind == TEMPORAL_DELIMITER && !unit.is_empty() {
                self.next = Some(obu);
                return Ok(Some(unit));
            }
            if obu.len() > self.most.saturating_sub(unit.len()) {
                return Err(invalid("a temporal unit larger than the limits allow"));
            }
            unit.extend_from_slice(&obu);
        }
        Ok((!unit.is_empty()).then_some(unit))
    }

    /// The next IVF frame's data, after the file's header the first time.
    fn next_ivf_frame(&mut self) -> io::Result<Option<Vec<u8>>> {
        if !self.started {
            let mut header = [0u8; IVF_HEADER];
            if !self.fill(&mut header)? {
                return Ok(None);
            }
            let length = u16::from_le_bytes([header[6], header[7]]);
            if header.get(..4) != Some(b"DKIF") {
                return Err(invalid("not an IVF file"));
            }
            (self.vp8, self.vp9) = match header.get(8..12) {
                Some(b"AV01") => (false, false),
                Some(b"VP80") => (true, false),
                Some(b"VP90") => (false, true),
                _ => {
                    return Err(invalid("an IVF file of another codec than AV1, VP8 or VP9"));
                }
            };
            let mut rest = Vec::new();
            self.append(&mut rest, u64::from(length.saturating_sub(32)))?;
            self.started = true;
            // The time base: its denominator, then its numerator.
            let word = |at: usize| {
                header
                    .get(at..at + 4)
                    .and_then(|b| b.try_into().ok())
                    .map_or(0, u32::from_le_bytes)
            };
            self.stamps.borrow_mut().tick = (u64::from(word(20)), u64::from(word(16)));
        }
        let mut frame = [0u8; IVF_FRAME_HEADER];
        if !self.fill(&mut frame)? {
            return Ok(None);
        }
        let size = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
        let pts = frame
            .get(4..12)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u64::from_le_bytes);
        self.stamps.borrow_mut().pts.push(pts);
        let mut unit = Vec::new();
        self.append(&mut unit, u64::from(size))?;
        Ok(Some(unit))
    }
}

#[cfg(test)]
mod tests;
